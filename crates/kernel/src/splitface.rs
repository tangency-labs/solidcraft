//! Split Face and Split Body: divide chosen faces of a body along where a tool meets them (a
//! plane, another face's surface, or sketch curves swept along a direction), leaving the solid
//! unchanged, or cut a body in two along the tool. Edges the split line ends on are cut in every
//! face that uses them.
//!
//! A tool is a set of scx surface patches: a plane, a face's surface (whole), or a sketch curve
//! swept along a direction (`scx_boolean::curve_sweep::sweep`: a strip for each piece, an open
//! curve's ends run on past the body). scx cuts the faces where the patches meet them
//! (`scx_boolean::split_faces`), an unbounded patch as its surface and a bounded one as a sheet
//! of one face (`scx_make::face`); a body is cut in two by the router's split
//! ([`crate::split_body`], `scx_boolean::split`). The history is scx's changes.
//!
//! Which side of a tool a point is on is its offset along the normal of the nearest patch
//! ([`ToolSide`]). Every patch's normal points to the tool's positive side: a plane's normal, a
//! face's outward side, the left of a sketch curve (inside a closed one, counter-clockwise).

use solidcraft_math::det::DetMath as _;
use std::collections::{BTreeMap, BTreeSet};

use scx_boolean::curve_sweep::{self as cs, Piece, SweepError, SweepRefusal, Swept};
use scx_boolean::{BooleanError, BooleanRefusal, SplitRefusal, Tool};
use scx_brep::{Entity, FaceId, FaceSide, Origin, UseGeom, VertexId};
use scx_curve::{Circle, Curve, Line};
use scx_num::budget::Budget;
use scx_num::domain::{Clamp, ParamDomain};
use scx_num::extent1d::Extent1d;
use scx_num::extent2d::Extent2d;
use scx_num::extent3d::Extent3d;
use scx_num::frame::{Frame, Sense};
use scx_num::interval::Ivl;
use scx_num::units::{Accuracy, Length, Resolution, coincident};
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use scx_nurbs::{Approach, KnotVector, NurbsCurve};
use scx_surface::Surface;
use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

use crate::body::Body;
use crate::failure::location::{Placed, Site, place};
use crate::text::point_text;
use crate::{KernelError, PathSeg, Result};

/// What splits the faces: a plane, another body's face, sketch curves swept, or curves in space
/// swept ([`solidcraft_kernel_api::SplitTool`] over the kernel's body).
pub type SplitTool<'a> = solidcraft_kernel_api::SplitTool<'a, Body>;

use solidcraft_kernel_api::SpaceSeg;
/// A curve in space as a split tool ([`curves3d_tool`] makes them).
pub use solidcraft_kernel_api::SweptCurve;

/// A segment of a 3D curve as the kernel interface carries it.
fn space_seg(s: &PathSeg) -> Option<SpaceSeg> {
    Some(match s {
        PathSeg::Line { a, b } => SpaceSeg::Line { a: *a, b: *b },
        PathSeg::Arc { a, center, axis, angle } => SpaceSeg::Arc { a: *a, center: *center, axis: *axis, angle: *angle },
        PathSeg::Curve { plane, seg } => SpaceSeg::Curve { plane: *plane, seg: *seg },
        PathSeg::Bezier(b) => SpaceSeg::Bezier(b.ctrl().iter().map(|q| [q.x, q.y, q.z, q.w]).collect()),
        // The interface carries no helix; [`curves3d_tool`] refuses one before it gets here.
        PathSeg::Helix { .. } => return None,
    })
}

/// A 3D split curve's segments as the kernel's path segments (a Bézier span whose control points
/// are not a valid span refused).
fn path_segs(w: &SweptCurve) -> Result<Vec<PathSeg>> {
    use solidcraft_geom::bspline::HPoint;
    w.segs
        .iter()
        .map(|s| match s {
            SpaceSeg::Line { a, b } => Some(PathSeg::Line { a: *a, b: *b }),
            SpaceSeg::Arc { a, center, axis, angle } => Some(PathSeg::Arc { a: *a, center: *center, axis: *axis, angle: *angle }),
            SpaceSeg::Curve { plane, seg } => Some(PathSeg::Curve { plane: *plane, seg: *seg }),
            SpaceSeg::Bezier(ctrl) => {
                let h: Vec<HPoint> = ctrl.iter().map(|q| HPoint { x: q[0], y: q[1], z: q[2], w: q[3] }).collect();
                crate::point_path::SpaceBezier::new(&h).map(PathSeg::Bezier)
            }
        })
        .collect::<Option<Vec<PathSeg>>>()
        .ok_or_else(|| invalid("a piece of the 3D split curve does not evaluate"))
}

/// Most points of one 3D curve the default direction is measured at.
const MAX_DIRECTION_SAMPLES: usize = 64;

/// A split tool of 3D curves (`wires`, each its segments end to end) for the faces `faces` of
/// `body`: each swept along `along`, or with none along the mean normal of the faces at the curve
/// (at each of its sample points the normal at the nearest point of the nearest face,
/// [`scx_boolean::curve_sweep::sweep_direction`]). Refused: no curves, a curve with no segments
/// or a point that is not finite, a zero direction, normals that cancel out, and a sweep that
/// lies in the face's tangent plane, or within 1° of it, at every sample of a curve.
pub fn curves3d_tool(body: &Body, faces: &[usize], wires: Vec<Vec<PathSeg>>, along: Option<Vec3>) -> Result<SplitTool<'static>> {
    body.require_brep("split face")?;
    if wires.is_empty() {
        return Err(invalid("no 3D curves to split with"));
    }
    if wires.iter().map(Vec::len).sum::<usize>() > MAX_SEGMENTS {
        return Err(invalid("too many split curves"));
    }
    if faces.is_empty() || faces.iter().any(|f| *f >= body.face_count()) {
        return Err(invalid("no such face"));
    }
    let reach = body.outline_bounds().diagonal().max(1.0) * 3.0;
    let tol = (body.size() * 1e-2).max(1e-6);
    let mut out = Vec::with_capacity(wires.len());
    for (i, segs) in wires.into_iter().enumerate() {
        let n = i + 1;
        if segs.iter().any(|s| matches!(s, PathSeg::Helix { .. })) {
            return Err(helix_split(n));
        }
        let pts = chain_points(&segs, tol);
        if pts.is_empty() {
            return Err(invalid(format!("3D curve {n} has no segments")));
        }
        if !pts.iter().all(|p| p.is_finite()) {
            return Err(invalid(format!("3D curve {n} has a point that is not finite")));
        }
        let step = pts.len().div_ceil(MAX_DIRECTION_SAMPLES).max(1);
        let picked: Vec<Vec3> = pts.iter().step_by(step).chain(pts.last()).copied().collect();
        // Why a face the curve lies over has no normal there: kept to name the cause when no
        // face gives a normal at all.
        let mut no_normal: Option<String> = None;
        let samples: Vec<cs::Sample> = picked
            .iter()
            .map(|p| cs::Sample {
                at: xp(*p),
                feet: faces
                    .iter()
                    .filter_map(|f| {
                        let foot = body.point_lies_on_face(*f, *p, reach).ok().flatten()?;
                        let normal = match body.face_normal_at(*f, foot) {
                            Ok(n) => n?,
                            Err(e) => {
                                no_normal.get_or_insert_with(|| e.to_string());
                                return None;
                            }
                        };
                        Some(cs::Foot { at: xp(foot), normal: xv(normal) })
                    })
                    .collect(),
            })
            .collect();
        let dir = cs::sweep_direction(&samples, along.map(xv)).map_err(|e| {
            invalid(match e {
                SweepRefusal::NoFace => match &no_normal {
                    Some(why) => format!(
                        "the faces have no normal where 3D curve {n} lies over them ({why}), so there is none to sweep it along: give a direction"
                    ),
                    None => format!(
                        "3D curve {n} lies over none of the faces to split, so they give no normal to sweep it along: give a direction"
                    ),
                },
                SweepRefusal::NoDirection if along.is_some() => "the split direction must be a nonzero vector".to_string(),
                SweepRefusal::NoDirection => format!("the faces' normals at 3D curve {n} cancel out: give a direction"),
                SweepRefusal::AlongFace => format!(
                    "3D curve {n} would be swept along the face (tangent to it, or within 1° of that) for its whole length, so it cannot cut reliably across it"
                ),
                other => format!("3D curve {n} cannot be swept ({other:?})"),
            })
        })?;
        let d = dir.as_vec();
        let segs = reach_short_ends(body, faces, segs, Vec3::new(d.x, d.y, d.z))?;
        let segs = segs.iter().map(space_seg).collect::<Option<Vec<_>>>().ok_or_else(|| helix_split(n))?;
        out.push(SweptCurve { segs, along: Vec3::new(d.x, d.y, d.z), span: None });
    }
    Ok(SplitTool::Curves3d { wires: out })
}

/// Most points of one closed 3D curve the span of its sheet is measured at.
const MAX_SPAN_SAMPLES: usize = 128;

/// `tool` with each closed 3D curve that lies on the faces `faces` of `body` cutting them along
/// itself only: its sheet ends half way to the next place its sweep meets those faces, so a loop
/// on the front of a cylinder leaves the back whole (#37175). An open curve keeps its whole sweep
/// (a cut on one side of a closed face divides nothing), and so does a curve off the faces.
/// `None` where that changes no curve, and for any other tool. Where the tool this gives cuts
/// nothing, `tool` as it was is the one to split with.
///
/// # Errors
/// Stopped work; unported where a curve needs a span its sheet can't be ended at
/// ([`spanned_patches`]).
pub fn curves3d_on_faces(body: &Body, faces: &[usize], tool: &SplitTool<'static>) -> Result<Option<SplitTool<'static>>> {
    let SplitTool::Curves3d { wires } = tool else { return Ok(None) };
    let mut wires = wires.clone();
    let mut changed = false;
    for w in &mut wires {
        w.span = span_on_faces(body, faces, w)?;
        if w.span.is_some() {
            changed = true;
            // Said here: a caller takes a split that fails for one that divides nothing.
            wire_patches(w, &reach_of(body)?, resolution_of(body)?)?;
        }
    }
    Ok(changed.then_some(SplitTool::Curves3d { wires }))
}

/// What the kernel answered, `None` where it could not; work that stopped is passed on.
fn unless_stopped<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Err(e @ KernelError::Stopped(_)) => Err(e),
        other => Ok(other.ok()),
    }
}

/// Times a line is halved to find the face each part of it lies on.
const MAX_FACE_HALVINGS: usize = 12;

/// Whether the whole of the line from `a` to `b`, not only its ends, lies within `lies` of the
/// faces `faces` of `body`: a chord across a cylinder ends on it and does not. A part lies on a
/// face when its ends and its middle do and scx proves all of it within `lies` of the face's
/// surface (`scx_surface::curve_surface_gap`); a line over an edge is halved, each part on its
/// own face.
fn line_lies_on_faces(body: &Body, faces: &[usize], [a, b]: [Vec3; 2], lies: f64) -> Result<bool> {
    let line = line_piece(a, b)?;
    let brep = body.scx()?;
    let mut parts = vec![([0.0, 1.0], 0)];
    while let Some(([from, to], halvings)) = parts.pop() {
        let mid = 0.5 * (from + to);
        let mut on = false;
        for f in faces {
            let mut touches = true;
            for t in [from, mid, to] {
                touches &= unless_stopped(body.point_lies_on_face(*f, a + (b - a) * t, lies))?.flatten().is_some();
            }
            let Some(face) = brep.face(body.face_id(*f)?).filter(|_| touches) else { continue };
            let Some(over) = Extent1d::new(from, to) else { continue };
            let (mut budget, stop) = (crate::scx::budget(), crate::scx::call_stop());
            let aim = scx_surface::Aim::Decide { allowance: lies, width: 0.01 * lies };
            match scx_surface::curve_surface_gap(&line.curve, &over, face.surface(), aim, &mut budget, &stop) {
                Ok(gap) => on = gap.exceeds(lies) == Some(false),
                Err(scx_surface::GapError::Undecided { why: scx_surface::Short::Stopped, .. }) => {
                    return Err(KernelError::Stopped("split face: stopped".into()));
                }
                Err(_) => {}
            }
            if on {
                break;
            }
        }
        if on {
            continue;
        }
        if halvings == MAX_FACE_HALVINGS {
            return Ok(false);
        }
        // An end off every face settles it: no part of the line there lies on one.
        for t in [from, mid, to] {
            let mut held = false;
            for f in faces {
                held |= unless_stopped(body.point_lies_on_face(*f, a + (b - a) * t, lies))?.flatten().is_some();
            }
            if !held {
                return Ok(false);
            }
        }
        parts.extend([([mid, to], halvings + 1), ([from, mid], halvings + 1)]);
    }
    Ok(true)
}

/// The heights along the sweep of `w`, below and above the curve, that its sheet may span to meet
/// the faces `faces` of `body` along the curve alone ([`curves3d_on_faces`]): half way to the next
/// place the sweep meets them from any of the curve's points, infinite on a side where it meets
/// them nowhere else. `None` where the curve keeps its whole sweep: it is open or off the faces,
/// its sweep meets them nowhere else, runs along them within [`cs::ALONG_FACE`] somewhere, or meets
/// them again too near the curve to be told from it; also where the kernel can't say what the
/// sweep meets. Work that stopped is an error.
fn span_on_faces(body: &Body, faces: &[usize], w: &SweptCurve) -> Result<Option<[f64; 2]>> {
    let segs = path_segs(w)?;
    let pts = chain_points(&segs, (body.size() * 1e-3).max(1e-6));
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return Ok(None) };
    if !cs::closes(xp(*first), xp(*last)) {
        return Ok(None);
    }
    let lies = (body.size() * 1e-4).max(1e-6);
    let step = pts.len().div_ceil(MAX_SPAN_SAMPLES).max(1);
    // The distance to the next of the faces along `d`, past the curve's own place on them.
    let next = |p: Vec3, d: Vec3, own: f64| -> Result<Option<f64>> {
        let hits = unless_stopped(body.face_hits_by_ray([p.x, p.y, p.z], [d.x, d.y, d.z]))?;
        Ok(hits.map(|hits| hits.iter().filter(|h| faces.contains(&h.face) && h.distance > own).map(|h| h.distance).fold(f64::INFINITY, f64::min)))
    };
    let (mut behind, mut ahead, mut own) = (f64::INFINITY, f64::INFINITY, 0.0_f64);
    for (i, p) in pts.iter().enumerate() {
        // The nearest of the faces there, and how the sweep leans to it.
        let mut near: Option<(f64, usize, Vec3)> = None;
        for f in faces {
            let Some(foot) = unless_stopped(body.point_lies_on_face(*f, *p, lies))?.flatten() else { continue };
            let off = (foot - *p).len();
            if near.is_none_or(|(least, ..)| off < least) {
                near = Some((off, *f, foot));
            }
        }
        let Some((off, face, foot)) = near else { return Ok(None) };
        // Every point of the curve is on the faces; what its sweep meets is asked at some of them.
        if i % step != 0 {
            continue;
        }
        let Some(normal) = unless_stopped(body.face_normal_at(face, foot))?.flatten() else { return Ok(None) };
        let slant = normal.dot(w.along).abs();
        if slant.is_nan() || slant < cs::ALONG_FACE {
            return Ok(None);
        }
        // The sweep's meeting with the face the curve is on: `off` away square to the face, so
        // `off / slant` along the sweep, twice that for the face's bend in between.
        let here = 2.0 * (off + 1e-3 * lies) / slant;
        own = own.max(here);
        let (Some(up), Some(down)) = (next(*p, w.along, here)?, next(*p, -w.along, here)?) else { return Ok(None) };
        (ahead, behind) = (ahead.min(up), behind.min(down));
    }
    let nearest = 0.5 * behind.min(ahead);
    if !(nearest.is_finite() && nearest > 2.0 * own) {
        return Ok(None);
    }
    // The points of a line are its ends alone: the rest of it is on the faces too.
    for s in &segs {
        if let PathSeg::Line { a, b } = s
            && !line_lies_on_faces(body, faces, [*a, *b], lies)?
        {
            return Ok(None);
        }
    }
    Ok(Some([-0.5 * behind, 0.5 * ahead]))
}

/// The furthest short of the faces' edge (mm) an open 3D curve's end may stop and still be taken
/// to reach it: Offset Curve's default tolerance, within which its curve may be from the true one.
const SHORT_END: f64 = 0.01;

/// The shortest such gap (mm): an end nearer the edge than this, or past it, is left as it is.
const ON_EDGE: f64 = 1e-5;

/// `segs`, an open chain swept along `dir`, with each end that stops within [`SHORT_END`] of the
/// edge of `faces` lengthened along its own curve past that edge (#37174). The cut then reaches the
/// edge as one edge, not as the curve and a sliver of the line it is continued by. A line is left:
/// its continuation lengthens the line itself. So is an end whose own curve turns away before the
/// edge.
fn reach_short_ends(body: &Body, faces: &[usize], mut segs: Vec<PathSeg>, dir: Vec3) -> Result<Vec<PathSeg>> {
    let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return Ok(segs) };
    if cs::closes(xp(first.start()), xp(last.end())) {
        return Ok(segs);
    }
    if let Some(s) = segs.first_mut()
        && let Some(longer) = reaching(body, faces, s, true, dir)?
    {
        *s = longer;
    }
    if let Some(s) = segs.last_mut()
        && let Some(longer) = reaching(body, faces, s, false, dir)?
    {
        *s = longer;
    }
    Ok(segs)
}

/// `s` lengthened at its start or its end until it is past the edge of `faces`, where that end
/// stops within [`SHORT_END`] of it. The length is added to first order only, so the longer curve
/// is taken only where its end has left the face still heading the same way, within 60°.
fn reaching(body: &Body, faces: &[usize], s: &PathSeg, at_start: bool, dir: Vec3) -> Result<Option<PathSeg>> {
    let ending = |s: &PathSeg| {
        let (p, t) = s.along(if at_start { 0.0 } else { 1.0 })?;
        Some((p, if at_start { -t } else { t }))
    };
    let Some((end, out)) = ending(s) else { return Ok(None) };
    if matches!(s, PathSeg::Line { .. }) || !leaves(body, faces, end, out, end + out * SHORT_END, dir)? {
        return Ok(None);
    }
    // Twice the longest gap, so the edge is passed, not only reached; less for a short span,
    // which can't be carried on that far.
    for share in [2.0, 1.0] {
        let Some(longer) = lengthened(s, share * SHORT_END, at_start) else { continue };
        let Some((past, heading)) = ending(&longer) else { continue };
        if (heading - out).len() < 1.0 && leaves(body, faces, end, out, past, dir)? {
            return Ok(Some(longer));
        }
    }
    Ok(None)
}

/// `s` made longer along its own curve by `more` mm at its start or its end: an arc turned further
/// about its axis, a free-form span over a wider part of its own parameter
/// (`scx_nurbs::NurbsCurve::lengthened`; the length added is `more` to first order). `None` for a
/// line, for an arc made longer than a whole turn, and for a span that would take more than its
/// own parameter range again or keeps no positive weights.
fn lengthened(s: &PathSeg, more: f64, at_start: bool) -> Option<PathSeg> {
    match *s {
        PathSeg::Line { .. } | PathSeg::Helix { .. } => None,
        PathSeg::Arc { a, center, axis, angle } => {
            let radius = s.length()? / angle.abs();
            let turn = more / radius * angle.signum();
            let turned = angle + turn;
            if !(radius > 0.0 && turned.abs() <= std::f64::consts::TAU) {
                return None;
            }
            // The start turned back is the end of the arc that turns there.
            let a = if at_start { PathSeg::Arc { a, center, axis, angle: -turn }.end() } else { a };
            Some(PathSeg::Arc { a, center, axis, angle: turned })
        }
        PathSeg::Curve { plane, seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }) } => lengthened(&PathSeg::of_sketch(&plane, &seg), more, at_start),
        PathSeg::Curve { .. } | PathSeg::Bezier(_) => {
            let b = s.space_bezier()?;
            let share = more / b.derivative(if at_start { 0.0 } else { 1.0 })?.len();
            if !(share > 0.0 && share <= 1.0 + 1e-9) {
                return None;
            }
            let to = if at_start { Extent1d::new(-share, 1.0) } else { Extent1d::new(0.0, 1.0 + share) }?;
            let piece = path_piece(&PathSeg::Bezier(b)).ok()?;
            let Curve::Nurbs(n) = &piece.curve else { return None };
            let n = n.lengthened(to).ok()?;
            let ctrl: Vec<solidcraft_geom::bspline::HPoint> = n
                .points()
                .iter()
                .enumerate()
                .map(|(i, q)| {
                    let w = n.weights().map_or(Some(1.0), |w| w.get(i).copied())?;
                    Some(solidcraft_geom::bspline::HPoint::weighted(Vec3::new(q[0], q[1], q[2]), w))
                })
                .collect::<Option<_>>()?;
            crate::point_path::SpaceBezier::new(&ctrl).map(PathSeg::Bezier)
        }
    }
}

/// Whether a curve's end at `end`, heading `out`, lies over one of `faces` (as the sweep along
/// `dir` sees it) and `past`, a point a little further on, does not. Where the kernel can't say
/// what the sweep meets, the end is left as it is; stopped work is an error.
fn leaves(body: &Body, faces: &[usize], end: Vec3, out: Vec3, past: Vec3, dir: Vec3) -> Result<bool> {
    let reach = reach_of(body)?;
    // Where the line along the sweep through `p` meets the faces.
    let met = |p: Vec3| -> Result<Vec<(usize, Vec3)>> {
        let from = p - dir * cs::reach_past(&reach, xp(p));
        let hits = unless_stopped(body.face_hits_by_ray([from.x, from.y, from.z], [dir.x, dir.y, dir.z]))?.unwrap_or_default();
        Ok(hits.iter().filter(|h| faces.contains(&h.face)).map(|h| (h.face, Vec3::from(h.point))).collect())
    };
    let past = met(past)?;
    // A meeting near the one before it: along a sweep at 1° to a face, the least one cuts at, the
    // meeting moves 57 times the step.
    Ok(met(end + out * ON_EDGE)?.iter().any(|(f, p)| !past.iter().any(|(g, q)| g == f && (*p - *q).len() <= 100.0 * SHORT_END)))
}

/// The points of a chain of segments in order, from its start, each segment within `tol` of
/// its chords.
fn chain_points(segs: &[PathSeg], tol: f64) -> Vec<Vec3> {
    let mut pts: Vec<Vec3> = segs.first().map(PathSeg::start).into_iter().collect();
    for s in segs {
        pts.extend(s.points_after_start(tol));
    }
    pts
}

/// Most segments a sketch tool may hold.
pub(crate) const MAX_SEGMENTS: usize = 4096;

/// How every refusal of a tool that crosses none (or not all) of the faces it is asked to split
/// begins. A caller that takes such a miss as an answer asks [`split_if_crossed`] or
/// [`crate::surface_trim::trim_keep_if_crossed`], never the words.
pub(crate) const NOT_CROSSED: &str = "the tool does not cross";

/// Why a cut by a tool failed ([`split_or_none`]), its words the error's own either way.
#[derive(Debug)]
pub(crate) enum CutFailed {
    /// For where the tool meets the faces: it ends inside them, or meets them in a way that cuts
    /// nothing off. The same tool may cut the same faces grown farther.
    Where(KernelError),
    /// For any other reason: a tool or body that can't be used, work stopped or run out, a
    /// failure inside. Growing the faces mends none of these.
    Otherwise(KernelError),
}

impl From<KernelError> for CutFailed {
    fn from(e: KernelError) -> CutFailed {
        CutFailed::Otherwise(e)
    }
}

impl From<CutFailed> for KernelError {
    fn from(e: CutFailed) -> KernelError {
        match e {
            CutFailed::Where(e) | CutFailed::Otherwise(e) => e,
        }
    }
}

/// scx's failure to split faces, by its kind: a refusal of what the split was given (a body of
/// another document, faces that are not the body's) is no matter of where the tool runs. `short`
/// makes the one of a tool that ends inside a face, given that face.
fn cut_failed(stage: &str, e: &BooleanError, short: &dyn Fn(FaceId) -> KernelError) -> CutFailed {
    let told = || crate::scx::ops::boolean::boolean_error(stage, e);
    match e {
        BooleanError::Refused(BooleanRefusal::Split(SplitRefusal::ToolStopsShort { face, .. })) => CutFailed::Where(short(*face)),
        BooleanError::Refused(
            BooleanRefusal::OtherDocument { .. }
            | BooleanRefusal::NotCoplanarSheet { .. }
            | BooleanRefusal::Split(SplitRefusal::NoFaces | SplitRefusal::NoTools | SplitRefusal::NotBodyFace(_) | SplitRefusal::FaceTwice(_)),
        ) => CutFailed::Otherwise(told()),
        BooleanError::Refused(_) => CutFailed::Where(told()),
        _ => CutFailed::Otherwise(told()),
    }
}

/// The refusal of a tool that crosses none of the faces it is asked to split.
pub(crate) fn misses_the_faces() -> KernelError {
    invalid(format!("{NOT_CROSSED} the selected faces"))
}

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn xp(v: Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

fn xv(v: Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

fn v3(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// One piece of a tool: scx's swept surface over the part of its `u` and `v` the tool covers
/// (`None`: without end), `flip` when the tool's positive side is against the surface's normal.
#[derive(Clone, Debug)]
struct Patch {
    swept: Swept,
    flip: bool,
}

impl Patch {
    fn whole(surface: Surface, flip: bool) -> Patch {
        Patch { swept: Swept { surface, u: None, v: None }, flip }
    }
}

/// A box past the body (by its own size), which every unbounded patch is cut to.
fn reach_of(body: &Body) -> Result<Extent3d> {
    let b = body.outline_bounds();
    let pad = Vec3::new(1.0, 1.0, 1.0) * (b.diagonal() + 1.0);
    let (lo, hi) = (b.min - pad, b.max + pad);
    Extent3d::from_corners(xp(lo), xp(hi)).ok_or_else(|| invalid("the body has no finite box"))
}

/// A line from `a` to `b` as an scx piece.
fn line_piece(a: Vec3, b: Vec3) -> Result<Piece> {
    let line = Line::through(xp(a), xp(b)).map_err(|e| invalid(format!("a split line: {e}")))?;
    Ok(Piece { curve: Curve::Line(line), span: Extent1d::new(0.0, 1.0).ok_or_else(|| invalid("a split line"))? })
}

/// An arc about `center` turning `angle` about `axis` from `start` as an scx piece.
fn arc_piece(start: Vec3, center: Vec3, axis: Vec3, angle: f64) -> Result<Piece> {
    let bad = || invalid("a split arc needs a radius and a turn of at most one revolution");
    if !(angle.is_finite() && angle != 0.0 && angle.abs() <= std::f64::consts::TAU + 1e-12) {
        return Err(bad());
    }
    let r = start - center;
    let radius = r.len();
    // Turned to run counter-clockwise about its frame's z.
    let z = if angle > 0.0 { axis } else { -axis };
    let frame = Frame::new(xp(center), xv(z), xv(r)).ok_or_else(bad)?;
    let circle = Circle::new(frame, Length::from_mm(radius), Sense::Forward).map_err(|_| bad())?;
    Ok(Piece { curve: Curve::Circle(circle), span: Extent1d::new(0.0, angle.abs()).ok_or_else(bad)? })
}

/// A rational Bézier in space (homogeneous control points) as an scx piece over `[0, 1]`.
fn bezier_piece(ctrl: &[[f64; 4]]) -> Result<Piece> {
    let bad = || invalid("a piece of the split curve does not evaluate");
    let degree = ctrl.len().checked_sub(1).filter(|d| *d >= 1).ok_or_else(bad)?;
    let knots: Vec<f64> = std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect();
    let kv = KnotVector::new(degree, knots).map_err(|_| bad())?;
    let weighted: Vec<[f64; 3]> = ctrl.iter().map(|q| [q[0], q[1], q[2]]).collect();
    let weights: Vec<f64> = ctrl.iter().map(|q| q[3]).collect();
    let n = NurbsCurve::from_homogeneous(kv, weighted, weights).map_err(|_| bad())?;
    Ok(Piece { curve: Curve::Nurbs(std::sync::Arc::new(n)), span: Extent1d::new(0.0, 1.0).ok_or_else(bad)? })
}

/// A sketch segment on `plane` as an scx piece.
pub(crate) fn seg_piece(plane: &Plane, s: &Seg2) -> Result<Piece> {
    let w = |q: Vec2| plane.to_world(q);
    let hom = |pts: &[Vec2], wts: &[f64]| -> Vec<[f64; 4]> {
        pts.iter()
            .zip(wts)
            .map(|(p, wt)| {
                let q = w(*p);
                [q.x * wt, q.y * wt, q.z * wt, *wt]
            })
            .collect()
    };
    match *s {
        Seg2::Line { a, b } => line_piece(w(a), w(b)),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0) {
                return Err(invalid("a split arc needs a positive radius and a turn of at most one revolution"));
            }
            let n = plane.normal().normalized().ok_or_else(|| invalid("a sketch plane with no normal"))?;
            let a = center + Vec2::new(start.det_cos(), start.det_sin()) * radius;
            arc_piece(w(a), w(center), n, sweep)
        }
        Seg2::Cubic { p0, p1, p2, p3 } => bezier_piece(&hom(&[p0, p1, p2, p3], &[1.0; 4])),
        Seg2::Conic { a, apex, b, w: wt } => bezier_piece(&hom(&[a, apex, b], &[1.0, wt, 1.0])),
        Seg2::Bezier { n, p } => {
            let pts = p.get(..=usize::from(n)).ok_or_else(|| invalid("Bézier degree"))?;
            bezier_piece(&hom(pts, &vec![1.0; pts.len()]))
        }
    }
}

/// A split by a helix: scx's curve sweep takes curves, and scx has no exact helix curve.
fn helix_split(n: usize) -> KernelError {
    crate::route::unported(
        crate::scx::gaps::Gap::Helper,
        format!(
            "3D curve {n} holds a helix: scx's curve sweep splits along curves, and scx has no exact helix curve (its helix maker fits a B-spline)"
        ),
    )
}

/// A path segment as an scx piece.
fn path_piece(s: &PathSeg) -> Result<Piece> {
    match s {
        PathSeg::Helix { .. } => Err(helix_split(1)),
        PathSeg::Line { a, b } => line_piece(*a, *b),
        PathSeg::Arc { a, center, axis, angle } => arc_piece(*a, *center, *axis, *angle),
        PathSeg::Curve { plane, seg } => seg_piece(plane, seg),
        PathSeg::Bezier(b) => bezier_piece(&b.ctrl().iter().map(|q| [q.x, q.y, q.z, q.w]).collect::<Vec<_>>()),
    }
}

/// A chain of pieces swept along `dir` across `reach`, as patches whose fronts are its left, at
/// the split body's resolution `res` (no strip thinner than it, scx FDF1).
fn swept_patches(pieces: &[Piece], dir: Vec3, reach: &Extent3d, res: Resolution) -> Result<Vec<Patch>> {
    let d = xv(dir).normalized().ok_or_else(|| invalid("the split direction must be a nonzero vector"))?;
    let strips = cs::sweep(pieces, d, reach, res).map_err(|e| match e {
        SweepError::Refused(SweepRefusal::AlongSweep(_)) => invalid("a piece of the split curve runs along the split direction"),
        SweepError::Refused(SweepRefusal::EndAlongSweep(_)) => invalid("an end of the split curve runs along the split direction"),
        SweepError::Refused(r) => invalid(format!("the split curve cannot be swept ({r:?})")),
        SweepError::Unsupported(u) => {
            crate::scx::gaps::unported(crate::scx::gaps::Gap::CurveSheetTools, format!("a split curve's sweep ({u:?})")).into()
        }
    })?;
    Ok(strips.into_iter().map(|swept| Patch { swept, flip: false }).collect())
}

/// One 3D curve swept along its direction, over its span where it has one.
fn wire_patches(w: &SweptCurve, reach: &Extent3d, res: Resolution) -> Result<Vec<Patch>> {
    let segs = path_segs(w)?;
    if segs.is_empty() {
        return Err(invalid("an empty 3D split curve"));
    }
    let pieces = segs.iter().map(path_piece).collect::<Result<Vec<_>>>()?;
    let patches = swept_patches(&pieces, w.along, reach, res)?;
    match w.span {
        Some(span) => spanned_patches(patches, &segs, w.along, span, reach),
        None => Ok(patches),
    }
}

/// The patches of the closed chain `segs` swept along `along` ([`swept_patches`]) ended at the
/// heights `span` below and above the curve ([`SweptCurve::span`]), an infinite one past `reach`:
/// a cylinder strip and an extrusion over those heights, a line's plane strip too where the line is
/// square to the sweep, else as the ruled patch between the line at the two heights.
///
/// # Errors
/// Unported for a curved piece in a plane along the sweep, whose strips are planes of the parts
/// between its folds and hold no height over the curve.
fn spanned_patches(patches: Vec<Patch>, segs: &[PathSeg], along: Vec3, span: [f64; 2], reach: &Extent3d) -> Result<Vec<Patch>> {
    let bad = || invalid("the span of a 3D split curve's sheet leaves no height");
    let d = along.normalized().ok_or_else(|| invalid("the split direction must be a nonzero vector"))?;
    let far = segs.iter().map(|s| cs::reach_past(reach, xp(s.start()))).fold(0.0, f64::max);
    let [low, high] = [span[0].max(-far), span[1].min(far)];
    let heights = Extent1d::new(low, high).filter(|_| low < high).ok_or_else(bad)?;
    let against = Extent1d::new(-high, -low).ok_or_else(bad)?;
    let mut lines = segs.iter().filter_map(|s| match s {
        PathSeg::Line { a, b } => Some((*a, *b)),
        PathSeg::Curve { plane, seg: Seg2::Line { a, b } } => Some((plane.to_world(*a), plane.to_world(*b))),
        _ => None,
    });
    let folded = || -> KernelError {
        crate::scx::gaps::unported(
            crate::scx::gaps::Gap::CurveSheetTools,
            "Split Face along a closed 3D curve on one side of the face only, where a curved piece of it lies in a plane along the split direction: \
             give a direction, or sweep it through",
        )
        .into()
    };
    let out = patches
        .into_iter()
        .map(|p| {
            let Swept { surface, u, v } = p.swept;
            let swept = match &surface {
                // `u` runs along the sweep from the line's start.
                Surface::Plane(_) => {
                    let (a, b) = lines.next().ok_or_else(folded)?;
                    let run = b - a;
                    if run.dot(d).abs() <= 1e-12 * run.len() {
                        Swept { surface, u: Some(heights), v }
                    } else {
                        leaning_strip([a, b], d, [low, high])?
                    }
                }
                // The heights along the cylinder's axis, which runs with the sweep or against it.
                Surface::Cylinder(c) => {
                    let with = c.frame().z().as_vec().dot(xv(d)) >= 0.0;
                    Swept { u, v: Some(if with { heights } else { against }), surface }
                }
                // Extruded against the sweep: `v` is the height below the curve.
                Surface::Procedural(_) => {
                    let over = v.ok_or_else(bad)?;
                    let (lo, hi) = (over.min().max(-high), over.max().min(-low));
                    Swept { surface, u, v: Some(Extent1d::new(lo, hi).filter(|_| lo < hi).ok_or_else(bad)?) }
                }
                _ => return Err(folded()),
            };
            Ok(Patch { swept, flip: p.flip })
        })
        .collect::<Result<Vec<_>>>()?;
    if lines.next().is_some() {
        return Err(folded());
    }
    Ok(out)
}

/// The line from `a` to `b` swept along the unit `d` between the two heights `span` as the ruled
/// patch it is: `u` along the sweep and `v` along the line, so its front is the line's left.
fn leaning_strip([a, b]: [Vec3; 2], d: Vec3, span: [f64; 2]) -> Result<Swept> {
    let bad = || invalid("a line of the 3D curve cannot be swept over its span");
    let knots = || KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).map_err(|_| bad());
    let points = span.iter().flat_map(|h| [a, b].map(|p| p + d * *h)).map(|p| [p.x, p.y, p.z]).collect();
    let net = scx_nurbs_surface::Net::new(2, 2, points).map_err(|_| bad())?;
    let surface = scx_nurbs_surface::NurbsSurface::new(knots()?, knots()?, net, None).map_err(|_| bad())?;
    let whole = Extent1d::new(0.0, 1.0);
    Ok(Swept { surface: Surface::Nurbs(std::sync::Arc::new(surface)), u: whole, v: whole })
}

/// Whether `t` carries on `s` as one smooth curve: free-form pieces of one degree with no corner
/// between them.
fn carries_on(s: &Seg2, t: &Seg2) -> bool {
    use crate::build::free_form_degree;
    let (u, v) = (s.end_tangent(), t.start_tangent());
    let (lu, lv) = (u.len(), v.len());
    free_form_degree(s).is_some_and(|d| free_form_degree(t) == Some(d))
        && lu > 0.0
        && lv > 0.0
        && (s.end() - t.start()).len() <= 1e-9 * (1.0 + t.start().len())
        && u.dot(v) > 0.0
        && u.cross(v).abs() <= 1e-6 * lu * lv
}

/// `segs` in runs that each cut as one curve: a segment joins the run before it where `one_curve`
/// says it is a span of the same curve and it [`carries_on`] smoothly. A closed chain starts
/// where a run starts, so no run wraps round its end (a chain that is all one run stays as it
/// is).
fn curve_runs(segs: &[Seg2], one_curve: &[bool]) -> Vec<Vec<Seg2>> {
    let n = segs.len();
    let closed = chain_closed(segs);
    let joined = |i: usize| {
        let before = if i == 0 { if closed { n.checked_sub(1) } else { None } } else { Some(i - 1) };
        one_curve.get(i) == Some(&true) && matches!((before.and_then(|j| segs.get(j)), segs.get(i)), (Some(s), Some(t)) if carries_on(s, t))
    };
    let start = if closed { (0..n).find(|i| !joined(*i)).unwrap_or(0) } else { 0 };
    let mut runs: Vec<Vec<Seg2>> = Vec::new();
    for k in 0..n {
        let i = (start + k) % n;
        let Some(&s) = segs.get(i) else { continue };
        match runs.last_mut() {
            Some(run) if k > 0 && joined(i) => run.push(s),
            _ => runs.push(vec![s]),
        }
    }
    runs
}

/// The free-form segments of `run`, spans of one curve, as the one B-spline they are
/// (`scx_make::loft::joined_pieces`, scx's join of a drawn curve's pieces), so that the cut along
/// it is one edge. `None` for a curve that may cross or touch itself, and for spans that do not
/// join after all: they cut one by one, which cuts them where they cross.
fn joined_run(plane: &Plane, run: &[Seg2]) -> Result<Option<Piece>> {
    let mut curves = Vec::with_capacity(run.len());
    for s in run {
        match seg_piece(plane, s)?.curve {
            Curve::Nurbs(n) => curves.push((*n).clone()),
            _ => return Ok(None),
        }
    }
    let spans: Option<Vec<Vec<solidcraft_geom::bspline::HPoint>>> = run
        .iter()
        .map(|s| {
            // The segment's control points in its sketch.
            let b = PathSeg::Curve { plane: Plane::XY, seg: *s }.space_bezier()?;
            Some(b.ctrl().to_vec())
        })
        .collect();
    if spans.is_none_or(|s| solidcraft_geom::bspline::chain_meets_itself(&s, chain_closed(run))) {
        return Ok(None);
    }
    let Ok(whole) = scx_make::loft::joined_pieces(&curves, Resolution::DEFAULT.zone().mm()) else { return Ok(None) };
    let span = whole.domain();
    Ok(Some(Piece { curve: Curve::Nurbs(std::sync::Arc::new(whole)), span }))
}

/// A sketch curve's segments as pieces to sweep, each run of spans `one_curve` marks as one curve
/// ([`curve_runs`]) one piece.
fn curve_pieces(plane: &Plane, segs: &[Seg2], one_curve: &[bool]) -> Result<Vec<Piece>> {
    let mut out = Vec::with_capacity(segs.len());
    for run in curve_runs(segs, one_curve) {
        if run.len() > 1
            && let Some(whole) = joined_run(plane, &run)?
        {
            out.push(whole);
            continue;
        }
        for s in &run {
            out.push(seg_piece(plane, s)?);
        }
    }
    Ok(out)
}

/// The tool as patches, one group for each field (a sketch tool: one for each curve), at the
/// resolution `res` of the body it splits.
fn cutters(tool: &SplitTool, reach: &Extent3d, res: Resolution) -> Result<Vec<Vec<Patch>>> {
    match tool {
        SplitTool::Plane(p) => {
            let frame = Frame::new(xp(p.origin), xv(p.normal()), xv(p.x)).ok_or_else(|| invalid("a split plane with no normal"))?;
            Ok(vec![vec![Patch::whole(Surface::Plane(scx_surface::Plane::new(frame)), false)]])
        }
        SplitTool::Face { body, face } => Ok(vec![vec![face_patch(body, *face)?]]),
        SplitTool::Curves { plane, curves, along, one_curve } => {
            let sweep = sweep_of(plane, *along)?;
            if curves.iter().map(Vec::len).sum::<usize>() > MAX_SEGMENTS {
                return Err(invalid("too many split curves"));
            }
            curves
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    if c.is_empty() {
                        return Err(invalid("an empty split curve"));
                    }
                    let pieces = curve_pieces(plane, c, one_curve.get(i).map_or(&[], Vec::as_slice))?;
                    swept_patches(&pieces, sweep, reach, res)
                })
                .collect()
        }
        SplitTool::Curves3d { wires } => {
            if wires.iter().map(|w| w.segs.len()).sum::<usize>() > MAX_SEGMENTS {
                return Err(invalid("too many split curves"));
            }
            wires.iter().map(|w| wire_patches(w, reach, res)).collect()
        }
    }
}

/// The resolution of the body a tool splits (a held body's own).
fn resolution_of(body: &Body) -> Result<Resolution> {
    Ok(body.scx()?.resolution())
}

/// Why Split Body by face `face` of `sheet` leaves `body` whole where the face's surface ends
/// inside it and can't be continued past that edge (main's `split_body_not_continued`, #32974,
/// asked only when the split left the body whole). A plane, cylinder or cone runs on by itself,
/// as the port's tool is the face's whole surface: `None`. A bounded surface (a spline's) is the
/// tool as far as its box reaches, and the port does not continue it straight past that box yet:
/// where one of the face's edges ends inside `body`, the typed unported error; else `None` (the
/// surface misses the body or reaches across it).
///
/// # Errors
/// A mesh body or sheet; the face's edges or the body can't be read; unported as above.
pub fn split_body_not_continued(body: &Body, sheet: &Body, face: usize) -> Result<Option<String>> {
    body.require_brep("split body")?;
    sheet.require_brep("a split tool")?;
    let id = sheet.face_id(face).map_err(|_| invalid(format!("the tool body has no face {face}")))?;
    let f = sheet.scx()?.face(id).ok_or_else(|| invalid(format!("the tool body has no face {face}")))?;
    if matches!(f.surface(), Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_)) {
        return Ok(None);
    }
    for e in crate::face_edge_indices(sheet, face) {
        let Some(at) = crate::edge_middle(sheet, e)? else { continue };
        if body.classify_point(at)? == crate::PointClass::Inside {
            return Err(crate::scx::gaps::unported(
                crate::scx::gaps::Gap::Offsets,
                "Split Body by a bounded (spline) face that ends inside the body: its surface continued straight past its edge (main #32974)",
            )
            .into());
        }
    }
    Ok(None)
}

/// Where `plane` crosses a place at which `body` touches itself, so that it has no thickness (or
/// no gap) there, which main names in the refusal of a Split Body (#37661).
///
/// # Errors
/// A mesh body; else unported: scx has no such search, so the refusal keeps its own words.
pub fn touch_on_plane(body: &Body, plane: &Plane) -> Result<Option<Vec3>> {
    let _ = plane;
    body.require_brep("split body")?;
    Err(crate::scx::gaps::unported(crate::scx::gaps::Gap::Helper, "where a plane crosses a place at which a body touches itself (main #37661)")
        .into())
}

/// The surface of face `face` of `body`, whole, facing out of the body.
fn face_patch(body: &Body, face: usize) -> Result<Patch> {
    body.require_brep("a split tool")?;
    let id = body.face_id(face).map_err(|_| invalid(format!("the tool body has no face {face}")))?;
    let f = body.scx()?.face(id).ok_or_else(|| invalid(format!("the tool body has no face {face}")))?;
    // Material in front of the face: its outward side is against the surface's normal.
    let flip = f.shell(FaceSide::Front).region().is_solid();
    Ok(Patch::whole(f.surface().clone(), flip))
}

/// The unit sweep direction of a sketch tool, on the sketch normal's side (`None`: along the
/// normal).
fn sweep_of(plane: &Plane, along: Option<Vec3>) -> Result<Vec3> {
    let n = plane.normal().normalized().ok_or_else(|| invalid("a sketch plane with no normal"))?;
    let Some(d) = along else { return Ok(n) };
    let d = d.normalized().filter(|d| d.is_finite()).ok_or_else(|| invalid("the projection direction must be a nonzero vector"))?;
    if d.dot(n).abs() < 1e-6 {
        return Err(invalid("the projection direction runs along the sketch plane"));
    }
    Ok(if d.dot(n) < 0.0 { -d } else { d })
}

/// One patch ready to measure points against.
struct Measured {
    swept: Swept,
    sign: f64,
}

impl Measured {
    fn new(p: &Patch) -> Measured {
        Measured { swept: p.swept.clone(), sign: if p.flip { -1.0 } else { 1.0 } }
    }

    /// The nearest point of the patch to `p` (its parameters kept in the patch's ranges, a
    /// periodic one taken round to it), and `p`'s offset along the patch's side there.
    fn near(&self, p: Vec3, budget: &mut Budget, stop: &scx_num::budget::Stop) -> Option<Foot> {
        let s = &self.swept.surface;
        let q = xp(p);
        let uv = s.invert(q, None, None, budget, stop).ok()?.into_foot().at;
        let domain = s.domain();
        let fit = |x: f64, range: Option<Extent1d>, period: Option<f64>| -> f64 {
            let Some(r) = range else { return x };
            let (lo, hi) = (r.min(), r.max());
            let mut x = x;
            if let Some(t) = period.filter(|t| *t > 0.0) {
                x = lo + (x - lo).rem_euclid(t);
                // Past the end of a strip: whichever end is nearer round the turn.
                if x > hi && x - hi > lo + t - x {
                    x -= t;
                }
            }
            x.clamp(lo, hi)
        };
        let at = Point2::new(fit(uv.x, self.swept.u, domain.u.period()), fit(uv.y, self.swept.v, domain.v.period()));
        let foot = s.point(at);
        let n = s.normal(at, [Approach::Above; 2])?;
        let off = q - foot;
        let ends = |x: f64, d: &ParamDomain| match d {
            ParamDomain::Periodic { .. } => false,
            d => {
                let step = 1e-9 * x.abs().max(1.0);
                !(d.holds(x - step) && d.holds(x + step))
            }
        };
        let at_end = ends(at.x, &domain.u) || ends(at.y, &domain.v);
        Some(Foot { distance: off.length(), side: off.dot(n.as_vec()) * self.sign, normal: n.as_vec(), at_end, at })
    }
}

/// The nearest point of a patch to a point ([`Measured::near`]).
struct Foot {
    distance: f64,
    /// The offset along the patch's side there.
    side: f64,
    /// The surface's unit normal there.
    normal: XVec3,
    /// On an end of the patch's surface.
    at_end: bool,
    /// Its parameters.
    at: Point2,
}

/// How many zones off a tool a face may be where its side is read ([`ToolSide::leaves_at`]): a
/// contact up to the fourth order goes at most 16 times as far off in a step twice as long.
const FIRST_PAST: f64 = 16.0;

/// How far (radians) a tool's normal may turn from an edge to where a face's side is read.
const MOST_TURN: f64 = 0.45;

/// The proof margin (radians) of the angle between a face and a tool, all along a stretch of the
/// edge they share, for the side the face leaves it on ([`ToolSide::unproved`]): far more than what
/// the recorded accuracies of an edge can turn either normal by. A smaller angle is not proof that
/// the two are tangent, only no proof of the side.
const LEAST_CROSSING: f64 = 1e-3;

/// The angles (radians) that proof looks for in turn, down to the margin. The smaller the angle, the
/// farther a face goes before it is past the edge's zone, and the farther round the normals are read.
const CROSSINGS: [f64; 5] = [0.25, 0.05, 0.01, 3e-3, LEAST_CROSSING];

/// The wider angles tried first in a corner, where a bent surface leaves room for a short way only.
const CORNERS: [f64; 2] = [1.0, 0.5];

/// The angle (radians) from an edge that the way into the corner at its end is looked for along, so
/// the least at which another border may run off from there ([`ToolSide::unproved`]). A narrower
/// corner is not proved: it need not be too narrow, but the way in would get longer and longer.
const LEAST_OPENING: f64 = 0.15;

/// The angles from the edge tried for that way: square ends leave the shorter, steeper ones.
const SLANTS: [f64; 3] = [1.2, 0.5, LEAST_OPENING];

/// How near (mm) the tool must end to an end of a cut to end at that very vertex: what evaluating the
/// two can be off by, beside what the vertex records.
const SAME_END: f64 = 1e-9;

/// How often a stretch of an edge is halved to prove that, and the most work (pieces of either
/// surface): for what is asked once for the edge, and for each attempt at a stretch of it.
const HALVINGS: u32 = 5;

/// How often a stretch and a border are halved, and how many pairs of their pieces are looked at, to
/// prove the room between them ([`opens`]).
const ROOM_HALVINGS: u32 = 10;
const ROOM_PAIRS: u32 = 400;

/// How often the part of a curve beside an end of it is halved ([`Stretch::end_part`]).
const END_HALVINGS: u32 = 64;

/// How many steps, each twice the last, a face's side is read in ([`ToolSide::leaves_at`]).
const READ_STEPS: u32 = 64;

const PROOF_WORK: u64 = 20_000;
const STRETCH_WORK: u64 = 4_000;

/// A side read at an edge ([`ToolSide::leaves`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Told {
    /// The tool's positive side.
    pub(crate) ahead: bool,
    /// The part of the edge's interval it is not proved along, only read at places.
    pub(crate) unproved: Option<[f64; 2]>,
}

/// The box of an enclosure, `None` unless finite.
fn box_of(p: Point3<Ivl>) -> Option<Extent3d> {
    Extent3d::from_corners(Point3::new(p.x.lo, p.y.lo, p.z.lo), Point3::new(p.x.hi, p.y.hi, p.z.hi))
}

/// Whether the line from `a` to `b` in a face's parameters is proved inside the face, by the box
/// round it, or round each half of it, `halvings` deep.
fn all_inside(cells: &mut scx_brep::CellSides<'_>, a: Point2, b: Point2, halvings: u32) -> bool {
    let Some(cell) = Extent2d::spanning(a, b) else { return false };
    if cells.side_of(cell) == Some(scx_brep::UvSide::Inside) {
        return true;
    }
    let m = a.midpoint(b);
    halvings > 0 && all_inside(cells, a, m, halvings - 1) && all_inside(cells, m, b, halvings - 1)
}

/// The most work (cells and corners measured) to prove how far one piece goes from a tool.
const GAP_WORK: u64 = 400_000;

/// Which side of a tool a point is on, the tool's surfaces prepared once for many points.
pub(crate) struct ToolSide(Vec<Measured>);

impl ToolSide {
    fn of_group(g: &[Patch]) -> ToolSide {
        ToolSide(g.iter().map(Measured::new).collect())
    }

    /// The side field of `tool` (one field: a sketch tool with one curve), its patches reaching
    /// past `near`.
    pub(crate) fn of(tool: &SplitTool, near: &Body) -> Result<ToolSide> {
        let mut groups = cutters(tool, &reach_of(near)?, resolution_of(near)?)?;
        match (groups.pop(), groups.is_empty()) {
            (Some(g), true) => Ok(ToolSide::of_group(&g)),
            _ => Err(invalid("one tool at a time")),
        }
    }

    /// The side of `p`: its sign says which, zero on the tool (NaN where it can't be told): the
    /// offset from the nearest patch along its side.
    pub(crate) fn at(&self, p: Vec3) -> f64 {
        let mut budget = crate::scx::budget();
        let stop = crate::scx::call_stop();
        self.0.iter().filter_map(|m| m.near(p, &mut budget, &stop)).min_by(|a, b| a.distance.total_cmp(&b.distance)).map_or(f64::NAN, |f| f.side)
    }

    /// Whether `p` lies on one of the tool's patches, within `tol` (not where it can't be told).
    fn holds(&self, p: Vec3, tol: f64) -> bool {
        let mut budget = crate::scx::budget();
        let stop = crate::scx::call_stop();
        self.0.iter().filter_map(|m| m.near(p, &mut budget, &stop)).any(|f| f.distance <= tol)
    }

    /// [`ToolSide::at`] for a tool of one whole surface, where it means a side of it: `None` past
    /// an end of the surface, where the nearest point is on that end and the offset does not run
    /// square to the surface. There the sign changes from place to place with nothing crossed.
    pub(crate) fn beside(&self, p: Vec3) -> Option<f64> {
        self.foot_beside(p).map(|f| f.side)
    }

    /// [`ToolSide::beside`]'s nearest point.
    fn foot_beside(&self, p: Vec3) -> Option<Foot> {
        let [m] = self.0.as_slice() else { return None };
        let f = m.near(p, &mut crate::scx::budget(), &crate::scx::call_stop())?;
        let along = (f.distance * f.distance - f.side * f.side).max(0.0).sqrt();
        (f.side.is_finite() && !(f.at_end && along > 1e-3 * f.distance + 1e-9)).then_some(f)
    }

    /// The side of the tool (one whole surface) that face `face` of `body`, a piece the tool has
    /// cut, leaves edge `edge` on: `true` its positive side. Read at a quarter, half and three
    /// quarters of the edge ([`ToolSide::leaves_at`]; where one of them reads nothing, once more
    /// beside it), whatever the face does farther on. `None` unless all three say the same. What
    /// is not proved between them comes with it ([`ToolSide::unproved`]): all of the edge where the
    /// tool ends at one of the three.
    pub(crate) fn leaves(&self, body: &Body, edge: scx_brep::Edge<'_>, face: usize) -> Result<Option<Told>> {
        let id = body.face_id(face)?;
        let mut fins = edge.fins().filter(|f| f.face == id);
        // A seam of the face has it on both sides.
        let (Some(fin), None, Some(f)) = (fins.next(), fins.next(), body.scx()?.face(id)) else { return Ok(None) };
        let mut said = None;
        let mut ends = false;
        for at in [[0.25, 0.3125], [0.5, 0.5625], [0.75, 0.6875]] {
            let mut read = None;
            for t in at {
                read = self.leaves_at(f, edge, fin.sense, t, body.size());
                if read.is_some() {
                    break;
                }
            }
            if crate::stop::current().is_some_and(|s| s.is_stopped()) {
                return Err(KernelError::Stopped("trim: stopped".into()));
            }
            let Some((ahead, end)) = read else { return Ok(None) };
            if said.is_some_and(|s| s != ahead) {
                return Ok(None);
            }
            (said, ends) = (Some(ahead), ends || end);
        }
        let Some(ahead) = said else { return Ok(None) };
        let unproved = match edge.shape() {
            scx_brep::EdgeShape::Curve { interval, .. } if ends => Some([interval.min(), interval.max()]),
            _ => self.unproved(f, edge)?,
        };
        Ok(Some(Told { ahead, unproved }))
    }

    /// The part of edge `edge`'s interval along which the side face `f` leaves it on is not proved to
    /// be one and the same (`None`: it is, all along).
    ///
    /// A stretch of the edge is proved by a way into the face from each of its points that gets past
    /// the zone, for one of the angles [`CROSSINGS`]. With `n` the tool's normal beside the stretch,
    /// a point's height is its offset along `n` from the tool, followed from the edge on:
    ///
    /// - **The tool below the way is followed from the edge on.** All its normals within reach lie
    ///   within an eighth of a turn of `n`, so about each of its points it is a graph over the plane
    ///   square to `n`, and the point below the way moves on with it, without a jump, on the
    ///   sheet that the edge lies on, for as long as it does not come to an end of the tool. That
    ///   does not say that the tool covers the plane once: a shallow helicoid's coils lie over each
    ///   other, all facing nearly one way. It is the condition that heights are measured from
    ///   the edge's own sheet, never from the nearest: from there `sqrt 2` times the zone is an
    ///   offset of a zone. Which side of that sheet the face leaves this cut on is all that is
    ///   asked, so what else of the tool lies over it does not matter; a read whose foot is on
    ///   another sheet proves nothing.
    /// - **The way rises all along at the sine of that angle or more:** it is the way of steepest
    ///   rise, and the angle between any normal of the face and any of the tool within reach is
    ///   bounded off 0 and off a half turn, by a cone of the face's normals over the edge's image
    ///   and the angles from its axis to the others (`scx_surface::Surface::{normal_cone_over,
    ///   normal_angle_over}`). So it is past the height within the height over that sine, wherever
    ///   along it the angle changes, and it can't come back to the edge, where the height is 0.
    /// - **It stays in the face, and its foot in the tool:** every other border of the face is proved
    ///   farther than that way from the stretch, and every end of the tool's surface farther than the
    ///   way and the height ([`opens`]), with room for how far off the edge and the border may
    ///   lie: what is recorded of them, and the edge's distance from the tool as measured.
    ///
    /// Near a vertex where a border meets the edge there is no such room, only an opening. There
    /// `corner` proves it: straight on at one of the angles [`SLANTS`] from the edge, away from the
    /// vertex, for as long as it takes to get past the height at the least rise there. In a box
    /// that holds all of that way, the normals of both surfaces and the tangents of the edge and of
    /// each border that ends at that vertex turn too little to eat up half the rise planes would
    /// give, or the opening left beyond that angle; and everything else that bounds either surface
    /// is out of the box or farther from the edge than the way goes.
    ///
    /// Which borders end there is the body's own record, its vertex; a border of the tool, which is
    /// no part of the body, must pass through the vertex to what it records ([`SAME_END`]).
    ///
    /// A stretch without that proof is halved, and what is left of it is not proved. That the three
    /// reads were made against the sheet of the tool the edge lies on, not one folded back or coiled
    /// over it, is checked at each read ([`ToolSide::leaves_at`]).
    fn unproved(&self, f: scx_brep::Face<'_>, edge: scx_brep::Edge<'_>) -> Result<Option<[f64; 2]>> {
        let scx_brep::EdgeShape::Curve { curve, interval } = edge.shape() else { return Ok(None) };
        let whole = [interval.min(), interval.max()];
        let tool = self.whole_surface()?;
        let id = f.id();
        let image = edge.uses_on(|g| g.id() == id).next().map(|u| u.geom());
        let (Some(UseGeom::Pcurve { curve: image, .. }), true, Some(window)) =
            (image, closed_in(&tool.domain().u) && closed_in(&tool.domain().v), f.uv_box())
        else {
            return Ok(Some(whole));
        };
        let domain = tool.domain().working(Clamp::Sample, Clamp::Sample);
        // The tool's surface as a sheet: its edges are where it ends (one that closes has a seam there).
        let Ok(sheet) = crate::scx::with_cx(|cx| scx_make::face(tool, &scx_make::Bound::Box(domain), cx)) else {
            return Ok(Some(whole));
        };
        let Some(sheet_face) = sheet.body.face(sheet.faces) else { return Ok(Some(whole)) };
        let (mut budget, stop) = (Budget::new(PROOF_WORK), crate::scx::call_stop());
        let own = edge.ends();
        let ends = whole.map(|t| curve.point(t));
        let cut = Stretch { curve, over: whole, ends: own.map(|v| Some(End::Vertex(v))) };
        let borders = borders_of(f, Some(edge.id()));
        let known = [edge.start(), edge.end()].map(|v| v.accuracy().map_or(0.0, |r| r.acc.length().mm()));
        let at = known.map(|v| v + edge.accuracy().map_or(0.0, |r| r.acc.length().mm()) + SAME_END);
        let tool_ends: Vec<Stretch<'_>> =
            borders_of(sheet_face, None).into_iter().flat_map(|b| b.ended_at([0, 1].map(|k| (own[k], ends[k], at[k])), &mut budget, &stop)).collect();
        // How far off the edge lies: from its image on the face and any border of that from its own, by
        // what is recorded of them, and from the tool, measured.
        let placed =
            |u: scx_brep::Use<'_>| [u.bound(), u.edge().accuracy()].into_iter().flatten().map(|r| r.acc.length().mm()).fold(SAME_END, f64::max);
        let on_face = f.uses().filter(|u| u.edge().id() == edge.id()).map(placed).fold(SAME_END, f64::max);
        let off = on_face + f.uses().map(placed).fold(SAME_END, f64::max);
        let aim = scx_surface::Aim::Width(0.1 * zone_of(edge));
        let on_tool = match scx_surface::curve_surface_gap(curve, interval, tool, aim, &mut Budget::new(GAP_WORK), &stop) {
            Ok(gap) | Err(scx_surface::GapError::Undecided { reached: gap, .. }) => gap.upper(),
            Err(_) => return Ok(Some(whole)),
        };
        // How high above the tool, along one normal of it, a point must be to show a side.
        let height = std::f64::consts::SQRT_2 * (zone_of(edge) * (1.0 + scx_surface::NEAR) + on_tool) + on_face;
        if !height.is_finite() {
            return Ok(Some(whole));
        }
        let quarter = std::f64::consts::FRAC_PI_2;
        let eighth = std::f64::consts::FRAC_PI_4;
        // How far off 0 and a half turn angles from `lo` to `hi` stay, give or take `half`.
        let margin = |lo: f64, hi: f64, half: f64| lo.min(std::f64::consts::PI - hi) - half;
        // How far the face goes to be `height` off the tool, crossing it at `angle` at least.
        let way = |angle: f64| height / angle.min(quarter).det_sin();
        // One cone for a whole surface is enough for most, and costs least.
        let (all, all_face) = (tool.normal_cone_over(domain), f.surface().normal_cone_over(window));
        // The least angle between the two surfaces within `reach` of the edge over `[a, b]`, where the
        // tool is one graph there.
        let crossing = |a: f64, b: f64, reach: f64, budget: &mut Budget| -> Option<f64> {
            if let (Some((to, turn)), Some((axis, half))) = (all, all_face)
                && turn < eighth
                && let Ok(x) = axis.angle_between(to)
                && margin(x, x, half + turn) > LEAST_CROSSING
            {
                return Some(margin(x, x, half + turn));
            }
            let near = box_of(curve.enclose_over(a, b))?.expanded(reach)?;
            let under = tool.invert(curve.point(0.5 * (a + b)), None, Some(&domain), budget, &stop).ok()?.into_foot().at;
            let up = tool.normal(under, [Approach::Above; 2])?.as_vec();
            let mut normals = |surface: &Surface, over: Extent2d, axis: XVec3| -> Option<[f64; 2]> {
                let mut outside = |r: Extent2d| surface.box_over(r).is_some_and(|b| b.are_disjoint(&near, 0.0));
                surface.normal_angle_over(over, axis, &mut outside, budget, &stop).ok()?
            };
            let uv = image.enclose_over(a, b);
            let (axis, _) = f.surface().normal_cone_over(Extent2d::from_bounds(uv.x.lo, uv.y.lo, uv.x.hi, uv.y.hi)?)?;
            let [_, turn] = normals(tool, domain, up)?;
            let [_, half] = normals(f.surface(), window, axis)?;
            let [lo, hi] = normals(tool, domain, axis)?;
            (turn < eighth && lo <= hi).then(|| margin(lo, hi, half))
        };
        // Whether the sides show in the corner at end `k` of the edge by a way `slanted` so far from it,
        // crossing at `least` at least. `room`, what the rest of the stretch is proved to have beside it.
        let corner = |k: usize, slanted: f64, least: f64, room: f64, budget: &mut Budget| -> Option<bool> {
            // Farther from the vertex the opening leaves that room; from there on in, the way.
            let from = room / LEAST_OPENING.det_sin();
            let size = from + 2.0 * height / (slanted.det_sin() * least.det_sin()) + height + off;
            let near = Extent3d::from_point(ends[k])?.expanded(size)?;
            let (up, half) = cone_beside(f.surface(), ends[k], &near, size, budget, &stop)?;
            let (to, turn) = cone_beside(tool, ends[k], &near, size, budget, &stop)?;
            let beside = cut.end_part(k, size)?;
            let (run, bend) = beside.way_from(k)?;
            let spread = half + turn + bend;
            let x = up.angle_between(to).ok()?;
            let angle = margin(x, x, half + turn);
            let rise = slanted.det_sin() * angle.min(quarter).det_sin();
            if !(angle > least && spread <= 0.25 * rise) {
                return Some(false);
            }
            // So long is the way: it rises at half of `rise` at least.
            let way = height / (rise - 2.0 * spread);
            let here = Some(End::Vertex(own[k]));
            for (b, room) in borders.iter().map(|b| (b, way + off)).chain(tool_ends.iter().map(|b| (b, way + height + off))) {
                let [mut lo, mut hi] = b.over;
                for j in [0, 1].into_iter().filter(|j| b.ends[*j] == here) {
                    // All of one that is shorter than that.
                    let part = b.end_part(j, size).unwrap_or(*b);
                    let (away, wide) = part.way_from(j)?;
                    if run.angle_between(away).ok()? <= slanted + 2.0 * (spread + wide) {
                        return Some(false);
                    }
                    if j == 0 { lo = part.over[1] } else { hi = part.over[0] }
                }
                let far = Stretch { over: [lo, hi], ends: [None; 2], ..*b };
                if lo < hi && !far.keeps_out_of(&near, &stop) && !opens(&beside, &far, room, &stop) {
                    return Some(false);
                }
            }
            Some(true)
        };
        let met = own.map(|v| borders.iter().chain(&tool_ends).any(|b| b.ends.contains(&Some(End::Vertex(v)))));
        let proved = |a: f64, b: f64| -> bool {
            // Each stretch has its own, so that a narrow one leaves the rest theirs.
            let mut budget = Budget::new(STRETCH_WORK);
            let ([first, last], [t0, t1]) = (cut.ends, whole);
            let to = |t: f64, end| if t == t0 || t == t1 { end } else { Some(End::Cut(t.to_bits())) };
            let stretch = Stretch { curve, over: [a, b], ends: [to(a, first), to(b, last)] };
            let rest = [Stretch { curve, over: [t0, a], ends: [first, to(a, first)] }, Stretch { curve, over: [b, t1], ends: [to(b, last), last] }];
            let room = |angle: f64| {
                let room = way(angle) + off;
                rest.iter().filter(|r| r.over[0] < r.over[1]).chain(&borders).all(|c| opens(&stretch, c, room, &stop))
                    && tool_ends.iter().all(|c| opens(&stretch, c, room + height, &stop))
            };
            // A stretch that turns back could close the strip off itself. Then without the least room
            // any crossing needs, there is no use in looking for the angle.
            stretch.way_from(0).is_some_and(|(_, wide)| wide < eighth)
                && room(quarter)
                && CROSSINGS.iter().any(|least| {
                    let reach = way(*least) + height + off;
                    crossing(a, b, reach, &mut budget).is_some_and(|angle| {
                        let room_there = way(angle) + off + height;
                        angle > *least
                            && room(angle)
                            && [(0, a == t0), (1, b == t1)].into_iter().filter(|(k, at)| *at && met[*k]).all(|(k, _)| {
                                SLANTS.iter().any(|slanted| {
                                    CORNERS.iter().chain(&CROSSINGS).any(|least| corner(k, *slanted, *least, room_there, &mut budget) == Some(true))
                                })
                            })
                    })
                })
        };
        let mut left: Option<[f64; 2]> = None;
        let mut open = vec![(whole, 0)];
        while let Some(([a, b], depth)) = open.pop() {
            if stop.is_set() {
                break;
            }
            if proved(a, b) {
                continue;
            }
            let m = a.midpoint(b);
            if depth < HALVINGS && a < m && m < b {
                open.extend([([a, m], depth + 1), ([m, b], depth + 1)]);
            } else {
                left = Some(left.map_or([a, b], |[lo, hi]| [lo.min(a), hi.max(b)]));
            }
        }
        if crate::stop::current().is_some_and(|s| s.is_stopped()) {
            return Err(KernelError::Stopped("trim: stopped".into()));
        }
        Ok(left)
    }

    /// [`ToolSide::leaves`] at the share `share` of the edge's interval: going into the face there,
    /// square to the edge, the side of the first point of the face past the edge's zone
    /// ([`zone_of`]).
    ///
    /// The points are the feet on the face's surface of steps that double, joined by lines of its
    /// parameters, which count only while all of them is proved inside the face
    /// (`scx_brep::CellSides`): the tool cuts a face wherever it crosses it, so no crossing lies on
    /// them, and they can't reach a part of the face that lies beside it folded back. The point past
    /// the zone must be no more than [`FIRST_PAST`] zones off, so that the face has only just left
    /// the tool, and the tool's normal there must be near the one at the edge. `None` where any of
    /// that fails, or the tool ends beside the way; with the side, whether that proves nothing: the
    /// tool ends right at the edge or the point, or the point below is not shown to be on the part
    /// of the tool the edge lies on ([`ToolSide::one_sheet`]).
    fn leaves_at(&self, f: scx_brep::Face<'_>, edge: scx_brep::Edge<'_>, sense: Sense, share: f64, size: f64) -> Option<(bool, bool)> {
        let scx_brep::EdgeShape::Curve { curve, interval } = edge.shape() else { return None };
        let zone = zone_of(edge);
        let past = zone * (1.0 + scx_surface::NEAR);
        let jet = curve.jet::<1>(interval.min() + share * (interval.max() - interval.min()), Approach::Above);
        let start = self.foot_beside(v3(jet.point))?;
        let (surface, window) = (f.surface(), f.uv_box()?);
        let (mut budget, stop) = (crate::scx::budget(), crate::scx::call_stop());
        let mut foot = |p: Point3| surface.invert(p, None, Some(&window), &mut budget, &stop).ok().map(|i| i.into_foot().at);
        // A face's loops run about its natural normal, so the way in is the frame's y.
        let run = if sense == Sense::Forward { jet.d[0] } else { -jet.d[0] };
        let up = surface.normal(foot(jet.point)?, [Approach::Above; 2])?;
        let inward = Frame::new(jet.point, up.as_vec(), run)?.y().as_vec();
        let mut cells = f.cell_sides();
        // Just past the zone, so that a piece little wider than it is read too.
        let mut step = 1.01 * zone;
        let mut before: Option<Point2> = None;
        for _ in 0..READ_STEPS {
            if step > size || stop.is_set() {
                return None;
            }
            let at = foot(jet.point + inward * step)?;
            let clear = match before {
                Some(b) => all_inside(&mut cells, b, at, 6),
                // The first point: beside the edge, not on a part of the face farther off.
                None => cells.side_of_point(at) == Some(scx_brep::UvSide::Inside) && (surface.point(at) - jet.point).length() <= 2.0 * step,
            };
            if !clear {
                // So near the edge its own accuracy may hide which side of it this is.
                if before.is_none() && step < FIRST_PAST * zone {
                    step *= 2.0;
                    continue;
                }
                return None;
            }
            let there = self.foot_beside(v3(surface.point(at)))?;
            if there.normal.angle_between(start.normal).is_ok_and(|a| a < MOST_TURN) {
                if there.side.abs() > past {
                    return (there.side.abs() <= FIRST_PAST * past)
                        .then(|| (there.side > 0.0, start.at_end || there.at_end || !self.one_sheet(start.at, there.at, step)));
                }
            } else {
                return None;
            }
            before = Some(at);
            step *= 2.0;
        }
        None
    }

    /// Whether the tool (one whole surface) runs on from its point at `a` to the one at `b`, a read's
    /// two feet, as one graph over the plane square to its normal `n` at `a`: so that the second is
    /// not on another part of it lying over the first, folded back or a coil farther on.
    ///
    /// A way on the tool joins them: the straight one in its parameters, or, only where a
    /// direction really repeats ([`ParamDomain::Periodic`]), two such by one point of the seam. An open gap
    /// between two ends, however narrow, is no way. All of it lies within `far` of the first
    /// point. In a box `sqrt 2` times as far about that point the tool has no end, and all its
    /// normals lie within [`MOST_TURN`] of `n`. So from the first point it can be followed over
    /// every straight line of that plane, for `far`: those never leave the box, nor
    /// reach an end. That makes one graph over a disc, whose points are each reached one way only, and
    /// the way between the feet, which starts on it and stays over the disc, stays on it. What
    /// else of the tool lies over the disc is another sheet, and does not matter.
    fn one_sheet(&self, a: Point2, b: Point2, step: f64) -> bool {
        let Ok(tool) = self.whole_surface() else { return false };
        let (mut budget, stop) = (Budget::new(STRETCH_WORK), crate::scx::call_stop());
        let of = tool.domain();
        let domain = of.working(Clamp::Sample, Clamp::Sample);
        let from = tool.point(a);
        let Some(n) = tool.normal(a, [Approach::Above; 2]) else { return false };
        // How far a way goes from the first point, at most.
        let far = |legs: &[[Point2; 2]]| -> Option<f64> {
            legs.iter()
                .map(|leg| {
                    let b = tool.box_over(Extent2d::hull(*leg)?)?;
                    Some(b.corners().into_iter().map(|c| (c - from).length()).fold(0.0, f64::max))
                })
                .try_fold(0.0, |most: f64, one| Some(most.max(one?)))
        };
        let one_graph = |legs: &[[Point2; 2]], budget: &mut Budget| -> Option<bool> {
            let far = far(legs)?;
            if far.is_nan() || far > 8.0 * step {
                return Some(false);
            }
            let near = Extent3d::from_point(from)?.expanded(std::f64::consts::SQRT_2 * far * (1.0 + scx_surface::NEAR) + SAME_END)?;
            let mut outside = |r: Extent2d| tool.box_over(r).is_some_and(|b| b.are_disjoint(&near, 0.0));
            let [_, turn] = tool.normal_angle_over(domain, n.as_vec(), &mut outside, budget, &stop).ok()??;
            Some(turn < MOST_TURN && ends_keep_out_of(tool, &near, &stop))
        };
        if one_graph(&[[a, b]], &mut budget) == Some(true) {
            return true;
        }
        let (lo, hi) = (domain.min(), domain.max());
        let mid = a.midpoint(b);
        let seams = [(&of.u, [Point2::new(lo.x, mid.y), Point2::new(hi.x, mid.y)]), (&of.v, [Point2::new(mid.x, lo.y), Point2::new(mid.x, hi.y)])];
        seams.into_iter().filter(|(d, _)| matches!(d, ParamDomain::Periodic { .. })).any(|(_, [p, q])| {
            // The same point of the seam, by either end of the period.
            [[p, q], [q, p]].into_iter().any(|[out, back]| one_graph(&[[a, out], [back, b]], &mut budget) == Some(true))
        })
    }

    /// The tool's surface, where it is one whole surface: a plane's or a face's.
    fn whole_surface(&self) -> Result<&Surface> {
        match self.0.as_slice() {
            [Measured { swept: Swept { surface, u: None, v: None }, .. }] => Ok(surface),
            _ => Err(KernelError::Internal("trim: a tool of one whole surface is needed here".into())),
        }
    }

    /// Whether the tool's surface ends somewhere of itself (a spline's box, a torus through its own
    /// axis): one that runs on without end cuts every face it crosses right through, while the
    /// split drops a cut that ends inside a face where another cuts that body.
    pub(crate) fn may_stop_short(&self) -> Result<bool> {
        Ok(match self.whole_surface()? {
            Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) => false,
            Surface::Torus(t) => t.major().mm() <= t.minor().mm(),
            _ => true,
        })
    }

    /// Whether the whole of edge `e` lies on the tool (one whole surface): within one zone of it,
    /// the larger of scx's default zone and the edge's own recorded accuracy ([`zone_of`]). The
    /// tool's surface is exact. Proved either way (`scx_surface::curve_surface_gap`), or
    /// [`Held::Unsure`]: a gap that is the zone to a millionth of it, or one the search can't
    /// bracket finer.
    pub(crate) fn holds_edge(&self, e: scx_brep::Edge<'_>) -> Result<Held> {
        let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() else { return Ok(Held::Off) };
        let zone = zone_of(e);
        let surface = self.whole_surface()?;
        let (mut budget, stop) = (crate::scx::budget(), crate::scx::call_stop());
        let aim = scx_surface::Aim::Decide { allowance: zone, width: 1e-6 * zone };
        match scx_surface::curve_surface_gap(curve, interval, surface, aim, &mut budget, &stop) {
            Ok(gap) => Ok(Held::by(gap, zone)),
            Err(scx_surface::GapError::Undecided { why: scx_surface::Short::Stopped, .. }) => Err(KernelError::Stopped("trim: stopped".into())),
            Err(scx_surface::GapError::Undecided { reached, .. }) => Ok(Held::by(reached, zone)),
            Err(e) => Err(KernelError::Failed(format!("trim: whether a join lies on the tool can't be told: {e}"))),
        }
    }

    /// The side of the tool (one whole surface: a plane's or a face's) that face `face` of
    /// `body` goes farther than `zone` out on. The face is a piece the tool has cut. A tool that runs on
    /// without end cuts a face wherever it crosses it, so a piece lies on one side of it and any
    /// of its points past `zone` says which (for a tool that ends somewhere a piece may pass
    /// round the end: [`ToolSide::leaves`]): `inner`, a point inside it, where that is one; else the point scx proves
    /// past `zone`, or its proof that there is none (`scx_bodyq::face_surface_gap`, over the face
    /// as trimmed, never samples). A piece that goes just as far as `zone`, to what can be proved,
    /// is [`Reach::Unsure`].
    pub(crate) fn beyond(&self, body: &Body, face: usize, inner: Option<Vec3>, zone: f64) -> Result<Reach> {
        let at_inner = inner.map(|p| self.at(p)).filter(|s| s.is_finite());
        // Past the zone by more than its evaluation can be off; nearer, the proof decides.
        if let Some(s) = at_inner.filter(|s| s.abs() > zone * (1.0 + scx_surface::NEAR)) {
            return Ok(Reach::side(s));
        }
        let surface = self.whole_surface()?;
        // A piece whose edge runs just as far off as `zone` is cut finer all along that edge, and
        // would use up any budget: it can't be told, and need not take minutes to say so.
        let (mut budget, stop) = (Budget::new(GAP_WORK), crate::scx::call_stop());
        let gap = scx_bodyq::face_surface_gap(body.scx()?, body.face_id(face)?, None, surface, Length::from_mm(zone), &mut budget, &stop)
            .map_err(|e| KernelError::Failed(format!("trim: how far a piece goes from the tool: {e}")))?;
        match gap {
            scx_bodyq::FaceGap::Bounded { .. } => Ok(Reach::Within),
            scx_bodyq::FaceGap::Exceeds { at, .. } => {
                let s = self.at(v3(at));
                if s.is_finite() && s != 0.0 { Ok(Reach::side(s)) } else { Ok(Reach::Unsure { lean: None }) }
            }
            scx_bodyq::FaceGap::Undecided { why: scx_surface::Short::Stopped, .. } => Err(KernelError::Stopped("trim: stopped".into())),
            scx_bodyq::FaceGap::Undecided { .. } => Ok(Reach::Unsure { lean: at_inner.filter(|s| *s != 0.0).map(|s| s > 0.0) }),
        }
    }
}

/// What a stretch ends at: a vertex of the body, or the parameter an edge is parted at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Vertex(VertexId),
    Cut(u64),
}

/// A stretch of a curve: an edge's, or a border's.
#[derive(Clone, Copy)]
struct Stretch<'a> {
    curve: &'a Curve,
    over: [f64; 2],
    /// What it ends at, where that is known: two stretches meet there that end at the same.
    ends: [Option<End>; 2],
}

impl<'a> Stretch<'a> {
    /// The stretch, a border of the tool, with the vertices `at` it passes through as ends of it: each
    /// with its place and how near is there. It is parted at those inside it.
    fn ended_at(self, at: [(VertexId, Point3, f64); 2], budget: &mut Budget, stop: &scx_num::budget::Stop) -> Vec<Stretch<'a>> {
        let [lo, hi] = self.over;
        let mut stops = vec![(lo, None), (hi, None)];
        for (id, p, near) in at {
            let end = Some(End::Vertex(id));
            let through = |t: f64| self.curve.point(t).closer_than(near, p);
            if through(lo) || through(hi) {
                stops.iter_mut().filter(|(t, _)| (*t == lo || *t == hi) && through(*t)).for_each(|s| s.1 = end);
            } else if let Some(domain) = Extent1d::new(lo, hi)
                && let Ok(foot) = self.curve.invert_within(p, Some(&domain), budget, stop)
                && let t = foot.into_foot().at
                && through(t)
                && lo < t
                && t < hi
            {
                stops.push((t, end));
            }
        }
        stops.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        stops.windows(2).filter(|w| w[0].0 < w[1].0).map(|w| Stretch { over: [w[0].0, w[1].0], ends: [w[0].1, w[1].1], ..self }).collect()
    }

    fn halves(self) -> Option<[Stretch<'a>; 2]> {
        let [a, b] = self.over;
        let m = a.midpoint(b);
        (a < m && m < b)
            .then_some([Stretch { over: [a, m], ends: [self.ends[0], None], ..self }, Stretch { over: [m, b], ends: [None, self.ends[1]], ..self }])
    }

    /// The direction it runs off in from its end `end`, and the half angle of a cone about that
    /// which holds all its tangents (`scx_curve::Curve::tangent_cone`).
    fn way_from(self, end: usize) -> Option<(XVec3, f64)> {
        let c = self.curve.tangent_cone(self.over[0], self.over[1])?;
        Some((if end == 0 { c.axis } else { -c.axis }, c.half_angle))
    }

    /// Its part from its end `end` on that goes at least twice `size` off from there, and little
    /// farther; `None` where all of it goes no farther.
    fn end_part(self, end: usize, size: f64) -> Option<Stretch<'a>> {
        let [lo, hi] = self.over;
        let (at, mut far) = if end == 0 { (lo, hi) } else { (hi, lo) };
        let p = self.curve.point(at);
        let gone = |t: f64| !self.curve.point(t).closer_than(2.0 * size, p);
        // One that closes on itself has its farthest point about halfway.
        if !gone(far) {
            far = at.midpoint(far);
        }
        if !gone(far) {
            return None;
        }
        // Each step must come strictly nearer the end; else, or after so many, `far` does as it is:
        // it is one that goes far enough, only farther than need be.
        let stop = crate::scx::call_stop();
        for _ in 0..END_HALVINGS {
            let near = at.midpoint(far);
            if near == at || near == far || stop.is_set() || !gone(near) {
                break;
            }
            far = near;
        }
        Some(Stretch { over: [at.min(far), at.max(far)], ..self })
    }

    /// Whether all of it is proved outside `near` (`scx_curve::Curve::enclose_over`, halved).
    fn keeps_out_of(self, near: &Extent3d, stop: &scx_num::budget::Stop) -> bool {
        let mut open = vec![self];
        let mut looked = 0;
        while let Some(s) = open.pop() {
            looked += 1;
            if box_of(s.curve.enclose_over(s.over[0], s.over[1])).is_some_and(|b| b.are_disjoint(near, 0.0)) {
                continue;
            }
            match s.halves() {
                Some(two) if looked < ROOM_PAIRS && !stop.is_set() => open.extend(two),
                _ => return false,
            }
        }
        true
    }
}

/// Whether every end of `surface` is proved outside `near`: the sides of its parameters, but for a
/// direction that repeats. One that only comes back to where it started has two ends here.
fn ends_keep_out_of(surface: &Surface, near: &Extent3d, stop: &scx_num::budget::Stop) -> bool {
    let of = surface.domain();
    let (lo, hi) = {
        let d = of.working(Clamp::Sample, Clamp::Sample);
        (d.min(), d.max())
    };
    let mut open = Vec::new();
    if !matches!(of.u, ParamDomain::Periodic { .. }) {
        open.extend([lo.x, hi.x].map(|x| [Point2::new(x, lo.y), Point2::new(x, hi.y)]));
    }
    if !matches!(of.v, ParamDomain::Periodic { .. }) {
        open.extend([lo.y, hi.y].map(|y| [Point2::new(lo.x, y), Point2::new(hi.x, y)]));
    }
    let mut looked = 0;
    while let Some([a, b]) = open.pop() {
        looked += 1;
        if Extent2d::hull([a, b]).and_then(|r| surface.box_over(r)).is_some_and(|b| b.are_disjoint(near, 0.0)) {
            continue;
        }
        let m = a.midpoint(b);
        if looked >= ROOM_PAIRS || m == a || m == b || stop.is_set() {
            return false;
        }
        open.extend([[a, m], [m, b]]);
    }
    true
}

/// A cone proved to hold every normal of `surface` on the part of it about `p`, a point on it, that can be
/// reached from there without leaving `near`, a box that goes `size` out from `p`: over a rectangle of its
/// parameters whose sides all lie outside that box, but those where the surface ends. `None` where
/// none such is found, or the surface closes there.
fn cone_beside(surface: &Surface, p: Point3, near: &Extent3d, size: f64, budget: &mut Budget, stop: &scx_num::budget::Stop) -> Option<(XVec3, f64)> {
    let domain = surface.domain().working(Clamp::Sample, Clamp::Sample);
    let at = surface.invert(p, None, Some(&domain), budget, stop).ok()?.into_foot().at;
    let jet = surface.jet::<1>(at, [Approach::Above; 2]);
    let (du, dv) = (size / jet.get(1, 0)?.length(), size / jet.get(0, 1)?.length());
    let (all_u, all_v) = (domain.x_interval(), domain.y_interval());
    let here = Extent2d::from_bounds(at.x, at.y, at.x, at.y)?;
    [2.0, 4.0, 8.0].into_iter().find_map(|k| {
        let r = here.expanded_vec(scx_num::vector2d::Vec2::new(k * du, k * dv))?.intersect(domain)?;
        let (u, v) = (r.x_interval(), r.y_interval());
        let clear = |a: f64, b: f64, side: &dyn Fn(f64, f64) -> Option<Extent2d>| {
            const PARTS: u32 = 16;
            let t = |i: u32| a + (b - a) * f64::from(i) / f64::from(PARTS);
            (0..PARTS).all(|i| side(t(i), t(i + 1)).and_then(|s| surface.box_over(s)).is_some_and(|b| b.are_disjoint(near, 0.0)))
        };
        // Where it is cut off by an end of the surface, that must be an end, not a seam.
        let u_ends = !surface.point(Point2::new(all_u.min(), at.y)).closer_than(size, surface.point(Point2::new(all_u.max(), at.y)));
        let v_ends = !surface.point(Point2::new(at.x, all_v.min())).closer_than(size, surface.point(Point2::new(at.x, all_v.max())));
        let held = [u.min(), u.max()]
            .into_iter()
            .all(|x| if x <= all_u.min() || x >= all_u.max() { u_ends } else { clear(v.min(), v.max(), &|a, b| Extent2d::from_bounds(x, a, x, b)) })
            && [v.min(), v.max()].into_iter().all(|y| {
                if y <= all_v.min() || y >= all_v.max() { v_ends } else { clear(u.min(), u.max(), &|a, b| Extent2d::from_bounds(a, y, b, y)) }
            });
        if held { surface.normal_cone_over(r) } else { None }
    })
}

/// The curves that bound `f`, but for edge `but`. A seam bounds nothing: the face runs on across it.
/// Nor does an edge collapsed to a point, a pole.
fn borders_of<'a>(f: scx_brep::Face<'a>, but: Option<scx_brep::EdgeId>) -> Vec<Stretch<'a>> {
    let mut uses: BTreeMap<scx_brep::EdgeId, usize> = BTreeMap::new();
    for u in f.uses() {
        *uses.entry(u.edge().id()).or_default() += 1;
    }
    f.uses()
        .map(|u| u.edge())
        .filter(|e| Some(e.id()) != but && uses.get(&e.id()) == Some(&1))
        .filter_map(|e| match e.shape() {
            scx_brep::EdgeShape::Curve { curve, interval } => {
                Some(Stretch { curve, over: [interval.min(), interval.max()], ends: e.ends().map(|v| Some(End::Vertex(v))) })
            }
            scx_brep::EdgeShape::Collapsed => None,
        })
        .collect()
}

/// Whether the border `border` is proved to leave `room` beside `stretch`: nowhere nearer to it than
/// that (`scx_curve::Curve::proved_apart`), but where the two end at the same ([`End`]). There the two
/// must run off from it at [`LEAST_OPENING`] at least, by cones of their tangents, which leaves the
/// room from `room` over the sine of that on, and says nothing nearer the end: `corner` in
/// [`ToolSide::unproved`] does. `false` proves nothing.
fn opens(stretch: &Stretch<'_>, border: &Stretch<'_>, room: f64, stop: &scx_num::budget::Stop) -> bool {
    let apart = |s: Stretch<'_>, c: Stretch<'_>| -> Option<bool> {
        let (over, other) = (Extent1d::new(s.over[0], s.over[1])?, Extent1d::new(c.over[0], c.over[1])?);
        s.curve.proved_apart(over, c.curve, other, Length::from_mm(room), stop).ok()
    };
    let mut open = vec![(*stretch, *border, 0)];
    let mut pairs = 0;
    while let Some((s, c, depth)) = open.pop() {
        pairs += 1;
        if pairs > ROOM_PAIRS || stop.is_set() {
            return false;
        }
        let shared: Vec<[usize; 2]> =
            [[0, 0], [0, 1], [1, 0], [1, 1]].into_iter().filter(|[i, j]| s.ends[*i].is_some() && s.ends[*i] == c.ends[*j]).collect();
        let clear = match shared.as_slice() {
            [] if apart(s, c) == Some(true) => true,
            [] => return false,
            [[i, j]] => match (s.way_from(*i), c.way_from(*j)) {
                (Some((a, wide)), Some((b, other))) => a.angle_between(b).is_ok_and(|x| x > wide + other + LEAST_OPENING),
                _ => false,
            },
            _ => false,
        };
        if clear {
            continue;
        }
        let (Some(a), Some(b), true) = (s.halves(), c.halves(), depth < ROOM_HALVINGS) else { return false };
        open.extend(a.iter().flat_map(|a| b.iter().map(|b| (*a, *b, depth + 1))));
    }
    true
}

/// Whether a direction of a surface has both its ends, or closes on itself.
const fn closed_in(d: &ParamDomain) -> bool {
    matches!(d, ParamDomain::Bounded(_) | ParamDomain::Periodic { .. })
}

/// Whether an edge lies on a tool ([`ToolSide::holds_edge`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// All of it, proved.
    On,
    /// A point of it is proved off.
    Off,
    /// Neither: no proof that it parts the faces there, nor that it joins them.
    Unsure,
}

impl Held {
    /// What `gap`, the bracket of an edge's largest distance from the tool, says of `zone`.
    pub(crate) fn by(gap: scx_surface::Bracket, zone: f64) -> Held {
        match gap.exceeds(zone) {
            Some(false) => Held::On,
            Some(true) => Held::Off,
            None => Held::Unsure,
        }
    }
}

/// How far a piece goes out from a tool, against a zone ([`ToolSide::beyond`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Past the zone, on the tool's positive side.
    Ahead,
    /// Past the zone, on its negative side.
    Behind,
    /// All of it proved within the zone.
    Within,
    /// As far as the zone, to what can be proved; `lean`, the side its inner point is on (`true`
    /// the positive one), where that can be told.
    Unsure { lean: Option<bool> },
}

impl Reach {
    fn side(s: f64) -> Reach {
        if s > 0.0 { Reach::Ahead } else { Reach::Behind }
    }
}

/// The zone (mm) of edge `e`: the larger of scx's default zone and its own recorded accuracy
/// (`scx_num::units::coincident`), whatever the size of its body.
pub(crate) fn zone_of(e: scx_brep::Edge<'_>) -> f64 {
    coincident(Resolution::DEFAULT, e.accuracy().map_or(Accuracy::ZERO, |r| r.acc), Accuracy::ZERO).mm()
}

/// Whether a sketch curve's chain of segments closes on itself (its end on its start).
fn chain_closed(segs: &[Seg2]) -> bool {
    match (segs.first(), segs.last()) {
        (Some(first), Some(last)) => (first.start() - last.end()).len() <= 1e-9 * (1.0 + first.start().len()),
        _ => false,
    }
}

/// What one field of a split tool is, which says what its two sides are called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// A plane: the side its normal points to, or the other.
    Plane,
    /// Another body's face: outside that body (the face's outward side), or inside.
    Face,
    /// A sketch curve that closes on itself: inside it, or outside.
    Loop,
    /// An open sketch curve: on its left (looking down the sketch normal), or its right.
    Curve,
}

/// The pieces of a Split Face told apart by the tool: what each field of the tool is, and for
/// each face asked about, which side of each field it lies on.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceSides {
    pub fields: Vec<FieldKind>,
    /// By face asked about, then by field: `Some(true)` on the field's first side (a plane's
    /// normal side, outside a tool face, inside a closed curve, left of an open one), `Some(false)`
    /// on the other, `None` where it can't be told.
    pub sides: Vec<Vec<Option<bool>>>,
    /// The edges that lie along the tool between a face asked about and one that was not, in
    /// ascending order: there the tool ran along an edge the body already had (a cylinder's seam)
    /// and cut nothing.
    pub along: Vec<usize>,
}

/// The heights a closed 3D curve's sheet spans about it ([`SweptCurve::span`]).
struct Span {
    points: Vec<Vec3>,
    along: Vec3,
    heights: [f64; 2],
}

impl Span {
    fn of(w: &SweptCurve, size: f64) -> Option<Span> {
        let heights = w.span?;
        let points = chain_points(&path_segs(w).ok()?, (size * 1e-3).max(1e-6));
        Some(Span { points, along: w.along, heights })
    }

    /// Whether `p` is above or below the sheet: its height over the point of the curve nearest it
    /// as seen along the sweep.
    fn passed_by(&self, p: Vec3) -> bool {
        let [low, high] = self.heights;
        let seen = |q: &Vec3| {
            let d = p - *q;
            let h = d.dot(self.along);
            ((d - self.along * h).len(), h)
        };
        self.points.iter().map(seen).min_by(|a, b| a.0.total_cmp(&b.0)).is_some_and(|(_, h)| h < low || h > high)
    }
}

/// Which side of each field of `tool` each of the faces `faces` of `split` (a body `tool` split
/// with [`split_faces`](crate::split_faces)) lies on: the tool's field at a point inside the
/// face (`scx_brep::Face::inner_point`). Each piece of a split face lies wholly on one side of
/// every field, so one point says which; a face that lies on a field says nothing, and nor does
/// any piece about a closed 3D curve that turns no one way about its sweep.
///
/// With them the edges between those faces and the others that lie along the tool
/// ([`edges_along`]).
pub fn split_piece_sides(split: &Body, faces: &[usize], tool: &SplitTool) -> Result<PieceSides> {
    let fields: Vec<ToolSide> = cutters(tool, &reach_of(split)?, resolution_of(split)?)?.iter().map(|g| ToolSide::of_group(g)).collect();
    // Each patch's positive side is a sketch curve's left: inside a counter-clockwise loop,
    // outside a clockwise one. `None`: which side is which cannot be told for any piece.
    let kinds: Vec<(FieldKind, Option<bool>)> = match tool {
        SplitTool::Plane(_) => vec![(FieldKind::Plane, Some(true))],
        SplitTool::Face { .. } => vec![(FieldKind::Face, Some(true))],
        SplitTool::Curves { curves, .. } => curves
            .iter()
            .map(|c| {
                if chain_closed(c) {
                    (FieldKind::Loop, Some(solidcraft_values::Loop2 { segs: c.clone() }.is_ccw()))
                } else {
                    (FieldKind::Curve, Some(true))
                }
            })
            .collect(),
        // A closed 3D curve's left is inside where it turns counter-clockwise about its sweep;
        // where it turns no one way no piece is called inside. Sampled to a thousandth of its
        // length, whatever its size, so a small loop is still seen to turn.
        SplitTool::Curves3d { wires } => wires
            .iter()
            .map(|w| {
                let segs = path_segs(w).unwrap_or_default();
                let length: f64 = segs.iter().filter_map(PathSeg::length).sum();
                let tol = (length * 1e-3).max(1e-9);
                let pts: Vec<Point3> = chain_points(&segs, tol).into_iter().map(xp).collect();
                match (pts.first(), pts.last()) {
                    (Some(a), Some(b)) if cs::closes(*a, *b) => (FieldKind::Loop, cs::loop_turn(&pts, xv(w.along)).map(|s| s == Sense::Forward)),
                    _ => (FieldKind::Curve, Some(true)),
                }
            })
            .collect(),
    };
    if kinds.len() != fields.len() {
        return Err(invalid("a split tool's fields and curves differ"));
    }
    let spans: Vec<Option<Span>> = match tool {
        SplitTool::Curves3d { wires } => wires.iter().map(|w| Span::of(w, split.size())).collect(),
        _ => Vec::new(),
    };
    let points = inner_points(split)?;
    let tol = (split.size() * 1e-6).max(1e-9);
    let sides = faces
        .iter()
        .map(|f| {
            let p = points.get(*f).copied().flatten();
            fields
                .iter()
                .zip(&kinds)
                .enumerate()
                .map(|(k, (field, (_, ahead)))| {
                    let ahead = (*ahead)?;
                    // Past the end of a curve's sheet: outside its loop, whichever side the
                    // sheet's end gives.
                    if spans.get(k).is_some_and(|s| s.as_ref().zip(p).is_some_and(|(s, p)| s.passed_by(p))) {
                        return Some(false);
                    }
                    let side = field.at(p?);
                    (side.is_finite() && side.abs() > tol).then_some((side > 0.0) == ahead)
                })
                .collect()
        })
        .collect();
    let along = edges_along(split, faces, &fields, tol)?;
    Ok(PieceSides { fields: kinds.into_iter().map(|(k, _)| k).collect(), sides, along })
}

/// The edges of `split` between one of `faces` and a face that is none of them that lie along one
/// of the tool's `fields`, within `tol` at their ends and three points inside: a tool that runs
/// along an edge the body already had cuts nothing there, so no new edge says that it did.
fn edges_along(split: &Body, faces: &[usize], fields: &[ToolSide], tol: f64) -> Result<Vec<usize>> {
    let asked: std::collections::BTreeSet<usize> = faces.iter().copied().collect();
    let b = split.scx()?;
    let along = |e: scx_brep::Edge<'_>| {
        let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() else { return false };
        let (t0, t1) = (interval.min(), interval.max());
        let points: Vec<Vec3> = (0..=4).map(|k| v3(curve.point(t0 + (t1 - t0) * f64::from(k) / 4.0))).collect();
        fields.iter().any(|field| points.iter().all(|p| field.holds(*p, tol)))
    };
    Ok(crate::history::edge_faces(b)
        .into_iter()
        .zip(crate::scx::edges_of(b))
        .enumerate()
        .filter(|(_, (between, e))| matches!(between.as_slice(), [f, g] if asked.contains(f) != asked.contains(g)) && along(*e))
        .map(|(k, _)| k)
        .collect())
}

/// A point inside each face of `body` (in its face order), on its surface away from its
/// boundary (`scx_brep::Face::inner_point`); `None` where scx finds none.
pub(crate) fn inner_points(body: &Body) -> Result<Vec<Option<Vec3>>> {
    let b = body.scx()?;
    Ok(b.faces().map(|f| f.inner_point().map(v3)).collect())
}

/// How many fields a tool is (a sketch tool: one per curve).
pub(crate) fn field_count(tool: &SplitTool) -> Result<usize> {
    Ok(match tool {
        SplitTool::Curves { curves, .. } => curves.len(),
        SplitTool::Curves3d { wires } => wires.len(),
        _ => 1,
    })
}

/// The regions of a body cut by a tool: for each face (in face order), the region it lies in,
/// and how many there are. Faces are in one region when they meet at an edge the tool does not
/// run along; an edge along the tool (a split line) parts them. An edge the cut made is along the
/// tool when it lies within a five hundredth of the body's size of it. An edge the body had
/// before the cut parts its faces only where it lies on the tool ([`crate::surface_trim::touch_of`]):
/// a short join beside the cut, or ending on it, is near the tool on a large body without being cut
/// (main #37428).
pub(crate) fn regions(split: &Body, tool: &SplitTool) -> Result<(Vec<usize>, usize)> {
    let fields: Vec<ToolSide> = cutters(tool, &reach_of(split)?, resolution_of(split)?)?.iter().map(|g| ToolSide::of_group(g)).collect();
    let near = (split.size() * 2e-3).max(1e-4);
    let touch = crate::surface_trim::touch_of(split);
    // Without a history no edge can be told from the cut's.
    let had = |e: scx_brep::EdgeId| {
        let k = split.ids().and_then(|ids| ids.edge_index(e));
        k.and_then(|k| split.history()?.edges.get(k)).is_some_and(|p| p.origins.iter().any(|o| matches!(o, crate::history::EdgeOrigin::Edge { .. })))
    };
    regions_where(split, |e, _| {
        let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() else { return Ok(false) };
        let (t0, t1) = (interval.min(), interval.max());
        let at: Vec<Vec3> = [0.25, 0.5, 0.75].iter().map(|s| v3(curve.point(t0 + (t1 - t0) * s))).collect();
        let tol = if had(e.id()) { touch } else { near };
        Ok(fields.iter().any(|g| at.iter().all(|p| g.at(*p).abs() <= tol)))
    })
}

/// The pairs of different faces that meet at edge `e` (every pair, where more than two do), by
/// their index in `ids`.
pub(crate) fn face_pairs(ids: &crate::scx::Ids, e: scx_brep::Edge<'_>) -> Vec<[usize; 2]> {
    let mut faces: Vec<usize> = e.uses().filter_map(|u| ids.face_index(u.face().id())).collect();
    faces.sort_unstable();
    faces.dedup();
    faces.iter().enumerate().flat_map(|(i, a)| faces.iter().skip(i + 1).map(|b| [*a, *b])).collect()
}

/// The regions of a body: for each face (in face order), the region it lies in, and how many
/// there are. Two faces are in one region when they meet at an edge `parts` (given the edge and the
/// two faces) does not say parts them.
pub(crate) fn regions_where(split: &Body, mut parts: impl FnMut(scx_brep::Edge<'_>, [usize; 2]) -> Result<bool>) -> Result<(Vec<usize>, usize)> {
    let b = split.scx()?;
    let ids = split.ids().ok_or_else(|| KernelError::Failed("regions: the body has no scx ids".into()))?;
    let n = ids.faces.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&p) = parent.get(i).filter(|p| **p != i) {
            i = p;
        }
        i
    }
    for id in &ids.edges {
        let Some(e) = b.edge(*id) else { continue };
        for pair in face_pairs(ids, e) {
            if parts(e, pair)? {
                continue;
            }
            let (a, c) = (root(&mut parent, pair[0]), root(&mut parent, pair[1]));
            if let Some(slot) = parent.get_mut(a.max(c)) {
                *slot = a.min(c);
            }
        }
    }
    let mut seen = BTreeMap::new();
    let region: Vec<usize> = (0..n)
        .map(|i| {
            let r = root(&mut parent, i);
            let next = seen.len();
            *seen.entry(r).or_insert(next)
        })
        .collect();
    Ok((region, seen.len()))
}

/// Split the given faces (indices in `body`'s face order) where the tool meets them, with the
/// body face each face of the result came from (in face order). The solid is unchanged. A listed
/// face the tool misses is an error naming it; a tool that runs into the faces and ends inside
/// them, cutting none through, is an error saying so. The result's history is over `[body]`: each
/// piece of a split face is Split from it, every other face Kept.
pub fn split_faces_with_map(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>)> {
    let _span = solidcraft_profile::span("kernel", "split_faces_with_map");
    let (b, map, made) = split(body, faces, tool)?;
    if let Some((missed, _)) = faces.iter().zip(&made).find(|(_, m)| **m == 0) {
        return Err(invalid(format!("{NOT_CROSSED} face {missed}")));
    }
    Ok((b, map))
}

/// [`split_faces_with_map`], except that a listed face the tool misses is left whole rather than
/// refusing the split: the third value lists those faces (#15583). A tool that misses every
/// listed face is still refused.
pub fn split_faces_where_crossed(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    let _span = solidcraft_profile::span("kernel", "split_faces_where_crossed");
    let (b, map, made) = split(body, faces, tool)?;
    let missed: Vec<usize> = faces.iter().zip(&made).filter(|(_, m)| **m == 0).map(|(f, _)| *f).collect();
    if missed.len() == faces.len() {
        return Err(misses_the_faces());
    }
    Ok((b, map, missed))
}

/// Split where the tool meets the listed faces (missing some is fine), with the body face each
/// face of the result came from; `None` where the tool misses every listed face. A tool that
/// stops inside the faces, cutting none through, and every other failure, is an error, told
/// by kind ([`CutFailed`]).
pub(crate) fn split_if_crossed(body: &Body, faces: &[usize], tool: &SplitTool) -> std::result::Result<Option<(Body, Vec<usize>)>, CutFailed> {
    Ok(split_or_none(body, faces, tool)?.and_then(|(b, map, made)| made.iter().any(|m| *m > 0).then_some((b, map))))
}

/// Refuses `split`, a surface `tool` has cut, where the tool doesn't cut all of it that it meets:
/// a tool that ends inside a piece, a cut the split drops where another goes through, or one that
/// still cuts a piece. The failure names a point inside that piece.
///
/// # Errors
/// As above; the split's own failures.
pub(crate) fn cut_is_whole(split: &Body, tool: &SplitTool) -> Result<()> {
    let inner = inner_points(split)?;
    let piece = |f: Option<usize>| -> (String, Placed) {
        let site = Site { body: Some(split.clone()), face: f, ..Site::default() };
        match f.and_then(|f| inner.get(f).copied().flatten()) {
            Some(p) => place(format!("the part at {}", point_text(p)), Site { point: Some(p), ..site }),
            None => ("one part of it".to_string(), site.into()),
        }
    };
    let all: Vec<usize> = (0..split.face_count()).collect();
    let short = |f: Option<usize>| {
        let (part, site) = piece(f);
        invalid(format!("the tool face doesn't reach across the surface, even extended: it cuts it through in one place, but ends inside {part}"))
            .at(site)
    };
    match split_or(split, &all, tool, &short)? {
        Some((_, _, made)) if made.iter().any(|m| *m > 0) => {
            let (part, site) = piece(made.iter().position(|m| *m > 0));
            Err(KernelError::Failed(format!("trim: the cut is not complete: the other surface still crosses {part}")).at(site))
        }
        _ => Ok(()),
    }
}

/// A tool scx cuts faces with: a surface, or a sheet of one face that it owns.
enum Cutter {
    Surface(Surface),
    Sheet(scx_brep::Brep, FaceId),
}

/// `p` as scx cuts with it: its surface where it runs on without end both ways, else the sheet
/// of its face over its ranges, an unbounded range closed past `reach`.
fn cutter(p: &Patch, reach: &Extent3d) -> Result<Option<Cutter>> {
    let Swept { surface, u, v } = &p.swept;
    if u.is_none() && v.is_none() {
        return Ok(Some(Cutter::Surface(surface.clone())));
    }
    // The corners' parameters close an unbounded range: the surface runs straight that way.
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for c in reach.corners() {
        let at = surface.invert(c, None, None, &mut budget, &stop).map_err(|e| KernelError::Failed(format!("scx split tool: {e}")))?.into_foot().at;
        for (k, x) in [at.x, at.y].into_iter().enumerate() {
            lo[k] = lo[k].min(x);
            hi[k] = hi[k].max(x);
        }
    }
    let close = |k: usize, r: &Option<Extent1d>| -> Option<(f64, f64)> {
        match r {
            Some(r) => Some((r.min(), r.max())),
            None => {
                let pad = (hi[k] - lo[k]) * 0.05 + 1.0;
                Some((lo[k] - pad, hi[k] + pad))
            }
        }
    };
    let (Some((u0, u1)), Some((v0, v1))) = (close(0, u), close(1, v)) else { return Ok(None) };
    if !(u0 < u1 && v0 < v1) {
        // The tool ends before the body: it cuts nothing.
        return Ok(None);
    }
    let bound = Extent2d::from_bounds(u0, v0, u1, v1).ok_or_else(|| invalid("a split tool's strip"))?;
    let sheet = crate::scx::with_cx(|cx| scx_make::face(surface, &scx_make::Bound::Box(bound), cx))
        .map_err(|e| crate::scx::gaps::unported(crate::scx::gaps::Gap::CurveSheetTools, format!("a split tool's strip as a sheet: {e}")))?;
    Ok(Some(Cutter::Sheet(sheet.body, sheet.faces)))
}

/// The split, the body face each result face came from, and for each listed face how many faces
/// it became besides itself.
fn split(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    split_or_none(body, faces, tool)?.ok_or_else(misses_the_faces)
}

/// [`split`], `None` where the tool, bounded past the body, leaves nothing to cut with.
fn split_or_none(body: &Body, faces: &[usize], tool: &SplitTool) -> std::result::Result<Option<(Body, Vec<usize>, Vec<usize>)>, CutFailed> {
    split_or(body, faces, tool, &|_| stops_short(tool))
}

/// [`split_or_none`], where a tool that ends inside the faces, cutting none through, is the failure
/// `short` makes of the face it ends in.
///
/// Spans of one sketch curve are joined into one edge ([`curve_runs`]) only where every listed
/// face is flat; a curved face is cut span by span. Where the joined cut is refused, it is made
/// span by span instead, if that one builds.
fn split_or(
    body: &Body,
    faces: &[usize],
    tool: &SplitTool,
    short: &dyn Fn(Option<usize>) -> KernelError,
) -> std::result::Result<Option<(Body, Vec<usize>, Vec<usize>)>, CutFailed> {
    let SplitTool::Curves { plane, curves, along, one_curve } = tool else { return split_as_given(body, faces, tool, short) };
    if !one_curve.iter().flatten().any(|one| *one) {
        return split_as_given(body, faces, tool, short);
    }
    let spans = SplitTool::Curves { plane: *plane, curves: curves.clone(), along: *along, one_curve: Vec::new() };
    if !faces.iter().all(|f| body.planar_face(*f).is_some()) {
        return split_as_given(body, faces, &spans, short);
    }
    let joined = split_as_given(body, faces, tool, short);
    if matches!(joined, Ok(_) | Err(CutFailed::Where(KernelError::Stopped(_)) | CutFailed::Otherwise(KernelError::Stopped(_)))) {
        return joined;
    }
    match split_as_given(body, faces, &spans, short) {
        Ok(made) => Ok(made),
        Err(stopped @ (CutFailed::Where(KernelError::Stopped(_)) | CutFailed::Otherwise(KernelError::Stopped(_)))) => Err(stopped),
        Err(_) => joined,
    }
}

/// [`split_or`] with the tool as it is given.
fn split_as_given(
    body: &Body,
    faces: &[usize],
    tool: &SplitTool,
    short: &dyn Fn(Option<usize>) -> KernelError,
) -> std::result::Result<Option<(Body, Vec<usize>, Vec<usize>)>, CutFailed> {
    const NAME: &str = "split face";
    body.require_brep(NAME)?;
    let total = body.face_count();
    if faces.is_empty() || faces.iter().any(|f| *f >= total) {
        return Err(invalid("no such face").into());
    }
    if faces.iter().enumerate().any(|(i, f)| faces.get(..i).is_some_and(|before| before.contains(f))) {
        return Err(invalid("a face is listed twice").into());
    }
    let held = body.scx_held()?;
    let reach = reach_of(body)?;
    let cutters: Vec<Cutter> = cutters(tool, &reach, held.body.resolution())?
        .iter()
        .flatten()
        .map(|p| cutter(p, &reach))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    if cutters.is_empty() {
        return Ok(None);
    }
    let tools: Vec<Tool<'_>> = cutters
        .iter()
        .map(|c| match c {
            Cutter::Surface(s) => Tool::Surface(s),
            Cutter::Sheet(b, f) => Tool::Sheet { sheet: b, facing: *f },
        })
        .collect();
    let asked: Vec<FaceId> = faces.iter().map(|f| body.face_id(*f)).collect::<Result<_>>()?;
    let done = crate::scx::with_cx(|cx| scx_boolean::split_faces(held.brep(), &asked, &tools, cx))
        .map_err(|e| cut_failed(NAME, &e, &|face| short(held.ids().face_index(face))))?;
    crate::scx::warned::say_all("split", Some(body), &done.report.warnings);
    // The body face each face of the result is, or is a piece of.
    let c = &done.changes.faces;
    let ids = held.ids();
    let mut piece_of: BTreeMap<FaceId, FaceId> = BTreeMap::new();
    for s in &c.split {
        for p in &s.pieces {
            piece_of.insert(*p, s.from);
        }
    }
    let from = |f: FaceId| -> Option<usize> {
        if let Some(g) = piece_of.get(&f) {
            return ids.face_index(*g);
        }
        match c.origins(f) {
            None => ids.face_index(f),
            Some(o) => o.iter().find_map(|o| match *o {
                Origin::Face(g) | Origin::Operand(_, Entity::Face(g)) => ids.face_index(g),
                _ => None,
            }),
        }
    };
    let map = done
        .body
        .faces()
        .map(|f| from(f.id()))
        .collect::<Option<Vec<usize>>>()
        .ok_or_else(|| KernelError::Failed("scx split face: a face of the result comes from no face of the body".into()))?;
    let made = faces.iter().map(|f| map.iter().filter(|m| *m == f).count().saturating_sub(1)).collect();
    // The new edges, remembered so that export keeps the pieces apart.
    let mut lines: Vec<Vec<Vec3>> = body.split_lines().map(|l| l.to_vec()).unwrap_or_default();
    let old_edges: BTreeSet<_> = ids.edges.iter().copied().collect();
    for e in done.body.edges() {
        if old_edges.contains(&e.id()) {
            continue;
        }
        let Some(o) = done.changes.edges.origins(e.id()) else { continue };
        if o.iter().any(|o| matches!(o, Origin::Edge(_) | Origin::Operand(_, Entity::Edge(_)))) {
            continue;
        }
        if let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() {
            let n = if matches!(curve, Curve::Line(_)) { 1 } else { 64 };
            let (t0, t1) = (interval.min(), interval.max());
            let pts: Vec<Vec3> = (0..=n).map(|k| v3(curve.point(t0 + (t1 - t0) * k as f64 / n as f64))).collect();
            if pts.iter().all(|q| q.is_finite()) {
                lines.push(pts);
            }
        }
    }
    let out = Body::held(crate::scx::made(done.body, &done.changes, &[held]).map_err(KernelError::from)?)
        .with_color(body.color())
        .with_split_lines(Some(std::sync::Arc::new(lines)));
    Ok(Some((out, map, made)))
}

/// The refusal for a tool that runs into the faces and ends inside them, so it cuts nothing off.
/// A face tool is already taken over its surface's whole extent and an open sketch curve past
/// its ends, so extending them is no help.
fn stops_short(tool: &SplitTool) -> KernelError {
    invalid(match tool {
        SplitTool::Face { .. } => "the tool face doesn't reach across the surface, even extended",
        SplitTool::Curves { .. } => "the sketch curves don't reach across the surface, even extended",
        SplitTool::Curves3d { .. } => "the 3D curves don't reach across the surface, even extended",
        SplitTool::Plane(_) => "the plane doesn't reach across the surface",
    })
}

/// `tool`, a prism through the surface of `face` of `target` (run on past it), cut at that
/// surface (extended) where it crosses it the way it does at `near`, a point of the face
/// ([`split_at_facing_side`]: on a cylinder the half the face lies on, #20389), keeping the
/// pieces that start at `start`: the planar faces square to `plane`'s normal at that height
/// along it.
///
/// The decision is the exact on-face test, made on the split itself
/// (`scx_bodyq::cap::prism_part`): `Some(pieces)` when the profile's section lies wholly on the
/// face; those pieces are the result (empty: no piece starts at `start`). `None` when it does
/// not, and the caller builds the body trim instead.
///
/// The two heights are told apart by a tolerance of the body's own, never more than a quarter of
/// the distance between them.
pub fn face_split_if_on_face(tool: &Body, target: &Body, face: usize, near: Vec3, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    use scx_bodyq::{PlaneAt, PrismCut, PrismPart, prism_part};
    let target_brep = target.scx().map_err(|_| invalid("the To object is not a solid body"))?;
    let target_face = target.face_id(face)?;
    let n = plane.normal();
    let mut out = Vec::new();
    let travel = if far > start { n } else { n * -1.0 };
    let cut = PrismCut { origin: xp(plane.origin), axis: xv(n), start: Length::from_mm(start), far: Length::from_mm(far) };
    for part in split_at_facing_side(tool, target, face, near, travel)? {
        let own = part.tolerance();
        let coincidence = own.min(0.25 * (far - start).abs()).max(own.max(target.tolerance()).min(0.25 * (far - start).abs()));
        let reach = part.size().max(target.size()).max(1e-9);
        let near_tol = scx_bodyq::Near::new(Length::from_mm(coincidence), Length::from_mm(reach))
            .map_err(|e| KernelError::Failed(format!("split prism: {e}")))?;
        let planar: Vec<PlaneAt> =
            (0..part.face_count()).filter_map(|i| part.planar_face(i)).map(|p| PlaneAt { origin: xp(p.origin), normal: xv(p.normal()) }).collect();
        let part_brep = part.scx()?;
        let section = section_edges(&part)?;
        let mut budget = crate::scx::budget();
        let stop = crate::scx::call_stop();
        match prism_part(target_brep, target_face, part_brep, &planar, &section, &cut, &near_tol, &mut budget, &stop)
            .map_err(|e| KernelError::Failed(format!("split prism: {e}")))?
        {
            PrismPart::Dropped => {}
            PrismPart::Kept => out.push(part),
            _ => return Ok(None),
        }
    }
    Ok(Some(out))
}

/// `tool`, a prism run along `travel`, cut at the surface of face `face` of `sheet` where it
/// crosses that surface the way it does at `near` (a point of the face): the pieces, as
/// [`crate::split_body`] gives them. A cylinder, extended, meets a line along the travel twice,
/// once on each half of it either side of its axis, and only the half the face's pick lies on
/// ends the tool there (#20389): the tool is cut by that half's trough
/// (`scx_surface::facing_trough`), a smooth sheet a line along the travel crosses once at most.
/// Every other surface (and a travel along the axis, or a pick on the cylinder's edge as seen
/// along the travel) splits at the face's surface extended.
pub fn split_at_facing_side(tool: &Body, sheet: &Body, face: usize, near: Vec3, travel: Vec3) -> Result<Vec<Body>> {
    let whole = SplitTool::Face { body: sheet, face };
    let sb = sheet.scx()?;
    let Some(f) = sb.face(sheet.face_id(face)?) else { return crate::split_body(tool, &whole) };
    let Surface::Cylinder(cyl) = f.surface() else { return crate::split_body(tool, &whole) };
    let b = tool.exact_bounds()?;
    let Some(over) = Extent3d::from_corners(xp(b.min), xp(b.max)) else { return crate::split_body(tool, &whole) };
    let Ok(t) = scx_surface::facing_trough(cyl, xp(near), xv(travel), &over, sb.resolution()) else {
        return crate::split_body(tool, &whole);
    };
    // The frame across the axis: x along the travel, its normal along the axis.
    let fr = t.frame();
    let (o, x, y) = (fr.origin(), fr.x().as_vec(), fr.y().as_vec());
    let plane = Plane { origin: Vec3::new(o.x, o.y, o.z), x: Vec3::new(x.x, x.y, x.z), y: Vec3::new(y.x, y.y, y.z) };
    let v2 = |p: Point2| Vec2::new(p.x, p.y);
    let chain = vec![
        Seg2::Line { a: v2(t.wing_top()), b: v2(t.top()) },
        Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: t.radius().mm(), start: scx_surface::Trough::START, sweep: t.sweep() },
        Seg2::Line { a: v2(t.bottom()), b: v2(t.wing_bottom()) },
    ];
    let reach = t.reach().mm();
    let trough = crate::extrude_sheet(&plane, &[chain], -reach, reach)?;
    // Named by its round face: were the sheet not taken whole, that face's surface extended
    // is the whole cylinder again, never a plane of the sheet.
    let tb = trough.scx()?;
    let round = tb
        .faces()
        .position(|f| matches!(f.surface(), Surface::Cylinder(_)))
        .ok_or_else(|| invalid("the sheet across the round has no round face"))?;
    crate::split_body(tool, &SplitTool::Face { body: &trough, face: round })
}

/// `tool`, a prism run on past the surface of `face` of `target`, cut at that surface carried on
/// past the face's edges, keeping the pieces that start at `start`: no on-face test, as the
/// whole profile ends on the extended surface. `None` when a kept piece still has its end cap at
/// `far`: the surface does not cross the prism's path over some of the profile.
pub fn face_split_extended(tool: &Body, target: &Body, face: usize, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let mut out = Vec::new();
    for part in crate::split_body(tool, &SplitTool::Face { body: target, face })? {
        if !has_cap_at(&part, plane, start, far - start) {
            continue;
        }
        if has_cap_at(&part, plane, far, far - start) {
            return Ok(None);
        }
        out.push(part);
    }
    Ok(Some(out))
}

/// Whether `body` has a planar face square to `plane`'s normal at `height` along it (a prism's
/// cap there), by the body's own tolerance never over a quarter of `span`
/// (`scx_bodyq::cap::is_square_plane_at_height`).
pub fn has_cap_at(body: &Body, plane: &Plane, height: f64, span: f64) -> bool {
    use scx_bodyq::{PlaneAt, is_square_plane_at_height};
    let tol = body.tolerance().min(0.25 * span.abs());
    let Ok(near) = scx_bodyq::Near::new(Length::from_mm(tol.max(0.0)), Length::from_mm(body.size().max(1e-9))) else { return false };
    let n = xv(plane.normal());
    (0..body.face_count()).filter_map(|i| body.planar_face(i)).any(|p| {
        let at = PlaneAt { origin: xp(p.origin), normal: xv(p.normal()) };
        is_square_plane_at_height(&at, xp(plane.origin), n, Length::from_mm(height), &near).unwrap_or(false)
    })
}

/// Whether the swept body's end cap (the face its history names `Cap { end: true }`) lies on
/// `plane` and faces its positive side (`positive`) or its negative one: a plane face square to
/// the plane's normal within 1e-12, its outward normal along it or against it as asked, at the
/// plane's height within the body's tolerance, never over a quarter of its size (main's
/// `has_sweep_end_cap_at`, Revolve to a plane through the axis).
pub fn has_sweep_end_cap_at(body: &Body, plane: &Plane, positive: bool) -> bool {
    let Some(history) = body.history() else { return false };
    let tol = body.tolerance().min(0.25 * body.size());
    let normal = plane.normal();
    if !(tol.is_finite() && normal.is_finite() && plane.origin.is_finite()) {
        return false;
    }
    history
        .faces
        .iter()
        .enumerate()
        .filter(|(_, face)| face.origins.contains(&crate::history::FaceOrigin::Cap { end: true }))
        .filter_map(|(i, _)| body.planar_face(i))
        .any(|cap| {
            let n = cap.normal();
            let (along, across) = (n.dot(normal), n.cross(normal).length());
            let height = (cap.origin - plane.origin).dot(normal);
            along.is_finite() && across.is_finite() && height.is_finite() && (along > 0.0) == positive && across <= 1e-12 && height.abs() <= tol
        })
}

/// The edges of the section a split made: those of the faces with no origin in the body it
/// split.
fn section_edges(part: &Body) -> Result<Vec<scx_brep::EdgeId>> {
    let Some(history) = part.history() else { return Ok(Vec::new()) };
    let b = part.scx()?;
    let mut edges = BTreeSet::new();
    for (face, prov) in history.faces.iter().enumerate() {
        if !prov.origins.is_empty() {
            continue;
        }
        let Some(f) = part.face_id(face).ok().and_then(|id| b.face(id)) else { continue };
        // A collapsed edge (a sphere's or cone's pole) is a point, not a curve to prove on
        // the face; prism_part takes curves only.
        edges.extend(f.uses().map(|u| u.edge()).filter(|e| !matches!(e.shape(), scx_brep::EdgeShape::Collapsed)).map(|e| e.id()));
    }
    Ok(edges.into_iter().collect())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{box_solid, cylinder, measure, split_body, split_body_by_faces, split_body_by_sheet_where_it_cuts, split_faces};

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    fn top(b: &Body, z: f64) -> usize {
        b.faces(0.01).unwrap().iter().position(|f| (f.centroid.z - z).abs() < 1e-6 && f.plane_normal.is_some()).unwrap()
    }

    /// The halving towards an end of a stretch comes to an end also where no number lies between
    /// the two parameters, from either end and whichever of them the middle rounds to.
    #[test]
    fn an_end_of_a_stretch_is_found_between_neighbouring_parameters() {
        let along = |from: f64| Curve::Line(scx_curve::Line::new(Point3::new(-from, 0.0, 0.0), XVec3::new(1.0, 0.0, 0.0)).unwrap());
        let big = 4_503_599_627_370_496.0; // 2^52: whole numbers follow each other from here on
        for a in [big + 1.0, big + 2.0] {
            let curve = along(a);
            let stretch = Stretch { curve: &curve, over: [a, a + 1.0], ends: [None; 2] };
            for end in [0, 1] {
                assert_eq!(stretch.end_part(end, 0.001).map(|s| s.over), Some([a, a + 1.0]), "{a}, {end}");
            }
        }
        let curve = along(0.0);
        let stretch = Stretch { curve: &curve, over: [0.0, 1000.0], ends: [None; 2] };
        for end in [0, 1] {
            let [lo, hi] = stretch.end_part(end, 0.001).unwrap().over;
            assert!((0.002..=0.004).contains(&(hi - lo)) && [lo, 1000.0 - hi][end] == 0.0, "{lo} {hi}");
            assert!(Stretch { over: [0.0, 0.001], ..stretch }.end_part(end, 0.001).is_none());
        }
    }

    /// The strip between the curves `rows` (each its points, a quadratic spline's), as a tool.
    fn strip(rows: [Vec<Vec3>; 2]) -> ToolSide {
        let n = rows[0].len();
        let spans = n - 2;
        let mut u = vec![0.0; 3];
        u.extend((1..spans).map(|i| i as f64));
        u.extend([spans as f64; 3]);
        let points = rows.concat();
        let body = crate::nurbs_sheet(
            &solidcraft_geom::bspline::NurbsSurface::new([2, 1], [u, vec![0.0, 0.0, 1.0, 1.0]], &points, &vec![1.0; 2 * n]).unwrap(),
        )
        .unwrap();
        ToolSide::of(&SplitTool::Face { body: &body, face: 0 }, &body).unwrap()
    }

    /// Two feet on a tool are on one sheet of it only where it runs on from one to the other close by:
    /// not across the open gap of a strip bent almost shut, 2e-5 wide, whose lips face each other, but
    /// across the seam of a surface that really repeats, a cylinder's or either of a torus's.
    #[test]
    fn a_tool_runs_on_across_its_period_and_not_across_a_gap() {
        let gap = 1e-5;
        let turn = |k: usize| gap + (2.0 * std::f64::consts::PI - 2.0 * gap) * k as f64 / 64.0;
        let row = |z: f64| (0..=64).map(|k| Vec3::new(turn(k).det_cos(), turn(k).det_sin(), z)).collect::<Vec<_>>();
        let open = strip([row(0.0), row(1.0)]);
        let tool = open.whole_surface().unwrap();
        let over = tool.domain().working(Clamp::Sample, Clamp::Sample);
        let in_by = |u: f64| 1e-5 / tool.jet::<1>(Point2::new(u, 0.5), [Approach::Above; 2]).get(1, 0).unwrap().length();
        let (first, last) = (over.min().x, over.max().x);
        let feet = [Point2::new(first + in_by(first), 0.5), Point2::new(last - in_by(last), 0.5)];
        assert!(tool.point(feet[0]).closer_than(4.1e-5, tool.point(feet[1])));
        assert!(!open.one_sheet(feet[0], feet[1], 1e-4) && !open.one_sheet(feet[1], feet[0], 1e-4));
        assert!(open.one_sheet(Point2::new(20.3, 0.5), Point2::new(20.301, 0.5), 1e-4));

        let tube = cylinder(Vec3::ZERO, Vec3::Z, 1.0, 1.0).unwrap();
        let round = (0..3).find(|f| tube.faces(0.01).unwrap()[*f].plane_normal.is_none()).unwrap();
        let circle = Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 1.0, start: 0.0, sweep: 2.0 * std::f64::consts::PI };
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let ring = crate::revolve_sheet(&xz, &[vec![circle]], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, 2.0 * std::f64::consts::PI).unwrap();
        for (body, face, ways) in [(&tube, round, 1), (&ring, 0, 2)] {
            let side = ToolSide::of(&SplitTool::Face { body, face }, body).unwrap();
            let over = side.whole_surface().unwrap().domain().working(Clamp::Sample, Clamp::Sample);
            let (lo, hi, mid) = (over.min(), over.max(), over.min().midpoint(over.max()));
            let across = [
                [Point2::new(lo.x + 1e-5, mid.y), Point2::new(hi.x - 1e-5, mid.y + 1e-5)],
                [Point2::new(mid.x, lo.y + 1e-5), Point2::new(mid.x + 1e-6, hi.y - 1e-5)],
            ];
            for [a, b] in across.into_iter().take(ways) {
                assert!(side.one_sheet(a, b, 1e-4) && side.one_sheet(b, a, 1e-4), "{a:?} {b:?}");
                assert!(!side.one_sheet(a, mid, 1e-4));
            }
        }
    }

    /// The coils of a tiny helicoid lie over each other, a pitch of 3e-5 apart, all facing nearly one
    /// way and all of it in a small box: two feet a turn apart are not on one sheet, two on one coil are.
    #[test]
    fn two_coils_of_a_helicoid_are_not_one_sheet() {
        let turn = |k: usize| std::f64::consts::TAU * (k as f64 - 0.5) / 16.0;
        let row = |r: f64| {
            (0..=32).map(|k| Vec3::new(r * turn(k).det_cos(), r * turn(k).det_sin(), 3e-5 * turn(k) / std::f64::consts::TAU)).collect::<Vec<_>>()
        };
        let coils = strip([row(2e-5), row(1e-3)]);
        let tool = coils.whole_surface().unwrap();
        // Inwards enough that the way round is as small as the steps allow, outwards off the inner edge.
        let at = |u: f64, r: f64| Point2::new(u, (r - 2e-5) / (1e-3 - 2e-5));
        let (a, b) = (at(4.0, 6e-5), at(20.0, 6e-5));
        assert!(tool.point(a).closer_than(3.1e-5, tool.point(b)));
        assert!(!coils.one_sheet(a, b, 3e-5) && !coils.one_sheet(b, a, 3e-5));
        assert!(coils.one_sheet(at(4.0, 5e-4), at(4.1, 5e-4), 3e-5));
    }

    #[test]
    fn plane_splits_a_box_top() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let m0 = measure(&b).unwrap();
        let pl = Plane::new(Vec3::new(4.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let s = split_faces(&b, &[top(&b, 30.0)], &SplitTool::Plane(pl)).unwrap();
        assert_eq!(s.face_count(), 7);
        let m = measure(&s).unwrap();
        assert!(rel(m.volume, m0.volume) < 1e-9 && rel(m.area, m0.area) < 1e-9);
        let mut tops: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 30.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        assert!((tops[0] - 80.0).abs() < 1e-6 && (tops[1] - 120.0).abs() < 1e-6, "{tops:?}");
        // The side faces the line ends on gained a vertex but kept their area.
        assert!(s.faces(0.01).unwrap().iter().all(|f| f.area > 0.0));
        // Later features work on the split body: a hole through the split top.
        let pin = cylinder(Vec3::new(5.0, 10.0, -1.0), Vec3::Z, 2.0, 40.0).unwrap();
        let holed = crate::boolean(&s, &pin, crate::BoolOp::Cut).unwrap().unwrap();
        let v = measure(&holed).unwrap().volume;
        assert!(rel(v, 6000.0 - std::f64::consts::PI * 4.0 * 30.0) < 1e-3, "{v}");
    }

    /// Faces after a STEP round trip.
    fn round_trip_faces(b: &Body) -> usize {
        let ex = crate::ExportBody { name: "B".into(), body: b, color: None };
        let text = crate::step_export_bodies(&[ex], &crate::StepHeader::default()).unwrap();
        let imp = crate::step_import(&text).unwrap();
        imp.bodies.iter().map(|x| x.body.face_count()).sum()
    }

    #[test]
    fn export_keeps_faces_split_on_purpose() {
        // A box top split by a plane, and a cylinder's side split by a plane across its axis.
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pl = Plane::new(Vec3::new(4.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let s = split_faces(&b, &[top(&b, 30.0)], &SplitTool::Plane(pl)).unwrap();
        assert_eq!(s.face_count(), 7);
        assert_eq!(round_trip_faces(&s), 7);
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let side = c.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let mid = Plane::new(Vec3::new(0.0, 0.0, 5.0), Vec3::X, Vec3::Y).unwrap();
        let cs = split_faces(&c, &[side], &SplitTool::Plane(mid)).unwrap();
        let n = cs.face_count();
        assert!(n > c.face_count());
        // The pieces stay apart; the cylinder's incidental seam pieces still join as before.
        assert_eq!(round_trip_faces(&cs), round_trip_faces(&c) + 1);
        // Without the record (no operation drops it: only Split Face's own removal, which
        // rebuilds without the split) the pieces are incidental: the file has what the body
        // has, and the next operation joins them as it joins any pieces on one surface (the
        // local modifiers through the heal).
        let unrecorded = s.clone().with_split_lines(None);
        assert_eq!(round_trip_faces(&unrecorded), unrecorded.face_count());
        let joined = crate::boolean_record::healed(&unrecorded).unwrap();
        assert_eq!((joined.face_count(), round_trip_faces(&joined)), (6, 6));
        // A split after a split keeps both lines.
        let pl2 = Plane::new(Vec3::new(0.0, 12.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let tops: Vec<usize> =
            s.faces(0.01).unwrap().iter().enumerate().filter(|(_, f)| (f.centroid.z - 30.0).abs() < 1e-6).map(|(i, _)| i).collect();
        let s2 = split_faces(&s, &tops, &SplitTool::Plane(pl2)).unwrap();
        assert_eq!(s2.face_count(), 9);
        assert_eq!(round_trip_faces(&s2), 9);
    }

    #[test]
    fn sketch_curve_splits_a_cylinder_side_and_a_circle_splits_a_top() {
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let m0 = measure(&c).unwrap();
        let side = c.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        // A horizontal line seen from the front (XZ sketch) at z = 5, swept along y.
        let xz = Plane { y: Vec3::Z, ..Plane::XZ };
        let tool = SplitTool::Curves {
            plane: xz,
            curves: vec![vec![Seg2::Line { a: Vec2::new(-20.0, 5.0), b: Vec2::new(20.0, 5.0) }]],
            along: None,
            one_curve: Vec::new(),
        };
        let s = split_faces(&c, &[side], &tool).unwrap();
        let m = measure(&s).unwrap();
        // (Measured on meshes: curved faces agree to about 1e-4.)
        assert!(rel(m.volume, m0.volume) < 2e-4 && rel(m.area, m0.area) < 2e-4, "{} {} {} {}", m.volume, m0.volume, m.area, m0.area);
        // The side (one face round the whole turn) splits at z = 5: a quarter and three quarters
        // of its area.
        let mut sides: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| f.plane_normal.is_none()).map(|f| f.area).collect();
        sides.sort_by(f64::total_cmp);
        let whole = std::f64::consts::TAU * 10.0 * 20.0;
        assert_eq!(sides.len(), 2);
        assert!(rel(sides[0], whole / 4.0) < 1e-3 && rel(sides[1], whole * 0.75) < 1e-3, "{sides:?}");
        assert!(s.face_count() > c.face_count());
        // A smaller cylinder's side splits the top in a ring and a disc.
        let pin = cylinder(Vec3::ZERO, Vec3::Z, 4.0, 40.0).unwrap();
        let pin_side = pin.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let s = split_faces(&c, &[top(&c, 20.0)], &SplitTool::Face { body: &pin, face: pin_side }).unwrap();
        let m = measure(&s).unwrap();
        assert!(rel(m.volume, m0.volume) < 2e-4 && rel(m.area, m0.area) < 2e-4, "{} {}", m.area, m0.area);
        // (Face areas come from meshes: within their sag, which depends on where seams lie. At
        // a 0.01 chord an r 4 disc's polygon falls short by about 4/3 of 0.01/4, past the 2e-3
        // asked, so the tops are meshed at 0.001.)
        let mut tops: Vec<f64> = s.faces(0.001).unwrap().iter().filter(|f| (f.centroid.z - 20.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        let pi = std::f64::consts::PI;
        assert!(rel(tops[0], pi * 16.0) < 2e-3 && rel(tops[1], pi * 84.0) < 2e-3, "{tops:?}");
    }

    /// A plane through a hole in a plate's top: the top splits in two, each piece holding
    /// half of the hole's rim.
    #[test]
    fn plane_through_a_hole_splits_the_face() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
        let b = crate::boolean(&plate, &pin, crate::BoolOp::Cut).unwrap().unwrap();
        let m0 = measure(&b).unwrap();
        let pl = Plane::new(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let s = split_faces(&b, &[top(&b, 10.0)], &SplitTool::Plane(pl)).unwrap();
        let m = measure(&s).unwrap();
        assert!(rel(m.volume, m0.volume) < 1e-4 && rel(m.area, m0.area) < 1e-4);
        let tops: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 10.0).abs() < 1e-6).map(|f| f.area).collect();
        let half = (1200.0 - std::f64::consts::PI * 25.0) / 2.0;
        assert_eq!(tops.len(), 2, "{tops:?}");
        assert!(tops.iter().all(|a| rel(*a, half) < 1e-3), "{tops:?}");
    }

    /// Cubic spans of a spline, each with its x control points evenly spaced (so x runs linearly
    /// along it and y is a cubic in x), meeting tangent, extruded from z = -5 to 15.
    fn spans(ys: &[[f64; 4]]) -> Body {
        let chain = ys
            .iter()
            .enumerate()
            .map(|(i, y)| {
                let x0 = -3.0 + 6.0 * i as f64;
                let p = |k: usize| Vec2::new(x0 + 2.0 * k as f64, y[k]);
                Seg2::Cubic { p0: p(0), p1: p(1), p2: p(2), p3: p(3) }
            })
            .collect();
        crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 15.0).unwrap()
    }

    /// The face of `b` farthest to -x (by its centroid).
    fn leftmost(b: &Body) -> usize {
        let faces = b.faces(0.01).unwrap();
        (0..faces.len()).min_by(|i, j| faces[*i].centroid.x.total_cmp(&faces[*j].centroid.x)).unwrap()
    }

    /// Split Body by a face of a smooth sheet cuts with the whole sheet (#3830): three spans
    /// meeting tangent cross the cube 0…10, the face of the first alone does not. The part
    /// under the spline is 10 ∫ y dx over x 0…10 (y a cubic in x on each span: Gauss–Legendre at
    /// three points is exact). Two spans that end inside the cube cut nothing.
    #[test]
    fn a_face_of_a_smooth_sheet_splits_with_the_whole_sheet() {
        let ys = [[5.0, 5.0, 4.0, 4.0], [4.0, 4.0, 6.0, 6.0], [6.0, 6.0, 5.0, 5.0]];
        let bern = |y: &[f64; 4], t: f64| {
            let s = 1.0 - t;
            y[0] * s * s * s + 3.0 * y[1] * s * s * t + 3.0 * y[2] * s * t * t + y[3] * t * t * t
        };
        // ∫ y dx over the span's t0…t1 (dx = 6 dt).
        let integral = |y: &[f64; 4], t0: f64, t1: f64| {
            let (m, h) = (0.5 * (t0 + t1), 0.5 * (t1 - t0));
            let g = (0.6f64).sqrt();
            6.0 * h * (5.0 * bern(y, m - h * g) + 8.0 * bern(y, m) + 5.0 * bern(y, m + h * g)) / 9.0
        };
        let under = 10.0 * (integral(&ys[0], 0.5, 1.0) + integral(&ys[1], 0.0, 1.0) + integral(&ys[2], 0.0, 1.0 / 6.0));
        let sheet = spans(&ys);
        assert_eq!(sheet.face_count(), 3);
        let first = leftmost(&sheet);
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let parts = split_body(&cube, &SplitTool::Face { body: &sheet, face: first }).unwrap();
        let v = volumes(&parts);
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(rel(v[0], under) < 1e-6 && rel(v[1], 1000.0 - under) < 1e-6, "{v:?} vs {under}");

        let short = spans(&ys[..2]);
        let first = leftmost(&short);
        let nicked = split_body(&cube, &SplitTool::Face { body: &short, face: first }).unwrap();
        let info: Vec<_> = nicked.iter().map(|b| (measure(b).unwrap().volume, b.face_count(), b.lumps().unwrap().len())).collect();
        assert_eq!(nicked.len(), 1, "{info:?}");
    }

    /// A face that ends inside the body never leaves a lamina and a body with a slit (#17192):
    /// one span alone runs over x -3…3 and ends inside the cube 0…10, and Split Body's last stage
    /// continues it straight past its edge (#15508, #32917). Test change: it split nothing
    /// before. The span is y = 5 − 3t² + 2t³ at x = −3 + 6t; its end tangent at t = 1 is level,
    /// so its continuation is y = 4 past x = 3. The part under it is
    /// 10 (∫ y dx over x 0…3 + 7 · 4) = 10 (12.5625 + 28) = 3245/8 = 405.625, and 594.375 above.
    /// (Credit: the rename and the closed form follow Werner1303's #28034.)
    #[test]
    fn a_face_that_ends_inside_the_body_splits_with_its_surface_continued() {
        let sheet = spans(&[[5.0, 5.0, 4.0, 4.0]]);
        assert_eq!(sheet.face_count(), 1);
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let parts = split_body(&cube, &SplitTool::Face { body: &sheet, face: 0 }).unwrap();
        let v = volumes(&parts);
        assert!(closed_solids(&parts).unwrap() && v.len() == 2, "{v:?}");
        assert!(rel(v[0], 405.625) < 1e-9 && rel(v[1], 594.375) < 1e-9, "{v:?}");
    }

    /// The span of [`a_face_that_ends_inside_the_body_splits_with_its_surface_continued`] as a
    /// face of a solid (closed by lines down to y = −20, extruded over z −5…15) splits the cube
    /// the same, 405.625 and 594.375: a solid's face is a tool on its own surface, extended
    /// (`SplitTool::Face`), alone as a one-face sheet's is, and the last stage continues it so.
    #[test]
    fn a_solids_face_that_ends_inside_the_body_splits_with_its_surface_continued() {
        use solidcraft_values::{Loop2, Region2};
        let p = Vec2::new;
        let segs = vec![
            Seg2::Cubic { p0: p(-3.0, 5.0), p1: p(-1.0, 5.0), p2: p(1.0, 4.0), p3: p(3.0, 4.0) },
            Seg2::Line { a: p(3.0, 4.0), b: p(3.0, -20.0) },
            Seg2::Line { a: p(3.0, -20.0), b: p(-3.0, -20.0) },
            Seg2::Line { a: p(-3.0, -20.0), b: p(-3.0, 5.0) },
        ];
        let solid = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], -5.0, 15.0).unwrap().remove(0);
        assert!(!solid.is_surface());
        let face = solid.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let parts = split_body(&cube, &SplitTool::Face { body: &solid, face }).unwrap();
        let v = volumes(&parts);
        assert!(closed_solids(&parts).unwrap() && v.len() == 2, "{v:?}");
        assert!(rel(v[0], 405.625) < 1e-9 && rel(v[1], 594.375) < 1e-9, "{v:?}");
    }

    /// Split Body by one cubic Bézier face that ends inside the box (#15508, the cases of
    /// Werner1303's #28034, credited): poles (−10, 10) (10, 25) (30, 0) (50, 20), so x = −10 + 60t
    /// is linear in t and the areas under it are exact.
    /// - Extruded over z 5…15 in a box z 0…20 (x 0…40, y 0…30): continued up and down, its rows
    ///   along z straight, so the part under it is 4825/9 × 20.
    /// - Drawn over z −5…25 in a box x −20…58: continued past both ends along its end tangents
    ///   (Ruled), y = 10 + 0.75(x + 10) before x = −10 and y = 20 + (x − 50) past x = 50, both
    ///   inside y 0…30 there (the box stops short of x = 60, where the line would meet its
    ///   corner edge). The section under it is 62.5 + 825 + 192 = 1079.5 (∫ y dx over the cubic
    ///   is 60 × the poles' mean, 13.75), so 21590 and 46800 − 21590 = 25210. Against #28034's
    ///   test: there the cubic itself ran on (Natural) in a box to x = 60; here its tangent
    ///   lines do.
    /// - A loft of that cubic at z = 5 and one with poles (−10, 15) (10, 5) (30, 20) (50, 10) at
    ///   z = 15: ruled, so continued in z it stays straight, and the part under it is the middle
    ///   section's area (the poles' mean y, 12.5, 15, 10, 15) times the height, 93250/9.
    /// - A box the face's surface never reaches stays whole.
    #[test]
    fn a_spline_face_ending_inside_the_body_splits_with_its_surface_continued() {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let curve = vec![Seg2::Cubic { p0: p(-10.0, 10.0), p1: p(10.0, 25.0), p2: p(30.0, 0.0), p3: p(50.0, 20.0) }];
        let split = |lo: Vec3, hi: Vec3, start: f64, end: f64| {
            let block = box_solid(lo, hi).unwrap();
            let sheet = crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&curve), start, end).unwrap();
            assert_eq!(sheet.face_count(), 1);
            let parts = split_body(&block, &SplitTool::Face { body: &sheet, face: 0 }).unwrap();
            (volumes(&parts), closed_solids(&parts).unwrap())
        };
        let (v, closed) = split(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0), 5.0, 15.0);
        let under = 4825.0 / 9.0 * 20.0;
        assert!(closed && v.len() == 2, "{v:?}");
        assert!(rel(v[0], under) < 1e-9 && rel(v[1], 24000.0 - under) < 1e-9, "{v:?} vs {under}");
        let (v, closed) = split(Vec3::new(-20.0, 0.0, 0.0), Vec3::new(58.0, 30.0, 20.0), -5.0, 25.0);
        assert!(closed && v.len() == 2, "{v:?}");
        assert!(rel(v[0], 21590.0) < 1e-9 && rel(v[1], 25210.0) < 1e-9, "{v:?}");
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let second = vec![Seg2::Cubic { p0: p(-10.0, 15.0), p1: p(10.0, 5.0), p2: p(30.0, 20.0), p3: p(50.0, 10.0) }];
        let loft = crate::loft_sheet(&[(Plane::XY.offset(5.0), curve.clone()), (Plane::XY.offset(15.0), second)]).unwrap();
        assert_eq!(loft.face_count(), 1);
        let parts = split_body(&block, &SplitTool::Face { body: &loft, face: 0 }).unwrap();
        let v = volumes(&parts);
        assert!(closed_solids(&parts).unwrap() && v.len() == 2, "{v:?}");
        assert!(rel(v[0], 93250.0 / 9.0) < 1e-9 && rel(v[1], 24000.0 - 93250.0 / 9.0) < 1e-9, "{v:?}");
        let (v, closed) = split(Vec3::new(0.0, 100.0, 0.0), Vec3::new(40.0, 130.0, 20.0), 5.0, 15.0);
        assert!(!closed && v.len() == 1 && rel(v[0], 24000.0) < 1e-9, "{v:?}");
    }

    /// Matrix 9a: a curved sheet runs on along its tangents, not round its curve, and the sides
    /// beside a continued one run on along it. F2, z = f(x) + g(y) over x 0…100, y 0…120 (f the
    /// cubic 30t(1 − t)(1 − 2t) at x = 100t, leaving at slope 0.3 both ends; g(y) = 60v(1 − v)
    /// at y = 120v, leaving y = 0 at slope 0.5), splits a block x −10…110, y −60…10, z ±300
    /// that its sides y = 0, x = 0 and x = 100 run into. Continued Ruled it is F(x) + G(y), F
    /// running on as 0.3x and 0.3(x − 100), G as 0.5y (Natural would swing round both curves).
    /// The part under it is 120 · 70 · 300 + 70 ∫F + 120 ∫G = 2520000 + 0 + 120 (−900 + 425/18)
    /// = 7244500/3 (∫F over −10…110 is −15 + 0 + 15: f's Bézier coefficients sum to 0; ∫g over
    /// 0…10 = 25 − 1000/720 = 425/18), and 7875500/3 over it.
    #[test]
    fn a_curved_spline_face_runs_on_along_its_tangents_and_its_sides_along_that() {
        let fx = [0.0, 10.0, -10.0, 0.0];
        let gy = [0.0, 30.0, 0.0];
        let mut points = Vec::new();
        for (j, g) in gy.iter().enumerate() {
            for (i, f) in fx.iter().enumerate() {
                points.push(Vec3::new(100.0 * i as f64 / 3.0, 60.0 * j as f64, f + g));
            }
        }
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        let sheet = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([3, 2], knots, &points, &[1.0; 12]).unwrap()).unwrap();
        let block = box_solid(Vec3::new(-10.0, -60.0, -300.0), Vec3::new(110.0, 10.0, 300.0)).unwrap();
        let parts = split_body(&block, &SplitTool::Face { body: &sheet, face: 0 }).unwrap();
        let v = volumes(&parts);
        assert!(closed_solids(&parts).unwrap() && v.len() == 2, "{v:?}");
        assert!(rel(v[0], 7244500.0 / 3.0) < 1e-9 && rel(v[1], 7875500.0 / 3.0) < 1e-9, "{v:?}");
    }

    /// Split Body by a face whose surface ends inside and folds when continued leaves the body
    /// whole, so callers that go on from a whole body still do, and says why apart: a cone over
    /// a curve (the bottom row (−10, 0, 0), (−10/3, 2, 0), (10/3, 2, 0), (10, 0, 0), the top half
    /// of it at z = 10, every ruling running to (0, 0, 20)) wholly inside a box up to z = 40
    /// can't be continued past all four sides (its strips run into the apex; which reason comes
    /// first is the kernel's order, and the fold alone is checked in the Trim test of 9b).
    #[test]
    fn a_face_that_folds_when_continued_leaves_the_body_whole_and_says_why() {
        let bottom = [(-10.0, 0.0), (-10.0 / 3.0, 2.0), (10.0 / 3.0, 2.0), (10.0, 0.0)];
        let points: Vec<Vec3> =
            bottom.iter().map(|(x, y)| Vec3::new(*x, *y, 0.0)).chain(bottom.iter().map(|(x, y)| Vec3::new(0.5 * x, 0.5 * y, 10.0))).collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let cone = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([3, 1], knots, &points, &[1.0; 8]).unwrap()).unwrap();
        let block = box_solid(Vec3::new(-20.0, -5.0, -5.0), Vec3::new(20.0, 5.0, 40.0)).unwrap();
        let parts = split_body(&block, &SplitTool::Face { body: &cone, face: 0 }).unwrap();
        assert_eq!(parts.len(), 1);
        let why = split_body_not_continued(&block, &cone, 0).unwrap().unwrap_or_default();
        assert!(!why.is_empty(), "the reason it wasn't continued");
    }

    /// Matrix 16: a closed B-spline tool, a whole rational circle of radius 5 about the z axis
    /// (nine points, weights 1 and √½) drawn over z 2…8 inside a box 20 × 20 × 10 (z 0…10):
    /// its round direction closes, so only its ends are continued, straight up and down, and
    /// it cuts the core out, 250π, from the rest, 4000 − 250π.
    #[test]
    fn a_closed_spline_tube_inside_the_body_cuts_its_core_out() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [
            (5.0, 0.0, 1.0),
            (5.0, 5.0, h),
            (0.0, 5.0, 1.0),
            (-5.0, 5.0, h),
            (-5.0, 0.0, 1.0),
            (-5.0, -5.0, h),
            (0.0, -5.0, 1.0),
            (5.0, -5.0, h),
            (5.0, 0.0, 1.0),
        ];
        let points: Vec<Vec3> = [2.0, 8.0].iter().flat_map(|z| ring.map(|(x, y, _)| Vec3::new(x, y, *z))).collect();
        let weights: Vec<f64> = [0, 1].iter().flat_map(|_| ring.map(|(_, _, w)| w)).collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let tube = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([2, 1], knots, &points, &weights).unwrap()).unwrap();
        let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let parts = split_body(&block, &SplitTool::Face { body: &tube, face: 0 }).unwrap();
        let v = volumes(&parts);
        let core = 250.0 * std::f64::consts::PI;
        assert!(closed_solids(&parts).unwrap() && v.len() == 2, "{v:?}");
        assert!(rel(v[0], core) < 1e-6 && rel(v[1], 4000.0 - core) < 1e-6, "{v:?}");
    }

    /// Split Face by a spline face short of the faces it cuts: the box top (z = 10, x 0…10) cut by
    /// the single span of [`a_face_that_ends_inside_the_body_splits_with_its_surface_continued`]
    /// continued past x = 3 along y = 4: two pieces, 10 · (∫ y dx over x 0…3 + 28) = 405.625 /
    /// 10 = 40.5625 and 59.4375 of the top's 100.
    #[test]
    fn split_face_by_a_short_spline_face_cuts_it_through() {
        let sheet = spans(&[[5.0, 5.0, 4.0, 4.0]]);
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let s = split_faces(&cube, &[top(&cube, 10.0)], &SplitTool::Face { body: &sheet, face: 0 }).unwrap();
        let mut tops: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 10.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        // `faces` measures each face's area on its mesh, so to its chord
        assert!(tops.len() == 2 && rel(tops[0], 40.5625) < 1e-3 && rel(tops[1], 59.4375) < 1e-3, "{tops:?}");
    }

    /// A single-face open sheet that crosses the body cuts it through into closed solids (#18891).
    #[test]
    fn a_single_face_sheet_that_crosses_the_body_splits_it() {
        use crate::{PathPiece, PointPath, SweepControl};
        let d = 20.0 / std::f64::consts::SQRT_2;
        let wavy = vec![
            Vec3::new(20.0, 0.0, 9.0),
            Vec3::new(d, d, 4.0),
            Vec3::new(0.0, 20.0, 9.0),
            Vec3::new(-d, d, 4.0),
            Vec3::new(-20.0, 0.0, 9.0),
            Vec3::new(-d, -d, 4.0),
            Vec3::new(0.0, -20.0, 9.0),
            Vec3::new(d, -d, 4.0),
            Vec3::new(20.0, 0.0, 9.0),
        ];
        let path = PointPath { pieces: vec![PathPiece::Spline { fit: wavy, reversed: false }] };
        let flat_at = Plane { origin: Vec3::new(0.0, 0.0, 9.0), x: Vec3::X, y: Vec3::Y };
        let radial = vec![Seg2::Line { a: Vec2::new(15.0, 0.0), b: Vec2::new(25.0, 0.0) }];
        let wall = crate::sweep_sheet_point_path_with(&flat_at, &[radial], &path, &SweepControl::default()).unwrap();
        assert_eq!(wall.face_count(), 1);
        let cube = crate::box_solid(Vec3::new(18.0, -2.0, 7.0), Vec3::new(22.0, 2.0, 11.0)).unwrap();
        let parts = split_body(&cube, &SplitTool::Face { body: &wall, face: 0 }).unwrap();
        assert_eq!(parts.len(), 2, "parts: {:?}", parts.len());
        assert!(parts.iter().all(|b| b.validity().is_empty()));
    }

    /// A face of a creased sheet that cuts the body through on its own keeps cutting alone: a flat
    /// face along y = 5 from x = -3 to 5, then one rising 1 in 50 (a crease of about 1.15°) to
    /// x = 13, extruded from z = -5 to 15. The first face's plane, extended, cuts the cube 0…10
    /// into two closed halves of 500, as before #17250, not by the whole sheet (502.5 under it).
    #[test]
    fn a_face_of_a_creased_sheet_that_cuts_through_alone_keeps_its_cut() {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let chain = vec![Seg2::Line { a: p(-3.0, 5.0), b: p(5.0, 5.0) }, Seg2::Line { a: p(5.0, 5.0), b: p(13.0, 5.16) }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 15.0).unwrap();
        assert_eq!(sheet.face_count(), 2);
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let v = volumes(&split_body(&cube, &SplitTool::Face { body: &sheet, face: leftmost(&sheet) }).unwrap());
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|v| rel(*v, 500.0) < 1e-9), "{v:?}");
    }

    /// Split Body by picked faces as they are (#9305), against the picked face extended. The sheet
    /// is a line at y = 5 from x = -3 to 5, then a line rising 1 in 2 to (13, 9), extruded from
    /// z = -5 to 15; it crosses the cube 0…10 with a crease of about 26.6° at x = 5. The first
    /// face extended is the plane y = 5: halves of 500. Both faces as they are leave under them
    /// 10 · (5 · 5 + ∫ (5 + (x - 5) / 2) dx over x 5…10) = 10 · (25 + 25 + 6.25) = 562.5, and
    /// 437.5 above. The first face alone ends inside the cube at x = 5, so it is refused, and a
    /// face number the sheet does not have is refused.
    #[test]
    fn picked_faces_of_a_bent_sheet_split_as_they_are_not_extended() {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let chain = vec![Seg2::Line { a: p(-3.0, 5.0), b: p(5.0, 5.0) }, Seg2::Line { a: p(5.0, 5.0), b: p(13.0, 9.0) }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 15.0).unwrap();
        assert_eq!(sheet.face_count(), 2);
        let first = leftmost(&sheet);
        let second = 1 - first;
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let extended = volumes(&split_body(&cube, &SplitTool::Face { body: &sheet, face: first }).unwrap());
        assert!(extended.len() == 2 && extended.iter().all(|v| rel(*v, 500.0) < 1e-9), "{extended:?}");
        for (face, faces) in [(first, vec![second]), (second, vec![first]), (first, vec![0, 1])] {
            let parts = split_body_by_faces(&cube, &sheet, face, &faces).unwrap();
            let v = volumes(&parts);
            assert!(v.len() == 2 && rel(v[0], 437.5) < 1e-9 && rel(v[1], 562.5) < 1e-9, "{face} {faces:?}: {v:?}");
            assert!(parts.iter().all(|b| b.validity().is_empty()));
        }
        let e = split_body_by_faces(&cube, &sheet, first, &[]).unwrap_err().to_string();
        assert!(e.contains("do not cut the body through"), "{e}");
        assert!(split_body_by_faces(&cube, &sheet, first, &[7]).is_err());
    }

    /// One of several surface bodies splitting a body cuts the pieces it crosses and leaves the
    /// others (#13303). The bent sheet of the test above cuts the cube 0…10 into 437.5 and 562.5.
    /// A flat sheet at y = 5 that ends at x = 5, inside the cube, only nicks it, and a flat sheet
    /// at y = 20 misses it: both leave it alone (`None`), never with a slit. A solid is refused.
    #[test]
    fn a_whole_surface_body_splits_where_it_cuts_and_leaves_what_it_misses() {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let bent = vec![Seg2::Line { a: p(-3.0, 5.0), b: p(5.0, 5.0) }, Seg2::Line { a: p(5.0, 5.0), b: p(13.0, 9.0) }];
        let bent = crate::extrude_sheet(&Plane::XY, &[bent], -5.0, 15.0).unwrap();
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let parts = split_body_by_sheet_where_it_cuts(&cube, &bent, 0).unwrap().unwrap();
        let v = volumes(&parts);
        assert!(v.len() == 2 && rel(v[0], 437.5) < 1e-9 && rel(v[1], 562.5) < 1e-9, "{v:?}");
        assert!(parts.iter().all(|b| b.validity().is_empty()));
        for line in [Seg2::Line { a: p(-3.0, 5.0), b: p(5.0, 5.0) }, Seg2::Line { a: p(-3.0, 20.0), b: p(13.0, 20.0) }] {
            let sheet = crate::extrude_sheet(&Plane::XY, &[vec![line]], -5.0, 15.0).unwrap();
            assert!(split_body_by_sheet_where_it_cuts(&cube, &sheet, 0).unwrap().is_none());
        }
        assert!(split_body_by_sheet_where_it_cuts(&cube, &cube, 0).is_err());
    }

    /// A face of a creased sheet whose smooth part ends inside the body cuts with the whole sheet
    /// (#17250, the loft of #17192): two spans meeting tangent from x = -3 to 9, then a line rising
    /// 1 in 50 from their end (a crease of about 1.15°) to x = 13, extruded from z = -5 to 15. The
    /// spans alone end inside the cube 0…10; the whole sheet cuts it into two closed solids, the
    /// part under it 10 ∫ y dx over x 0…10 (y a cubic in x on each span: Gauss–Legendre at three
    /// points is exact; the line's ∫ over 9…10 is 6.01).
    #[test]
    fn a_face_of_a_creased_sheet_that_stops_short_splits_with_the_whole_sheet() {
        let ys = [[5.0, 5.0, 4.0, 4.0], [4.0, 4.0, 6.0, 6.0]];
        let bern = |y: &[f64; 4], t: f64| {
            let s = 1.0 - t;
            y[0] * s * s * s + 3.0 * y[1] * s * s * t + 3.0 * y[2] * s * t * t + y[3] * t * t * t
        };
        // ∫ y dx over the span's t0…t1 (dx = 6 dt).
        let integral = |y: &[f64; 4], t0: f64, t1: f64| {
            let (m, h) = (0.5 * (t0 + t1), 0.5 * (t1 - t0));
            let g = (0.6f64).sqrt();
            6.0 * h * (5.0 * bern(y, m - h * g) + 8.0 * bern(y, m) + 5.0 * bern(y, m + h * g)) / 9.0
        };
        let under = 10.0 * (integral(&ys[0], 0.5, 1.0) + integral(&ys[1], 0.0, 1.0) + 6.01);
        let mut chain: Vec<Seg2> = ys
            .iter()
            .enumerate()
            .map(|(i, y)| {
                let x0 = -3.0 + 6.0 * i as f64;
                let p = |k: usize| Vec2::new(x0 + 2.0 * k as f64, y[k]);
                Seg2::Cubic { p0: p(0), p1: p(1), p2: p(2), p3: p(3) }
            })
            .collect();
        chain.push(Seg2::Line { a: Vec2::new(9.0, 6.0), b: Vec2::new(13.0, 6.08) });
        let sheet = crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 15.0).unwrap();
        assert_eq!(sheet.face_count(), 3);
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let parts = split_body(&cube, &SplitTool::Face { body: &sheet, face: leftmost(&sheet) }).unwrap();
        let v = volumes(&parts);
        assert_eq!(v.len(), 2, "{v:?}");
        // The part under the sheet is the smaller: 485.725 of 1000.
        assert!(rel(v[0], under) < 1e-6 && rel(v[1], 1000.0 - under) < 1e-6, "{v:?} vs {under}");
        assert!(parts.iter().all(|b| b.validity().is_empty()), "{v:?}");
    }

    /// A round held by its definition is cut by its certified net within its own edges only,
    /// never continued past them (its net continued would stand a bare B-spline in for the
    /// round). The bottom rim round (radius 5) of a disc r 20, h 20 (its torus about r 15, z 5),
    /// copied out as a surface on its own, enters a block x 12…18, y −2…2, z −5…4 through x = 18
    /// (at z = 1) and ends inside it at its bottom edge (r 15, z 0): the block is not split, and
    /// Split Body says why.
    #[test]
    fn a_round_that_ends_inside_the_body_is_not_continued_and_says_why() {
        let disc = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 20.0).unwrap();
        let rounded = crate::fillet(&disc, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let on_round = Vec3::new(17.5, 0.0, 5.0 - (25.0f64 - 6.25).sqrt());
        let round = crate::copy_faces(&rounded, &[on_round]).unwrap();
        assert_eq!(round.face_count(), 1);
        assert!(crate::face_surface(&round, 0).is_none(), "the copy keeps the round's definition, no analytic surface");
        let block = box_solid(Vec3::new(12.0, -2.0, -5.0), Vec3::new(18.0, 2.0, 4.0)).unwrap();
        if let Ok(parts) = split_body(&block, &SplitTool::Face { body: &round, face: 0 }) {
            assert_eq!(parts.len(), 1, "{:?}", volumes(&parts));
        }
        let why = split_body_not_continued(&block, &round, 0).unwrap().unwrap_or_default();
        assert!(why.contains("a round, a sweep or a ball patch"), "{why}");
    }

    /// Whether `parts` are two or more closed solids (main's `closed_solids`, on SMLib's manifold
    /// test): no part a surface, none with an open edge.
    fn closed_solids(parts: &[Body]) -> Result<bool> {
        if parts.len() < 2 {
            return Ok(false);
        }
        for part in parts {
            if part.is_surface() || part.open_edge_count()? > 0 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn volumes(parts: &[Body]) -> Vec<f64> {
        let mut v: Vec<f64> = parts.iter().map(|b| measure(b).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    }

    /// A cylinder r 5 along z through a sphere r 15 on its axis, split by the sphere's face:
    /// the core inside the sphere and the two ends outside it. The sphere is closed, so its face
    /// has no edge to extend past; the split takes the sphere as it is (before the port to scx, the old
    /// kernel refused it with status 1001, and Extrude To a sphere fell back to its old trim).
    #[test]
    fn a_cylinder_through_a_sphere_splits_by_its_face_into_core_and_ends() {
        let rod = cylinder(Vec3::new(0.0, 0.0, -30.0), Vec3::Z, 5.0, 60.0).unwrap();
        let ball = crate::sphere(Vec3::ZERO, 15.0).unwrap();
        let face = ball.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let parts = split_body(&rod, &SplitTool::Face { body: &ball, face }).unwrap();
        let v = volumes(&parts);
        let pi = std::f64::consts::PI;
        // The rod inside the sphere: twice the integral of sqrt(225 - r^2) over the r 5 disc.
        let core = 4.0 * pi / 3.0 * (15.0_f64.det_powi(3) - 200.0_f64.det_powf(1.5));
        let whole = pi * 25.0 * 60.0;
        let end = (whole - core) / 2.0;
        assert!(v.len() == 3, "{v:?}");
        assert!(rel(v[0], end) < 1e-4 && rel(v[1], end) < 1e-4 && rel(v[2], core) < 1e-4, "{v:?}, core {core}, ends {end}");
        // The same rod across the sphere, its poles outside the rod: the same parts.
        let across = cylinder(Vec3::new(-30.0, 0.0, 0.0), Vec3::X, 5.0, 60.0).unwrap();
        let v = volumes(&split_body(&across, &SplitTool::Face { body: &ball, face }).unwrap());
        assert!(v.len() == 3, "{v:?}");
        assert!(rel(v[0], end) < 1e-4 && rel(v[1], end) < 1e-4 && rel(v[2], core) < 1e-4, "{v:?}, core {core}, ends {end}");
    }

    /// A round along a curved edge keeps its definition (`Surface::Blend`), which has no (u, v)
    /// of its own, and is a split tool by its face's NURBS form. A cylinder r 20, 20 tall, its
    /// bottom rim rounded r 5: the round is the torus of major radius 15 and tube radius 5 about
    /// (0, 0, 5). Shelled 2 in from the top, the cavity's round is that torus with tube radius 3.
    /// A tube r 16 to 17, 20 tall, split by either round: below the torus of tube radius r it
    /// holds 2 pi times the integral of (5 - sqrt(r^2 - u^2)) (15 + u) over u = rho - 15 in
    /// [1, 2]. Both splits were refused (#23158): "the split tool's surface: not supported yet:
    /// a blend's label".
    #[test]
    #[ignore = "open question: scx_boolean::split by the round's torus extended cuts the tube where the whole torus crosses it, 3 parts (25.04 below, 986.6 inside, 1061.8 above); solidcore took the round's half and made 2 (scx eef7f0719, split now wired)"]
    fn a_tube_splits_by_a_round_on_a_cylinder_rim_and_by_the_round_of_its_shell() {
        let pi = std::f64::consts::PI;
        let disc = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 20.0).unwrap();
        let rounded = crate::fillet(&disc, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let shelled = crate::shell(&rounded, &[Vec3::new(0.0, 0.0, 20.0)], 2.0).unwrap();
        let outer = cylinder(Vec3::ZERO, Vec3::Z, 17.0, 20.0).unwrap();
        let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 16.0, 22.0).unwrap();
        let tube = crate::boolean(&outer, &bore, crate::BoolOp::Cut).unwrap().unwrap();
        let whole = pi * (289.0 - 256.0) * 20.0;
        // The integral of sqrt(r^2 - u^2) and of u sqrt(r^2 - u^2).
        let f = |r: f64, u: f64| u / 2.0 * (r * r - u * u).sqrt() + r * r / 2.0 * (u / r).det_asin();
        let g = |r: f64, u: f64| -(r * r - u * u).det_powf(1.5) / 3.0;
        let below = |r: f64| 2.0 * pi * (5.0 * 16.5 - (g(r, 2.0) - g(r, 1.0)) - 15.0 * (f(r, 2.0) - f(r, 1.0)));
        // The round's face of each body: the face at the point (17.5, 0, z) of its torus.
        let round_of = |b: &Body, r: f64| {
            let z = 5.0 - (r * r - 2.5f64 * 2.5).sqrt();
            let i = b.face_at(Vec3::new(17.5, 0.0, z), 1e-6).unwrap();
            // scx makes a cylinder rim's round as the exact torus it is (or a blend surface).
            assert!(
                matches!(
                    b.scx().unwrap().face(b.face_id(i).unwrap()).unwrap().surface(),
                    scx_surface::Surface::Procedural(_) | scx_surface::Surface::Torus(_)
                ),
                "face {i} of the r {r} round keeps its definition"
            );
            i
        };
        for (b, r) in [(&rounded, 5.0), (&shelled, 3.0)] {
            let v = volumes(&split_body(&tube, &SplitTool::Face { body: b, face: round_of(b, r) }).unwrap());
            let low = below(r);
            assert!(
                v.len() == 2 && rel(v[0], low.min(whole - low)) < 1e-6 && rel(v[1], low.max(whole - low)) < 1e-6,
                "r {r}: {v:?}, below {low}, whole {whole}"
            );
        }
    }

    #[test]
    fn split_body_by_plane_and_by_a_face() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pl = Plane::new(Vec3::new(4.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let v = volumes(&split_body(&b, &SplitTool::Plane(pl)).unwrap());
        assert!(v.len() == 2 && rel(v[0], 2400.0) < 1e-9 && rel(v[1], 3600.0) < 1e-9, "{v:?}");
        // A plate with a hole split through the hole: two equal halves.
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
        let holed = crate::boolean(&plate, &pin, crate::BoolOp::Cut).unwrap().unwrap();
        let pl = Plane::new(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let v = volumes(&split_body(&holed, &SplitTool::Plane(pl)).unwrap());
        let half = (12000.0 - std::f64::consts::PI * 250.0) / 2.0;
        assert!(v.len() == 2 && rel(v[0], half) < 1e-4 && rel(v[1], half) < 1e-4, "{v:?}");
        // A box split by a cylinder's side: the core and the rest.
        let tool = cylinder(Vec3::new(5.0, 10.0, -5.0), Vec3::Z, 4.0, 40.0).unwrap();
        let side = tool.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let v = volumes(&split_body(&b, &SplitTool::Face { body: &tool, face: side }).unwrap());
        let core = std::f64::consts::PI * 16.0 * 30.0;
        assert!(v.len() == 2 && rel(v[0], core) < 1e-3 && rel(v[1], 6000.0 - core) < 1e-3, "{v:?}");
        // A plane that misses gives the body back.
        let far = Plane::new(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        assert_eq!(split_body(&b, &SplitTool::Plane(far)).unwrap().len(), 1);
    }

    /// Sketch arcs split exactly (a circular edge), a listed face the tool misses is named, and
    /// the map gives each new face its source.
    #[test]
    fn sketch_arc_splits_exactly_and_misses_are_named() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let t = top(&b, 30.0);
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 6.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 };
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 30.0), ..Plane::XY };
        let tool = SplitTool::Curves { plane, curves: vec![vec![arc]], along: None, one_curve: Vec::new() };
        let (s, map) = split_faces_with_map(&b, &[t], &tool).unwrap();
        assert_eq!(map.len(), s.face_count());
        assert_eq!(map.iter().filter(|o| **o == t).count(), 2);
        let mut tops: Vec<f64> = s.faces(0.001).unwrap().iter().filter(|f| (f.centroid.z - 30.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        let quarter = std::f64::consts::PI * 36.0 / 4.0;
        // (Face areas come from meshes.)
        assert!(rel(tops[0], quarter) < 1e-3 && rel(tops[1], 200.0 - quarter) < 1e-3, "{tops:?}");
        assert!(s.scx().unwrap().edges().any(|e| matches!(e.shape(), scx_brep::EdgeShape::Curve { curve: Curve::Circle(_) | Curve::Nurbs(_), .. })));
        // A listed face the tool misses is named: the plane z = 10 crosses the sides, not the top.
        let mid = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
        let side = b.faces(0.01).unwrap().iter().position(|f| (f.centroid.x - 10.0).abs() < 1e-6).unwrap();
        assert!(split_faces(&b, &[side], &SplitTool::Plane(mid)).is_ok());
        let e = split_faces(&b, &[side, t], &SplitTool::Plane(mid)).unwrap_err().to_string();
        assert!(e.contains(&format!("face {t}")), "{e}");
    }

    #[test]
    fn a_tool_that_misses_is_an_error() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pl = Plane::new(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        assert!(split_faces(&b, &[0], &SplitTool::Plane(pl)).is_err());
        assert!(split_faces(&b, &[99], &SplitTool::Plane(Plane::XY)).is_err());
    }

    /// A wall (the line y = 0 from x = 0 to 10, swept 10 up z) turned over with Reverse Normal
    /// splits at x = 5 into two halves of 50 (#13640), each facing as the turned wall did: the
    /// other way from the wall.
    #[test]
    fn a_turned_wall_splits_and_its_pieces_keep_its_side() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let wall = crate::extrude_sheet(&Plane::XY, &[line], 0.0, 10.0).unwrap();
        let turned = crate::reverse_faces(&wall, &[]).unwrap();
        let normal = |b: &Body| b.faces(0.01).unwrap().iter().map(|f| f.plane_normal.unwrap()).collect::<Vec<_>>();
        let [n] = normal(&turned)[..] else { panic!("one face") };
        let [m] = normal(&wall)[..] else { panic!("one face") };
        assert!(n.dot(m) < -1.0 + 1e-9, "{n:?} vs {m:?}");
        let pl = Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let s = split_faces(&turned, &[0], &SplitTool::Plane(pl)).unwrap();
        assert_eq!(s.face_count(), 2);
        assert!(s.faces(0.01).unwrap().iter().all(|f| rel(f.area, 50.0) < 1e-9));
        assert!(normal(&s).iter().all(|k| k.dot(n) > 1.0 - 1e-9), "{:?} vs {n:?}", normal(&s));
    }

    /// A box 10 × 20 × 30 split by a wall at x = 4 (a sheet past the box on every side) comes
    /// apart into 2400 and 3600, the part behind the wall's face first; split by the same wall
    /// turned over with Reverse Normal, the parts come in the other order (#13640).
    #[test]
    fn a_turned_tool_sheet_splits_a_body_with_its_sides_swapped() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let line = vec![Seg2::Line { a: Vec2::new(4.0, -5.0), b: Vec2::new(4.0, 25.0) }];
        let wall = crate::extrude_sheet(&Plane::XY, &[line], -5.0, 35.0).unwrap();
        let turned = crate::reverse_faces(&wall, &[]).unwrap();
        let v = |tool: &Body| split_body_by_faces(&b, tool, 0, &[0]).unwrap().iter().map(|p| measure(p).unwrap().volume).collect::<Vec<_>>();
        let (a, z) = (v(&wall), v(&turned));
        assert!(a.len() == 2 && z.len() == 2, "{a:?} {z:?}");
        assert!(rel(a[0] + a[1], 6000.0) < 1e-9 && (rel(a[0], 2400.0) < 1e-9 || rel(a[0], 3600.0) < 1e-9), "{a:?}");
        assert!(rel(z[0], a[1]) < 1e-9 && rel(z[1], a[0]) < 1e-9, "{a:?} then {z:?}");
    }

    /// #20389: a bar run along the travel up to a quarter of a cylinder (axis z through (30, 20),
    /// radius 10, the quarter toward +x +y) is cut where it crosses the cylinder the way it does at
    /// the pick, not where it first meets the cylinder extended. The bar covers y 22…28 and z 0…4,
    /// where the cylinder spans x = 30 ∓ √(100 − (y − 20)²). From x = −10 along +x it leaves the
    /// cylinder at the quarter: the piece at the start runs to the far crossing,
    /// 4 · (6 · 40 + ∫₂⁸ √(100 − u²) du). From x = 60 along −x it goes in there: the piece at the
    /// start runs to the near crossing, 4 · (6 · 30 − ∫₂⁸ √(100 − u²) du).
    #[test]
    fn a_bar_is_cut_where_it_crosses_the_cylinder_as_at_the_pick() {
        let quarter = vec![Seg2::Arc { center: Vec2::new(30.0, 20.0), radius: 10.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[quarter], -5.0, 10.0).unwrap();
        let h = 10.0 / 2f64.sqrt();
        let near = Vec3::new(30.0 + h, 20.0 + h, 2.0);
        let primitive = |u: f64| u / 2.0 * (100.0 - u * u).sqrt() + 50.0 * (u / 10.0).det_asin();
        let segment = primitive(8.0) - primitive(2.0);
        for (from, to, travel, want) in [(-10.0, 60.0, Vec3::X, 4.0 * (240.0 + segment)), (60.0, -10.0, -Vec3::X, 4.0 * (180.0 - segment))] {
            let bar = crate::box_solid(Vec3::new(f64::min(from, to), 22.0, 0.0), Vec3::new(f64::max(from, to), 28.0, 4.0)).unwrap();
            let parts = split_at_facing_side(&bar, &sheet, 0, near, travel).unwrap();
            // The piece at the start: the one reaching `from`.
            let start = parts
                .iter()
                .find(|p| {
                    let b = p.exact_bounds().unwrap();
                    (b.min.x - from).abs() < 1e-6 || (b.max.x - from).abs() < 1e-6
                })
                .unwrap();
            let got = measure(start).unwrap().volume;
            assert!(rel(got, want) < 1e-6, "from {from}: {got} vs {want}");
        }
    }

    /// #21864: a split-in pocket whose tangent spline outline merges a degree-2 vertex during
    /// pre-offset healing must remain separate from the raised face regardless of loop direction
    /// (both forward and reversed outlines must cut the same 4 mm recess instead of filling it).
    ///
    /// Test change (round 26, scx OPK1 builds both directions): the volume is now the closed form
    /// within a derived band, not 1_477_519.984 within 0.05, and the two directions give the same
    /// faces. The pocket is the outline projected along the sketch normal N (22.5 degrees) onto the
    /// r 99 wall and left there while the rest of the wall moves to r 95: a sketch point (u, v)
    /// lands at angle asin(u / 99) from N and height v, so the recess is (99^2 - 95^2) / 2 = 388
    /// times the outline's area in (angle, height), A = closed integral of asin(u / 99) dv over
    /// its nine pieces = 0.7350534812776 (Gauss-Legendre 20 and 40 points per piece agree to
    /// 1e-15), and V = 470400 pi - 388 A = 1_477_519.983_497_9 (scx's 1477519.9835). Band: the
    /// measure's MASS_ACCURACY (1e-9 x V = 1.48e-3) plus the recess's walls placed within the
    /// body's resolution zone (1e-5) along the outline (31.8 mm on the wall) 4 mm deep (1.27e-3):
    /// 2.75e-3, rounded up to 3e-3. scx gives 14 faces either way; the pin's reversed run gave 15
    /// (best for users: the outline's direction does not change the part).
    #[test]
    fn offset_face_keeps_split_pocket_regardless_of_spline_outline_direction() {
        use solidcraft_values::{Loop2, Region2};
        use std::f64::consts::TAU;

        // Unit checks for `on_split_line` across joined/merged recorded split lines.
        let l1 = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0)];
        let l2 = vec![Vec3::new(5.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        let l3 = vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0)];
        let keep_lines = vec![l1, l2, l3];
        // Edge spanning l1 + l2 (merged degree-2 vertex at x = 5): every sample lies on the union.
        let merged_pts =
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.5, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), Vec3::new(7.5, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        assert!(crate::heal::on_split_line(&merged_pts, &keep_lines));
        // Diagonal chord bridging l2 and l3 across the corner (10, 0): interior samples miss both.
        let chord_pts =
            [Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.25, 2.5, 0.0), Vec3::new(7.5, 5.0, 0.0), Vec3::new(8.75, 7.5, 0.0), Vec3::new(10.0, 10.0, 0.0)];
        assert!(!crate::heal::on_split_line(&chord_pts, &keep_lines));
        assert!(!crate::heal::on_split_line(&[], &keep_lines));
        assert!(!crate::heal::on_split_line(&merged_pts, &[]));

        let outer = Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: 101.0, start: 0.0, sweep: TAU }] };
        let inner = Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: 99.0, start: 0.0, sweep: TAU }] };
        let tube = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![inner] }], 0.0, 400.0).unwrap().remove(0);
        let f_pos = tube.face_within(Vec3::new(0.0, 99.0, 10.0), 1.0).unwrap().unwrap();
        let f_neg = tube.face_within(Vec3::new(0.0, -99.0, 10.0), 1.0).unwrap().unwrap();
        let mut faces = vec![f_pos];
        if f_neg != f_pos {
            faces.push(f_neg);
        }
        let pl_y = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let tube = split_faces(&tube, &faces, &SplitTool::Plane(pl_y)).unwrap();

        let p = |x: f64, y: f64| Vec2::new(x, y);
        let forward = vec![
            Seg2::Line { a: p(-8.44878, 378.5), b: p(-3.799174, 378.5) },
            Seg2::Cubic { p0: p(-3.799174, 378.5), p1: p(-2.442599, 378.499905), p2: p(-1.254548, 377.587947), p3: p(-0.902724, 376.277972) },
            Seg2::Cubic { p0: p(-0.902724, 376.277972), p1: p(-0.550956, 374.96748), p2: p(-1.122935, 373.583376), p3: p(-2.297185, 372.903494) },
            Seg2::Cubic { p0: p(-2.297185, 372.903494), p1: p(-3.848691, 372.005326), p2: p(-5.399984, 371.106791), p3: p(-6.950631, 370.207141) },
            Seg2::Cubic { p0: p(-6.950631, 370.207141), p1: p(-7.875272, 369.670732), p2: p(-9.015685, 369.668575), p3: p(-9.940929, 370.204788) },
            Seg2::Cubic { p0: p(-9.940929, 370.204788), p1: p(-10.867204, 370.741687), p2: p(-11.433462, 371.734105), p3: p(-11.433499, 372.803648) },
            Seg2::Line { a: p(-11.433499, 372.803648), b: p(-11.433499, 375.5) },
            Seg2::Cubic { p0: p(-11.433499, 375.5), p1: p(-11.433488, 376.294081), p2: p(-11.120363, 377.057985), p3: p(-10.56026, 377.62132) },
            Seg2::Cubic { p0: p(-10.56026, 377.62132), p1: p(-10.001249, 378.183525), p2: p(-9.241693, 378.499988), p3: p(-8.44878, 378.5) },
        ];
        let reversed: Vec<Seg2> = forward
            .iter()
            .rev()
            .map(|s| match *s {
                Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
                Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: p3, p1: p2, p2: p1, p3: p0 },
                other => other,
            })
            .collect();

        // Precomputed unit vector for the sketch plane X axis (unit normalization of (-0.382683, 0.92388, 0)).
        const SKETCH_X: Vec3 = Vec3::new(-0.382_682_898_036_223, 0.923_879_753_837_282, 0.0);
        // Precomputed plain offset-tube volume: pi * (101^2 - 95^2) * 400 = 470_400 * pi mm^3.
        const PLAIN_TUBE_VOL: f64 = 1_477_805.184_292_861_8;

        let sk_plane = Plane::new(Vec3::ZERO, SKETCH_X, Vec3::Z).unwrap();
        let target = tube.face_within(Vec3::new(91.464074, 37.88566, 10.0), 1.0).unwrap().unwrap();
        let picks = [Vec3::new(91.464074, 37.88566, 10.0), Vec3::new(91.464074, -37.88566, 10.0)];

        let run_case = |segs: Vec<Seg2>| {
            let split = split_faces(&tube, &[target], &SplitTool::Curves { plane: sk_plane, curves: vec![segs], along: None, one_curve: Vec::new() })
                .unwrap();
            // Even a second heal after degree-2 vertex merging must keep the pocket separate.
            let healed_once = crate::boolean_record::healed(&split).unwrap().with_split_lines(split.splits.clone());
            let healed_twice = crate::boolean_record::healed(&healed_once).unwrap().with_split_lines(split.splits.clone());
            assert_eq!(healed_twice.face_count(), split.face_count());
            let raised = crate::offset_faces(&split, &picks, 4.0).unwrap();
            let vol = raised.volume_at(1e-6).unwrap();
            let raised_healed = crate::offset_faces(&healed_twice, &picks, 4.0).unwrap();
            let healed_vol = raised_healed.volume_at(1e-6).unwrap();
            assert_eq!(raised_healed.face_count(), raised.face_count());
            assert!((healed_vol - vol).abs() < 1e-3, "repeated-heal offset volume ({healed_vol:.3}) must match split offset volume ({vol:.3})");
            (raised.face_count(), vol)
        };

        let (fwd_faces, fwd_vol) = run_case(forward);
        let (rev_faces, rev_vol) = run_case(reversed);
        assert!(fwd_vol < PLAIN_TUBE_VOL - 200.0, "forward pocket was filled: {fwd_vol:.3} vs plain {PLAIN_TUBE_VOL:.3}");
        let closed_form = 1_477_519.983_497_9;
        let band = crate::MASS_ACCURACY * closed_form + 31.8 * 1e-5 * 4.0;
        assert!(band < 3e-3, "{band}");
        assert!((fwd_vol - closed_form).abs() < 3e-3, "forward volume {fwd_vol:.6} vs {closed_form}");
        assert!((rev_vol - closed_form).abs() < 3e-3, "reversed volume {rev_vol:.6} vs {closed_form}");
        assert!(fwd_faces > 6 && rev_faces > 6, "recess walls must exist: fwd={fwd_faces}, rev={rev_faces}");
        assert_eq!(fwd_faces, rev_faces, "the outline's direction does not change the faces");
    }

    /// The plate of #41734, 9 by 60 by 40 with a pocket under its last 6 mm along the curve
    /// `curve` (x and y), and the skin that carries the pocket's wall on up to the plate's side
    /// `x = 9 + shift`: over the pocket's edge, a line along the plate's top and one up its side,
    /// and at the open end a line or (`bent`) a curve. The skin is a Boundary Surface, or a loft.
    fn skin_over_a_pocket(curve: [[f64; 2]; 4], bent: bool, loft: bool, shift: f64) -> (Body, Body) {
        use crate::{BoundaryCurve, Continuity, CurveSource, boundary_surface};
        use solidcraft_values::{Loop2, Region2};
        let [c0, c1, c2, c3] = curve.map(|[x, y]| Vec2::new(x, y));
        let edge = Seg2::Cubic { p0: c0, p1: c1, p2: c2, p3: c3 };
        let corner = Vec2::new(9.0, -30.0);
        let outer = Loop2 { segs: vec![edge, Seg2::Line { a: c3, b: corner }, Seg2::Line { a: corner, b: c0 }] };
        let plate = box_solid(Vec3::new(0.0, -30.0, 0.0), Vec3::new(9.0, 30.0, 40.0)).unwrap();
        let pocket = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 34.0).unwrap().remove(0);
        let plate = crate::boolean(&plate, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let at = |x: f64, y: f64, z: f64| Vec3::new(x + shift, y, z);
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let low = Plane { origin: at(0.0, 0.0, 34.0), x: Vec3::X, y: Vec3::Y };
        let side = Plane { origin: at(9.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let top = line((-30.0, 40.0), (-12.0, 40.0));
        if loft {
            assert!(!bent, "the loft is only made with straight ends");
            return (plate, crate::loft_sheet(&[(low, vec![edge]), (side, vec![top])]).unwrap());
        }
        let sketch = |label: &str, plane: Plane, seg: Seg2| BoundaryCurve {
            label: label.into(),
            source: CurveSource::Sketch { plane, segs: vec![seg] },
            continuity: Continuity::G0,
            strength: 1.0,
        };
        let first = if shift == 0.0 {
            let mid = (c0 + c3) * 0.125 + (c1 + c2) * 0.375;
            let source = CurveSource::Edges { body: &plate, at: vec![Vec3::new(mid.x, mid.y, 34.0)] };
            BoundaryCurve { label: "pocket".into(), source, continuity: Continuity::G0, strength: 1.0 }
        } else {
            sketch("pocket", low, edge)
        };
        let open = Plane { origin: at(0.0, -30.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let end = if bent {
            let p = [(9.0, 40.0), (7.0, 38.0), (2.25, 36.0), (2.25, 34.0)].map(|(x, z)| Vec2::new(x, z));
            Seg2::Cubic { p0: p[0], p1: p[1], p2: p[2], p3: p[3] }
        } else {
            line((9.0, 40.0), (c0.x, 34.0))
        };
        let across = [sketch("open end", open, end), sketch("front", side, line((-12.0, 34.0), (-12.0, 40.0)))];
        let skin = boundary_surface(&[first, sketch("top", side, top)], &across).unwrap();
        (plate, skin)
    }

    /// The pocket curves of #41734's cases P1 to P4.
    const POCKETS: [[[f64; 2]; 4]; 4] = [
        [[2.25, -30.0], [4.5, -24.0], [9.0, -18.0], [9.0, -12.0]],
        [[2.25, -30.0], [4.5, -24.0], [6.0, -18.0], [9.0, -12.0]],
        [[2.25, -30.0], [2.25, -24.0], [9.0, -18.0], [9.0, -12.0]],
        [[2.25, -30.0], [2.25, -24.0], [6.75, -18.0], [9.0, -12.0]],
    ];

    /// A Boundary Surface over a pocket's own edge splits the plate as the loft through the same
    /// curves does (#41734): its side is fitted to the edge and swings to both sides of it, and it
    /// leaves the plate's side wall tangentially at the pocket's end (P1, P3), passing it a hair
    /// there. The wedge by a straight loft is an exact volume (Simpson over the height, where the
    /// section is quadratic); the Boundary Surface's, another surface between the same curves, is
    /// within 1 % of it. P2 with the bent end came apart before too and keeps its volume.
    #[test]
    fn a_boundary_surface_over_a_pocket_s_edge_splits_the_plate() {
        let exact = [151.875, 192.375, 182.25, 212.625];
        let cases: [(usize, bool, bool, f64, f64); 6] = [
            (0, false, true, exact[0], 0.01),
            (0, false, false, exact[0], 0.01 * exact[0]),
            (0, true, false, 174.6971, 0.01),
            (1, true, false, 215.1593, 0.01),
            (2, false, false, exact[2], 0.01 * exact[2]),
            (3, true, false, 235.9701, 0.01),
        ];
        for (pocket, bent, loft, wedge, within) in cases {
            let (plate, skin) = skin_over_a_pocket(POCKETS[pocket], bent, loft, 0.0);
            let parts = split_body(&plate, &SplitTool::Face { body: &skin, face: 0 }).unwrap();
            let case = format!("P{} bent {bent} loft {loft}", pocket + 1);
            assert_eq!(parts.len(), 2, "{case}");
            let mut v: Vec<f64> = parts.iter().map(|p| measure(p).unwrap().volume).collect();
            v.sort_by(f64::total_cmp);
            assert!((v[0] - wedge).abs() < within, "{case}: a wedge of {}, not {wedge}", v[0]);
            let whole = measure(&plate).unwrap().volume;
            assert!((v[0] + v[1] - whole).abs() < 0.01, "{case}: {v:?} of {whole}");
        }
        // faces asked to cut exactly as they are never move: this one is refused, a hair off
        let (plate, skin) = skin_over_a_pocket(POCKETS[0], false, false, 0.0);
        assert!(split_body_by_faces(&plate, &skin, 0, &[0]).is_err());
    }

    /// The skin of #41734 moved off the plate cuts nothing and leaves it whole.
    #[test]
    fn a_boundary_surface_off_the_plate_leaves_it_whole() {
        let (plate, skin) = skin_over_a_pocket(POCKETS[0], false, false, 20.0);
        let parts = split_body(&plate, &SplitTool::Face { body: &skin, face: 0 }).unwrap();
        assert_eq!(parts.len(), 1);
        assert!((measure(&parts[0]).unwrap().volume - measure(&plate).unwrap().volume).abs() < 1e-6);
    }
}
