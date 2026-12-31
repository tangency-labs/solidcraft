//! Split Face and Split Body: divide chosen faces of a body along where a tool meets them (a
//! plane, another face's surface, or sketch curves swept along a direction), leaving the solid
//! unchanged, or cut a body in two along the tool. Edges the split line ends on are cut in every
//! face that uses them.
//!
//! A tool is a set of exact surface patches: schema 4 record surfaces, each over a parameter box,
//! unbounded where the tool is (a plane, a face's surface extended). A plane is one patch, so is a
//! face's surface; a sketch curve is one patch per segment swept along the direction (a line a
//! plane strip, an arc swept square to its sketch a cylinder strip, any other segment its exact
//! rational Bézier extruded), an open curve's ends continued by lines past the body. SMLib cuts
//! the faces where the patches meet them ([`solidcraft_smlib::Brep::split_faces`]), its own
//! intersection curves trimmed to each face, and slices a body with one patch
//! ([`solidcraft_smlib::Brep::split_body`]); the history is SMLib's own.
//!
//! Which side of a tool a point is on is its offset along the normal of the nearest patch
//! ([`ToolSide`]; at a corner of a sketch curve, where two are as near, of the one that offset is
//! largest from): each patch's surface is prepared once (its projection grid kept), never per
//! point. Every patch's normal points to the tool's positive side: a plane's normal, a face's
//! outward side, the left of a sketch curve (inside a closed one, counter-clockwise).

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::TAU;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_ops::eval_surface::Form;
use solidcore_ops::eval_surface::Starts;
use solidcore_record::brep::{self, Frame, Surface};
use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::Aabb3;
use solidcraft_geom::bspline::HPoint;
use solidcraft_smlib::sweeps::Curve;

use crate::body::Body;
use crate::build::free_form_degree;
use crate::history::{EdgeOrigin, FaceOrigin, History};
use crate::{KernelError, PathSeg, Result, guard, record};

/// What a face tool has to part of the faces it cuts ([`split_apart_if_crossed`]).
pub(crate) use solidcore_ops::split::FarPoints;

/// What a target face has to part of an extension or of walls run out to it: their corners `far` from
/// the pieces the points `near`, where they start, are on. A target that parts less, cutting one of
/// several through and ending on the rim beside it, is continued to the others.
pub(crate) fn far_points(near: &[Vec3], far: &[Vec3]) -> FarPoints {
    let of = |p: &[Vec3]| p.iter().map(|p| [p.x, p.y, p.z]).collect();
    FarPoints { near: of(near), far: of(far) }
}

/// What splits the faces: a plane, another body's face, sketch curves swept, or curves in space
/// swept ([`solidcraft_kernel_api::SplitTool`] over solidcore's body).
pub type SplitTool<'a> = solidcraft_kernel_api::SplitTool<'a, Body>;

/// A cut by a curve in space that runs where the curve is not ([`curves3d_strays`]).
pub use solidcraft_kernel_api::CutStray;
use solidcraft_kernel_api::SpaceSeg;
/// A curve in space as a split tool ([`curves3d_tool`] makes them).
pub use solidcraft_kernel_api::SweptCurve;

/// A segment of a 3D curve as the kernel interface carries it.
fn space_seg(s: &PathSeg) -> SpaceSeg {
    match s {
        PathSeg::Line { a, b } => SpaceSeg::Line { a: *a, b: *b },
        PathSeg::Arc { a, center, axis, angle } => SpaceSeg::Arc { a: *a, center: *center, axis: *axis, angle: *angle },
        PathSeg::Curve { plane, seg } => SpaceSeg::Curve { plane: *plane, seg: *seg },
        PathSeg::Bezier(b) => SpaceSeg::Bezier(b.ctrl().iter().map(|q| [q.x, q.y, q.z, q.w]).collect()),
    }
}

/// A 3D split curve's segments as the kernel's path segments (a Bézier span whose control points
/// are not a valid span refused).
fn path_segs(w: &SweptCurve) -> Result<Vec<PathSeg>> {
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
/// [`solidcore_ops::curve_sweep::sweep_direction`]). Refused: no curves, a curve with no segments
/// or a point that is not finite, a zero direction, normals that cancel out, and a sweep that
/// lies in the face's tangent plane, or within 1° of it, at every sample of a curve (the sheet
/// would touch the face, or cross it too shallowly for where it crosses to be reliable,
/// [`solidcore_ops::curve_sweep::ALONG_FACE`], for the curve's whole length).
pub fn curves3d_tool(body: &Body, faces: &[usize], wires: Vec<Vec<PathSeg>>, along: Option<Vec3>) -> Result<SplitTool<'static>> {
    use solidcore_ops::curve_sweep::{self as cs, SweepRefusal};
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
    let reach = reach_of(body).diagonal().max(1.0);
    let tol = (body.size() * 1e-2).max(1e-6);
    let mut out = Vec::with_capacity(wires.len());
    for (i, segs) in wires.into_iter().enumerate() {
        let n = i + 1;
        let pts = chain_points(&segs, tol);
        if pts.is_empty() {
            return Err(invalid(format!("3D curve {n} has no segments")));
        }
        if !pts.iter().all(|p| p.is_finite()) {
            return Err(invalid(format!("3D curve {n} has a point that is not finite")));
        }
        let step = pts.len().div_ceil(MAX_DIRECTION_SAMPLES).max(1);
        let picked: Vec<Vec3> = pts.iter().step_by(step).chain(pts.last()).copied().collect();
        // Why a face the curve lies over has no normal there (a pole, an apex, material on both
        // sides): kept to name the cause when no face gives a normal at all.
        let mut no_normal: Option<String> = None;
        let samples: Vec<cs::Sample> = picked
            .iter()
            .map(|p| cs::Sample {
                at: a3(*p),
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
                        Some((a3(foot), a3(normal)))
                    })
                    .collect(),
            })
            .collect();
        let dir = cs::sweep_direction(&samples, along.map(a3)).map_err(|e| {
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
                SweepRefusal::AlongFace => {
                    format!(
                        "3D curve {n} would be swept along the face (tangent to it, or within 1° of that) for its whole length, so it cannot cut reliably across it"
                    )
                }
            })
        })?;
        let segs = reach_short_ends(body, faces, segs, v3(dir));
        out.push(SweptCurve { segs: segs.iter().map(space_seg).collect(), along: v3(dir), span: None });
    }
    Ok(SplitTool::Curves3d { wires: out })
}

/// Most points of one closed 3D curve the span of its sheet is measured at.
const MAX_SPAN_SAMPLES: usize = 128;

/// `tool` with each closed 3D curve that lies on the faces `faces` of `body` cutting them along
/// itself only: its sheet ends half way to the next place its sweep meets those faces, so a loop
/// on the front of a cylinder leaves the back whole
/// ([`solidcore_ops::curve_sweep::span_on_faces`]). An open curve keeps its whole sweep (a cut on
/// one side of a closed face divides nothing), and so does a curve off the faces. `None` where
/// that changes no curve, and for any other tool. Where the tool this gives cuts nothing, `tool`
/// as it was is the one to split with.
pub fn curves3d_on_faces(body: &Body, faces: &[usize], tool: &SplitTool<'static>) -> Result<Option<SplitTool<'static>>> {
    let SplitTool::Curves3d { wires } = tool else { return Ok(None) };
    let mut wires = wires.clone();
    let mut changed = false;
    for w in &mut wires {
        w.span = span_on_faces(body, faces, w)?;
        changed |= w.span.is_some();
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

/// Whether the whole of the line from `a` to `b`, not only its ends, is proved to lie within
/// `lies` of the faces `faces` of `body` ([`solidcore_ops::Body::curve_face_gap_bound`]): a chord
/// across a cylinder ends on it and does not. A line over an edge is halved, each part on its own
/// face.
fn line_lies_on_faces(body: &Body, faces: &[usize], [a, b]: [Vec3; 2], lies: f64) -> Result<bool> {
    let Some(form) = body.ops_body() else { return Ok(false) };
    let (ops, order) = &*form;
    let line = brep::Curve::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a3(a), a3(b)] };
    let Some(line) = solidcore_ops::curve_gap::GapCurve::new(&line) else { return Ok(false) };
    let mut parts = vec![([0.0, 1.0], 0)];
    while let Some((part, halvings)) = parts.pop() {
        let mut on = false;
        for f in faces {
            match ops.curve_face_gap_bound(order, *f, &line, part, 0.01 * lies) {
                Ok(gap) => on = gap.is_some_and(|gap| gap <= lies),
                Err(e) if crate::body::ops_stopped(&e) => return Err(crate::body::ops_failure("line on a face", e)),
                Err(_) => {}
            }
            if on {
                break;
            }
        }
        if !on && halvings == MAX_FACE_HALVINGS {
            return Ok(false);
        }
        if !on {
            let [from, to] = part;
            let mid = 0.5 * (from + to);
            parts.extend([([mid, to], halvings + 1), ([from, mid], halvings + 1)]);
        }
    }
    Ok(true)
}

/// The span of the sheet of `w` that meets the faces `faces` of `body` along the curve alone
/// ([`curves3d_on_faces`]); `None` where it keeps its whole sweep, also where the kernel can't
/// say what the sweep meets. Work that stopped is an error.
fn span_on_faces(body: &Body, faces: &[usize], w: &SweptCurve) -> Result<Option<[f64; 2]>> {
    use solidcore_ops::curve_sweep as cs;
    let segs = path_segs(w)?;
    let pts = chain_points(&segs, (body.size() * 1e-3).max(1e-6));
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return Ok(None) };
    if !cs::closes(a3(*first), a3(*last)) {
        return Ok(None);
    }
    let lies = (body.size() * 1e-4).max(1e-6);
    let step = pts.len().div_ceil(MAX_SPAN_SAMPLES).max(1);
    let hits = |p: Vec3, d: Vec3| -> Result<Option<Vec<f64>>> {
        let hits = unless_stopped(body.face_hits_by_ray(a3(p), a3(d)))?;
        Ok(hits.map(|hits| hits.iter().filter(|h| faces.contains(&h.face)).map(|h| h.distance).collect()))
    };
    let mut samples = Vec::new();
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
        let (Some(ahead), Some(behind)) = (hits(*p, w.along)?, hits(*p, -w.along)?) else { return Ok(None) };
        samples.push(cs::Crossing { off, slant: cs::slant(a3(normal), a3(w.along)), ahead, behind });
    }
    let span = cs::span_on_faces(&samples, lies);
    if span.is_none() {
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
    Ok(span)
}

/// The curves of `tool` whose cut also runs across the faces where no curve is, each with a point of
/// such a cut ([`solidcore_ops::Body::stray_cuts`]). `split` is what `tool` made of the faces
/// `faces` of `body`, its history over it. None for any other tool, and for bodies solidcore does
/// not hold.
pub fn curves3d_strays(body: &Body, faces: &[usize], tool: &SplitTool, split: &Body) -> Result<Vec<CutStray>> {
    use solidcore_ops::curve_sweep::{Cut, SplitCurve};
    let SplitTool::Curves3d { wires } = tool else { return Ok(Vec::new()) };
    let what = "cut along a 3D curve";
    // A body solidcore does not take has nothing to look at; stopped work is passed on.
    let form = |b: &Body| match b.ops_body_result(what, || KernelError::Invalid(format!("{what}: a mesh body has no exact edges"))) {
        Err(e @ KernelError::Stopped(_)) => Err(e),
        form => Ok(form.ok()),
    };
    let (Some(history), Some(before), Some(after)) = (split.history(), form(body)?, form(split)?) else { return Ok(Vec::new()) };
    let curve = |w: &SweptCurve| -> Result<SplitCurve> {
        let segs = path_segs(w)?;
        let length: f64 = segs.iter().filter_map(PathSeg::length).sum();
        let chord = (length * 3e-5).max(1e-9);
        Ok(SplitCurve { points: chain_points(&segs, chord).into_iter().map(a3).collect(), chord, along: a3(w.along) })
    };
    let curves = wires.iter().map(curve).collect::<Result<Vec<_>>>()?;
    let from = |f: &usize| history.faces.get(*f).into_iter().flat_map(|p| &p.origins);
    let cuts: Vec<Cut> = history
        .edges
        .iter()
        .enumerate()
        .filter(|(_, made)| !made.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { .. })))
        .map(|(edge, made)| Cut {
            edge,
            faces: made.faces.iter().flat_map(from).filter_map(|o| if let FaceOrigin::Face { face, .. } = o { Some(*face) } else { None }).collect(),
        })
        .collect();
    let found = before.0.stray_cuts(&before.1, faces, &curves, (&after.0, &after.1), &cuts);
    let found = found.map_err(|e| crate::body::ops_failure(what, e))?;
    Ok(found.into_iter().map(|s| CutStray { wire: s.curve, closed: s.closed, turned: s.turned, at: v3(s.at) }).collect())
}

/// The furthest short of the faces' edge (mm) an open 3D curve's end may stop and still be taken
/// to reach it: Offset Curve's default tolerance, within which its curve may be from the true one.
const SHORT_END: f64 = 0.01;

/// The shortest such gap (mm): an end nearer the edge than this, or past it, is left as it is.
const ON_EDGE: f64 = 1e-5;

/// `segs`, an open chain swept along `dir`, with each end that stops within [`SHORT_END`] of the
/// edge of `faces` lengthened along its own curve past that edge. The cut then reaches the edge as
/// one edge, not as the curve and a sliver of the line it is continued by. A line is left: its
/// continuation lengthens the line itself. So is an end whose own curve turns away before the edge.
fn reach_short_ends(body: &Body, faces: &[usize], mut segs: Vec<PathSeg>, dir: Vec3) -> Vec<PathSeg> {
    let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return segs };
    if solidcore_ops::curve_sweep::closes(a3(first.start()), a3(last.end())) {
        return segs;
    }
    if let Some(s) = segs.first_mut()
        && let Some(longer) = reaching(body, faces, s, true, dir)
    {
        *s = longer;
    }
    if let Some(s) = segs.last_mut()
        && let Some(longer) = reaching(body, faces, s, false, dir)
    {
        *s = longer;
    }
    segs
}

/// `s` lengthened at its start or its end until it is past the edge of `faces`, where that end
/// stops within [`SHORT_END`] of it. The length is added to first order only, so the longer curve
/// is taken only where its end has left the face still heading the same way, within 60°.
fn reaching(body: &Body, faces: &[usize], s: &PathSeg, at_start: bool, dir: Vec3) -> Option<PathSeg> {
    let ending = |s: &PathSeg| {
        let (p, t) = s.along(if at_start { 0.0 } else { 1.0 })?;
        Some((p, if at_start { -t } else { t }))
    };
    let (end, out) = ending(s)?;
    if !leaves(body, faces, end, out, end + out * SHORT_END, dir) {
        return None;
    }
    // Twice the longest gap, so the edge is passed, not only reached; less for a short span,
    // which can't be carried on that far.
    [2.0, 1.0].into_iter().find_map(|share| {
        let more = share * SHORT_END;
        let longer = if at_start { s.lengthened(more, 0.0) } else { s.lengthened(0.0, more) }?;
        let (past, heading) = ending(&longer)?;
        ((heading - out).len() < 1.0 && leaves(body, faces, end, out, past, dir)).then_some(longer)
    })
}

/// Whether a curve's end at `end`, heading `out`, lies over one of `faces` (as the sweep along
/// `dir` sees it) and `past`, a point a little further on, does not.
fn leaves(body: &Body, faces: &[usize], end: Vec3, out: Vec3, past: Vec3, dir: Vec3) -> bool {
    let reach = reach_of(body);
    let (lo, hi) = (a3(reach.min), a3(reach.max));
    // Where the line along the sweep through `p` meets the faces.
    let met = |p: Vec3| -> Vec<(usize, Vec3)> {
        let from = p - dir * solidcore_ops::curve_sweep::reach_past(lo, hi, a3(p));
        // (no answer leaves the end as it is)
        let hits = body.face_hits_by_ray(a3(from), a3(dir)).unwrap_or_default();
        hits.iter().filter(|h| faces.contains(&h.face)).map(|h| (h.face, v3(h.point))).collect()
    };
    let past = met(past);
    // A meeting near the one before it: along a sweep at 1° to a face, the least one cuts at, the
    // meeting moves 57 times the step.
    met(end + out * ON_EDGE).iter().any(|(f, p)| !past.iter().any(|(g, q)| g == f && (*p - *q).len() <= 100.0 * SHORT_END))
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

/// One 3D curve swept along its direction: a patch for each segment, unbounded along the sweep
/// where its surface is (a line's plane, an arc's cylinder) or over the curve's own span, and an
/// open curve's ends continued along their tangents past `reach`. Each patch's normal points to
/// the curve's left as the sweep sees it (the sweep crossed with the direction of travel).
fn wire_patches(w: &SweptCurve, reach: &Aabb3) -> Result<Vec<Patch>> {
    use solidcore_ops::curve_sweep as cs;
    let given = path_segs(w)?;
    let (Some(first), Some(last)) = (given.first(), given.last()) else { return Err(invalid("an empty 3D split curve")) };
    if !given.iter().all(|s| s.start().is_finite() && s.end().is_finite()) {
        return Err(invalid("3D split curves need finite segments"));
    }
    let dir = a3(w.along);
    let (lo, hi) = (a3(reach.min), a3(reach.max));
    let mut segs = given.clone();
    let (mut lead, mut tail) = (None, None);
    if !cs::closes(a3(first.start()), a3(last.end())) {
        let no_tangent = || invalid("a 3D split curve with no tangent at an end");
        // The directions of travel at the ends (an arc's turned by the sign of its angle).
        let (_, t0) = first.along(0.0).ok_or_else(no_tangent)?;
        let (_, t1) = last.along(1.0).ok_or_else(no_tangent)?;
        let (s0, s1) = (first.start(), last.end());
        // Each end runs on until it has passed the box across the sweep (the sheet holds only that
        // part of its run): further for a tangent steep to the sweep.
        let far = cs::reach_past(lo, hi, a3(s0)).max(cs::reach_past(lo, hi, a3(s1)));
        let steep = || invalid("an end of the 3D split curve runs along the split direction");
        let before = cs::run_on_across(a3(s0), a3(t0), dir, -far).map(v3).ok_or_else(steep)?;
        let after = cs::run_on_across(a3(s1), a3(t1), dir, far).map(v3).ok_or_else(steep)?;
        // An end line is lengthened; any other end gets a line added.
        match segs.first_mut() {
            Some(PathSeg::Line { a, .. }) => *a = before,
            _ => lead = Some((before, s0)),
        }
        match segs.last_mut() {
            Some(PathSeg::Line { b, .. }) => *b = after,
            _ => tail = Some((s1, after)),
        }
    }
    let mut out = Vec::new();
    let bezier = |ctrl: &[[f64; 4]], out: &mut Vec<Patch>| -> Result<()> {
        let [low, high] = cs::extruded_rows_within(ctrl, dir, lo, hi, w.span.unwrap_or(ALL))
            .ok_or_else(|| invalid("a piece of the 3D curve runs along the split direction"))?;
        let degree = ctrl.len().saturating_sub(1);
        let knots = |d: usize| std::iter::repeat_n(0.0, d + 1).chain(std::iter::repeat_n(1.0, d + 1)).collect::<Vec<f64>>();
        let surface = Surface::RationalSpline { u_knots: knots(1), v_knots: knots(degree), homogeneous: vec![low, high] };
        out.push(Patch { surface, domain: [[0.0, 1.0], [0.0, 1.0]], flip: false });
        Ok(())
    };
    let line = |a: Vec3, b: Vec3, out: &mut Vec<Patch>| -> Result<()> {
        if w.span.is_some() {
            // Leaning to the sweep, the strip over the span is no box of a plane's parameters.
            return bezier(&[[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]], out);
        }
        let s = cs::line_strip(a3(a), a3(b), dir).ok_or_else(|| invalid("a line of the 3D curve runs along the split direction"))?;
        // u along the sweep, v along the line: the normal sweep × line is the line's left.
        out.push(Patch { surface: Surface::Plane { origin: s.origin, u_axis: s.u, v_axis: s.v }, domain: [ALL, [0.0, s.length]], flip: false });
        Ok(())
    };
    if let Some((a, b)) = lead {
        line(a, b, &mut out)?;
    }
    for s in &segs {
        match *s {
            PathSeg::Line { a, b } => line(a, b, &mut out)?,
            PathSeg::Arc { a, center, axis, angle } => match cs::arc_strip(a3(a), a3(center), a3(axis), angle, dir) {
                // About an axis along the sweep: its cylinder, the left inside it or outside.
                Some(c) => {
                    let surface = Surface::Cylinder { frame: Frame { origin: c.origin, x_axis: c.x, y_axis: c.y }, radius: c.radius };
                    // Heights along the cylinder's own axis, which may run against the sweep.
                    let heights = w.span.map_or(ALL, |span| cs::span_on_axis(c.x, c.y, dir, span));
                    out.push(Patch { surface, domain: [c.angles, heights], flip: c.left_inside });
                }
                None => {
                    let pieces = cs::arc_beziers(a3(a), a3(center), a3(axis), angle)
                        .ok_or_else(|| invalid("a 3D split arc needs a radius and a turn of at most one revolution"))?;
                    for p in &pieces {
                        bezier(p, &mut out)?;
                    }
                }
            },
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => {
                let b = s.space_bezier().ok_or_else(|| invalid("a piece of the 3D split curve does not evaluate"))?;
                let ctrl: Vec<[f64; 4]> = b.ctrl().iter().map(|q| [q.x, q.y, q.z, q.w]).collect();
                bezier(&ctrl, &mut out)?;
            }
        }
    }
    if let Some((a, b)) = tail {
        line(a, b, &mut out)?;
    }
    Ok(out)
}

/// Most segments a sketch tool may hold.
pub(crate) const MAX_SEGMENTS: usize = 4096;

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib {what}"), e)
}

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// One piece of a tool: a record surface over `domain` (`±∞` where the tool runs on without
/// end), `flip` when the tool's positive side is against the surface's normal.
#[derive(Clone, Debug)]
struct Patch {
    surface: Surface,
    domain: [[f64; 2]; 2],
    flip: bool,
}

const ALL: [f64; 2] = [f64::NEG_INFINITY, f64::INFINITY];

impl Patch {
    fn frame(origin: Vec3, x: Vec3, y: Vec3) -> Frame {
        Frame { origin: a3(origin), x_axis: a3(x), y_axis: a3(y) }
    }

    /// The patch with every unbounded range closed where it has passed all of `reach`: the
    /// span of the box's corners in that parameter, which the surface is straight along (a
    /// plane's two, a cylinder's or a cone's height).
    fn bounded(&self, reach: &Aabb3) -> Result<Patch> {
        let corners: Vec<Vec3> = (0..8)
            .map(|k| {
                let pick = |bit: usize, lo: f64, hi: f64| if k & bit == 0 { lo } else { hi };
                Vec3::new(pick(1, reach.min.x, reach.max.x), pick(2, reach.min.y, reach.max.y), pick(4, reach.min.z, reach.max.z))
            })
            .collect();
        // The parameters of a corner along the surface's straight directions.
        let params = |c: Vec3| -> Option<[f64; 2]> {
            match &self.surface {
                Surface::Plane { origin, u_axis, v_axis } => {
                    let (du, dv, r) = (v3(*u_axis), v3(*v_axis), c - v3(*origin));
                    let (a, b, d) = (du.dot(du), du.dot(dv), dv.dot(dv));
                    let det = a * d - b * b;
                    (det.abs() > 0.0).then(|| [(d * du.dot(r) - b * dv.dot(r)) / det, (a * dv.dot(r) - b * du.dot(r)) / det])
                }
                Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } => {
                    let z = v3(frame.x_axis).cross(v3(frame.y_axis));
                    Some([0.0, (c - v3(frame.origin)).dot(z)])
                }
                _ => None,
            }
        };
        let mut domain = self.domain;
        for (k, range) in domain.iter_mut().enumerate() {
            if range.iter().all(|x| x.is_finite()) {
                continue;
            }
            let along: Option<Vec<f64>> = corners.iter().map(|c| params(*c).map(|p| p[k])).collect();
            let along = along.ok_or_else(|| invalid("not supported yet: a split tool unbounded on this surface"))?;
            let (lo, hi) = along.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
            let pad = (hi - lo) * 0.05 + 1.0;
            *range = [range[0].max(lo - pad), range[1].min(hi + pad)];
            if !(range[0] < range[1]) {
                // The tool ends before the body: an empty patch, which cuts nothing.
                *range = [range[0], range[0]];
            }
        }
        Ok(Patch { domain, ..self.clone() })
    }
}

/// A box past the body (by its own size), which every unbounded patch is cut to.
fn reach_of(body: &Body) -> Aabb3 {
    let b = body.outline_bounds();
    let pad = Vec3::new(1.0, 1.0, 1.0) * (b.diagonal() + 1.0);
    Aabb3 { min: b.min - pad, max: b.max + pad }
}

/// The tool as patches, one group for each field (a sketch tool: one for each curve); a face
/// tool continued as `against` says ([`face_form`]).
fn cutters(tool: &SplitTool, reach: &Aabb3, against: Against) -> Result<Vec<Vec<Patch>>> {
    cutters_reaching(tool, reach, against).map(|(groups, _)| groups)
}

/// [`cutters`], with how far a face tool's sides were continued (`None` for any other tool).
fn cutters_reaching(tool: &SplitTool, reach: &Aabb3, against: Against) -> Result<(Vec<Vec<Patch>>, Option<Continuation>)> {
    if let SplitTool::Face { body, face } = tool {
        let form = face_form(body, *face, against)?;
        return Ok((vec![form.pieces], Some(Continuation { sides: form.reach, why: form.why })));
    }
    let groups = match tool {
        SplitTool::Plane(p) => {
            let (x, y) = (p.x.normalized(), p.normal().cross(p.x).normalized());
            let (Some(x), Some(y)) = (x, y) else { return Err(invalid("a split plane with no normal")) };
            let surface = Surface::Plane { origin: a3(p.origin), u_axis: a3(x), v_axis: a3(y) };
            Ok(vec![vec![Patch { surface, domain: [ALL, ALL], flip: false }]])
        }
        SplitTool::Face { body, face } => Ok(vec![vec![face_patch(body, *face)?]]),
        SplitTool::Curves { plane, curves, along, one_curve } => {
            let sweep = sweep_of(plane, *along)?;
            if curves.iter().map(Vec::len).sum::<usize>() > MAX_SEGMENTS {
                return Err(invalid("too many split curves"));
            }
            curves.iter().enumerate().map(|(i, c)| curve_patches(plane, c, one_curve.get(i).map_or(&[], Vec::as_slice), sweep, reach)).collect()
        }
        SplitTool::Curves3d { wires } => {
            if wires.iter().map(|w| w.segs.len()).sum::<usize>() > MAX_SEGMENTS {
                return Err(invalid("too many split curves"));
            }
            wires.iter().map(|w| wire_patches(w, reach)).collect()
        }
    };
    groups.map(|g| (g, None))
}

/// What a face tool is continued into ([`face_form`]).
#[derive(Clone, Copy)]
pub(crate) enum Against<'a> {
    /// Not continued: the face's surface as it stands, for a question asked of the surface as
    /// it is (Mutual Trim's probes of a sheet of several surfaces, which is then cut as it is or
    /// as Surface Extend grows it), and for Split Body before its continued stage.
    AsItIs,
    /// Continued where a cut of the faces `faces` of `body` (every face where empty) would end
    /// inside them, or with `solid` inside the solid, or would part nothing, or with `apart` not
    /// part what that names ([`solidcore_ops::split::face_tool`]).
    Faces { body: &'a Body, faces: &'a [usize], solid: bool, apart: Option<&'a FarPoints> },
}

/// A face tool as a split takes it: the patches that cut faces, the one surface that slices a
/// solid, and how far each side of the face's box was continued (in the kernel's side order:
/// u low, u high, v low, v high).
struct FaceForm {
    pieces: Vec<Patch>,
    whole: Patch,
    reach: [Option<f64>; 4],
    /// Why a side that needed continuing couldn't be: the face is then taken as it reaches.
    why: Option<String>,
}

/// How a face tool was continued ([`cutters_reaching`]): how far past each side of its box,
/// and why it couldn't be where a side needed it.
#[derive(Clone)]
struct Continuation {
    sides: [Option<f64>; 4],
    why: Option<String>,
}

/// Face `face` of `sheet` as a tool cutting what `against` names: its surface over its own box
/// ([`face_patch`]: unbounded where the surface is), continued straight past each side of a
/// bounded box where a cut by it ends inside the target, until that side has left the target's
/// box (solidcore-ops' recipe on the kernel's one Ruled extension; nothing is computed here). A
/// side that needs continuing and can't be leaves the face as it reaches, with the reason kept
/// for the refusal of a cut that then stops short ([`stops_short`]): no case that went through
/// before continuing was asked is refused now. A face held by its definition is never continued
/// ([`not_past_definition`]).
fn face_form(sheet: &Body, face: usize, against: Against) -> Result<FaceForm> {
    let own = face_patch(sheet, face)?;
    let as_it_is = |own: Patch| FaceForm { pieces: vec![own.clone()], whole: own, reach: [None; 4], why: None };
    let Against::Faces { body, faces, solid, apart } = against else { return Ok(as_it_is(own)) };
    if own.domain.iter().flatten().any(|x| !x.is_finite()) {
        return Ok(as_it_is(own));
    }
    let form = body.ops_body_result("split", || invalid("a mesh body can't be cut by a face"))?;
    let (ops, order) = &*form;
    let tool = solidcore_ops::split::Tool { surface: own.surface.clone(), domain: own.domain };
    let Some(reached) = asked_face_tool(&tool, ops, order, faces, solid, apart)? else { return Ok(as_it_is(own)) };
    let reached = not_past_definition(sheet, face, reached);
    let patch = |t: solidcore_ops::split::Tool| Patch { surface: t.surface, domain: t.domain, flip: own.flip };
    match reached {
        solidcore_ops::split::Reached::AsItIs => Ok(as_it_is(own)),
        // As it reaches, as before continuing was asked: an operation that went through with it
        // still does, and one that stops short says why it wasn't continued ([`stops_short`]).
        solidcore_ops::split::Reached::Refused(why) => Ok(FaceForm { why: Some(not_continued(why)), ..as_it_is(own) }),
        solidcore_ops::split::Reached::Continued(f) => {
            let f = *f;
            let whole = patch(f.whole);
            Ok(FaceForm { pieces: f.pieces.into_iter().map(patch).collect(), whole, reach: f.reach, why: None })
        }
    }
}

/// Why face tool `tool` can't cut `body` (`solid`: a solid whose inside counts, as Split Body
/// asks): a side of its box ends inside the body and its surface can't be continued past it
/// ([`face_form`]), in words; `None` where it can, or for any other tool.
pub(crate) fn not_continued_into(tool: &SplitTool, body: &Body, solid: bool) -> Result<Option<String>> {
    let SplitTool::Face { body: sheet, face } = tool else { return Ok(None) };
    let own = face_patch(sheet, *face)?;
    if own.domain.iter().flatten().any(|x| !x.is_finite()) {
        return Ok(None);
    }
    let form = body.ops_body_result("split", || invalid("a mesh body can't be cut by a face"))?;
    let (ops, order) = &*form;
    let t = solidcore_ops::split::Tool { surface: own.surface, domain: own.domain };
    let Some(reached) = asked_face_tool(&t, ops, order, &[], solid, None)? else { return Ok(None) };
    match not_past_definition(sheet, *face, reached) {
        solidcore_ops::split::Reached::Refused(why) => Ok(Some(not_continued(why))),
        _ => Ok(None),
    }
}

/// `reached` for face `face` of `sheet`, but a face held by its definition (a round, a sweep, a
/// ball patch: [`held_by_definition`]) that needed continuing is refused for that instead: it is
/// cut by its certified net, which stands for the definition over the net's own box only, so
/// the net continued past it would put a bare B-spline in the definition's place. It cuts as it
/// reaches, as before continuing was asked.
fn not_past_definition(sheet: &Body, face: usize, reached: solidcore_ops::split::Reached) -> solidcore_ops::split::Reached {
    use solidcore_ops::split::{NotContinued, Reached};
    let held = sheet.record().faces.get(face).is_some_and(|f| held_by_definition(&f.surface));
    match reached {
        Reached::Continued(_) if held => Reached::Refused(NotContinued::HeldByDefinition),
        r => r,
    }
}

/// Whether a face on `surface` is held by its definition, its net a certified approximation of
/// it (a round, a sweep, a ball patch): such a face has no (u, v) of its own, and a split takes
/// its net ([`face_patch`]).
fn held_by_definition(surface: &Surface) -> bool {
    matches!(surface, Surface::Blend { .. } | Surface::Sweep { .. } | Surface::BallPatch { .. })
}

/// [`solidcore_ops::split::face_tool`], `None` where the question itself fails: the tool is then
/// taken as it reaches, as before continuing was asked, so a tool that cut needs no answer to
/// cut still (a cut that stops short is refused as stopping short). Cancelling is passed on.
fn asked_face_tool(
    tool: &solidcore_ops::split::Tool,
    ops: &solidcore_ops::Body,
    order: &solidcore_ops::Order,
    faces: &[usize],
    solid: bool,
    apart: Option<&FarPoints>,
) -> Result<Option<solidcore_ops::split::Reached>> {
    match solidcore_ops::split::face_tool(tool, ops, order, faces, solid, apart) {
        Ok(r) => Ok(Some(r)),
        Err(e) if crate::body::ops_stopped(&e) => Err(crate::body::ops_failure("the split tool face", e)),
        Err(_) => Ok(None),
    }
}

/// Why a side of a face tool can't be continued, in words.
pub(crate) fn not_continued(why: solidcore_ops::split::NotContinued) -> String {
    use solidcore_ops::split::NotContinued as N;
    let named = |d: Option<f64>, past: &str, none: &str| d.map_or_else(|| none.to_string(), |d| format!("{past} {d:.3} mm"));
    match why {
        N::ClosesToPoint => "the edge closes to a point there (a pole or an apex)".into(),
        N::RoundAxis => "the surface turns round an axis there".into(),
        N::Folds(d) => format!("continued straight on, it would fold back on itself {d:.3} mm past the edge, before it reaches across"),
        N::NotProvedRegular(d) => {
            format!("continued straight on, it can be proved not to fold back on itself only {d:.3} mm past the edge, short of reaching across")
        }
        N::WeightVanishes(d) => named(d, "its continuation keeps positive weights only up to", "its continuation's weights don't stay positive"),
        N::NotExact(d) => named(d, "its continuation can't be made exactly past", "its continuation can't be made exactly"),
        N::NoDirection(_) => "the surface has no direction across that edge at some point".into(),
        N::NoNet => "its surface has no exact form to continue".into(),
        N::HeldByDefinition => "it is a round, a sweep or a ball patch, whose surface is exact only within its own edges".into(),
    }
}

/// The surface of face `face` of `body`, over its surface's whole parameter box (unbounded
/// where the surface is), facing out of the body.
fn face_patch(body: &Body, face: usize) -> Result<Patch> {
    body.require_brep("a split tool")?;
    let record = body.record();
    let f = record.faces.get(face).ok_or_else(|| invalid(format!("the tool body has no face {face}")))?;
    let forward = body.face_forward(face);
    // The surface's own parameter box, unbounded where it is: of `surface` itself, not of its
    // NURBS form (SMLib's cylinder is held on one, parameterised otherwise). A label (a round's
    // definition, a ball patch) has no (u, v) of its own: its face's NURBS form is the surface,
    // over its knot box, as a round's face was before it kept its definition.
    let surface = if held_by_definition(&f.surface) { f.parameters() } else { &f.surface };
    let dom = ExactSurface::new(surface).map_err(|e| invalid(format!("the split tool's surface: {e}")))?.domain();
    let range = |k: usize| dom.range[k].map_or(ALL, |(a, b)| [a, b]);
    Ok(Patch { surface: surface.clone(), domain: [range(0), range(1)], flip: !forward })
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

/// Whether `t` carries on `s` as one smooth curve: free-form pieces of one degree with no corner
/// between them.
fn carries_on(s: &Seg2, t: &Seg2) -> bool {
    free_form_degree(s).is_some_and(|d| free_form_degree(t) == Some(d)) && cad_geom::numbered::continues_smoothly(s, t)
}

/// `segs` in runs that each cut as one curve: a segment joins the run before it where `one_curve`
/// says it is a span of the same curve and it [`carries_on`] smoothly. A closed chain starts
/// where a run starts, so no run wraps round its end (a chain that is all one run stays as it
/// is).
fn curve_runs(segs: &[Seg2], one_curve: &[bool], closed: bool) -> Vec<Vec<Seg2>> {
    let n = segs.len();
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

/// The free-form segments of `run`, spans of one curve, as the one B-spline they are (solidcore's
/// join, as a sheet sweeps them into one wall), swept as [`extruded`] sweeps a piece: one patch,
/// so the cut along it is one edge. A curve that may cross or touch itself is refused: it cuts
/// span by span, which cuts it where it crosses.
fn extruded_run(plane: &Plane, run: &[Seg2], sweep: Vec3, reach: &Aabb3) -> Result<Patch> {
    let mut pieces = Vec::new();
    let mut spans = Vec::new();
    for s in run {
        for (pts, w) in beziers(s)? {
            spans.push(pts.iter().zip(&w).map(|(p, wt)| HPoint { x: p.x * wt, y: p.y * wt, z: 0.0, w: *wt }).collect::<Vec<_>>());
            let points = pts.iter().zip(&w).map(|(p, wt)| [p.x, p.y, 0.0, *wt]).collect();
            pieces.push(Curve::Nurbs { degree: pts.len().saturating_sub(1), points, knots: Vec::new() });
        }
    }
    if cad_geom::bezier::chain_meets_itself(&spans, chain_closed(run)) {
        return Err(invalid("a split curve that meets itself cuts span by span"));
    }
    let not_one = || invalid("the spans of a split curve do not join as one curve");
    let Curve::Nurbs { points, knots, .. } = solidcore_ops::sweep::join_profile_pieces(&pieces).map_err(|_| not_one())? else {
        return Err(not_one());
    };
    let (pts, w): (Vec<Vec2>, Vec<f64>) = points.iter().map(|q| (Vec2::new(q[0], q[1]), q[3])).unzip();
    extruded(plane, &pts, &w, knots, sweep, reach)
}

/// One sketch curve swept along `sweep`: a patch for each segment (one for each run of spans
/// `one_curve` marks as one curve, [`curve_runs`]), unbounded along the sweep, and an open
/// curve's ends continued along their tangents past `reach`. Each patch's normal points to the
/// curve's left.
fn curve_patches(plane: &Plane, segs: &[Seg2], one_curve: &[bool], sweep: Vec3, reach: &Aabb3) -> Result<Vec<Patch>> {
    let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return Err(invalid("an empty split curve")) };
    let ok = |p: Vec2| p.x.is_finite() && p.y.is_finite();
    if !segs.iter().all(|s| ok(s.start()) && ok(s.end())) {
        return Err(invalid("split curves need finite segments"));
    }
    let closed = chain_closed(segs);
    let far = reach.diagonal() + (plane.origin - (reach.min + reach.max) * 0.5).len();
    let mut out = Vec::new();
    let line = |a: Vec2, b: Vec2, out: &mut Vec<Patch>| -> Result<()> {
        let (wa, wb) = (plane.to_world(a), plane.to_world(b));
        let d = wb - wa;
        let len = d.len();
        let d = d.normalized().ok_or_else(|| invalid("a zero-length split line"))?;
        // u along the sweep, v along the line: the normal sweep × line is the line's left.
        let surface = Surface::Plane { origin: a3(wa), u_axis: a3(sweep), v_axis: a3(d) };
        out.push(Patch { surface, domain: [ALL, [0.0, len]], flip: false });
        Ok(())
    };
    // An open curve runs on along its end tangents: an end line lengthened, else a line added.
    let mut segs = segs.to_vec();
    let (mut lead, mut tail) = (None, None);
    if !closed {
        let t0 = first.start_tangent().normalized().ok_or_else(|| invalid("a split curve with no tangent"))?;
        let t1 = last.end_tangent().normalized().ok_or_else(|| invalid("a split curve with no tangent"))?;
        let (s0, s1) = (first.start(), last.end());
        match segs.first_mut() {
            Some(Seg2::Line { a, .. }) => *a = s0 - t0 * far,
            _ => lead = Some((s0 - t0 * far, s0)),
        }
        match segs.last_mut() {
            Some(Seg2::Line { b, .. }) => *b = s1 + t1 * far,
            _ => tail = Some((s1, s1 + t1 * far)),
        }
    }
    if let Some((a, b)) = lead {
        line(a, b, &mut out)?;
    }
    let square = sweep.cross(plane.normal()).len() <= 1e-12;
    for run in curve_runs(&segs, one_curve, closed) {
        // (a run that meets itself, or does not join after all, cuts span by span)
        if run.len() > 1
            && let Ok(patch) = extruded_run(plane, &run, sweep, reach)
        {
            out.push(patch);
            continue;
        }
        for s in &run {
            match *s {
                Seg2::Line { a, b } => line(a, b, &mut out)?,
                Seg2::Arc { center, radius, start, sweep: turn } if square && radius.is_finite() && radius > 0.0 && turn.abs() <= TAU => {
                    // Angles about the sketch normal from the sketch's x; a counter-clockwise arc has
                    // its left inside, against the cylinder's outward normal.
                    let n = plane.normal().normalized().ok_or_else(|| invalid("a sketch plane with no normal"))?;
                    let surface = Surface::Cylinder { frame: Patch::frame(plane.to_world(center), plane.x, n.cross(plane.x)), radius };
                    let (lo, hi) = if turn >= 0.0 { (start, start + turn) } else { (start + turn, start) };
                    out.push(Patch { surface, domain: [[lo, hi], ALL], flip: turn > 0.0 });
                }
                ref s => {
                    for (pts, w) in beziers(s)? {
                        let degree = pts.len().saturating_sub(1);
                        let knots = std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect();
                        out.push(extruded(plane, &pts, &w, knots, sweep, reach)?);
                    }
                }
            }
        }
    }
    if let Some((a, b)) = tail {
        line(a, b, &mut out)?;
    }
    Ok(out)
}

/// A segment as rational Bézier pieces (control points and weights), exactly: an arc in pieces
/// of a quarter turn at most.
fn beziers(s: &Seg2) -> Result<Vec<(Vec<Vec2>, Vec<f64>)>> {
    Ok(match *s {
        Seg2::Line { a, b } => vec![(vec![a, b], vec![1.0; 2])],
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && sweep.is_finite() && sweep.abs() <= TAU && sweep != 0.0) {
                return Err(invalid("a split arc needs a positive radius and a turn of at most one revolution"));
            }
            let n = (sweep.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
            let h = sweep / (2 * n) as f64;
            let at = |t: f64| center + Vec2::new(t.det_cos(), t.det_sin()) * radius;
            (0..n)
                .map(|i| {
                    let t0 = start + 2.0 * h * i as f64;
                    let apex = center + Vec2::new((t0 + h).det_cos(), (t0 + h).det_sin()) * (radius / h.det_cos());
                    (vec![at(t0), apex, at(t0 + 2.0 * h)], vec![1.0, h.det_cos(), 1.0])
                })
                .collect()
        }
        Seg2::Cubic { p0, p1, p2, p3 } => vec![(vec![p0, p1, p2, p3], vec![1.0; 4])],
        Seg2::Conic { a, apex, b, w } => vec![(vec![a, apex, b], vec![1.0, w, 1.0])],
        Seg2::Bezier { n, p } => {
            let pts = p.get(..=usize::from(n)).ok_or_else(|| invalid("Bézier degree"))?.to_vec();
            let w = vec![1.0; pts.len()];
            vec![(pts, w)]
        }
    })
}

/// A rational B-spline curve in `plane` (a Bézier piece, or several joined, on `v_knots`) swept
/// along `sweep` across `reach`, exactly: a spline of degree one along the sweep (u) and the
/// curve's along the curve (v), so its normal is the curve's left.
fn extruded(plane: &Plane, pts: &[Vec2], w: &[f64], v_knots: Vec<f64>, sweep: Vec3, reach: &Aabb3) -> Result<Patch> {
    let n = plane.normal().normalized().ok_or_else(|| invalid("a sketch plane with no normal"))?;
    // The sweep heights that take the sketch plane through the whole box.
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..8 {
        let pick = |bit: usize, a: f64, b: f64| if k & bit == 0 { a } else { b };
        let c = Vec3::new(pick(1, reach.min.x, reach.max.x), pick(2, reach.min.y, reach.max.y), pick(4, reach.min.z, reach.max.z));
        let h = (c - plane.origin).dot(n) / sweep.dot(n);
        (lo, hi) = (lo.min(h), hi.max(h));
    }
    let (Some(&first), Some(&last)) = (v_knots.first(), v_knots.last()) else { return Err(invalid("a split curve with no knots")) };
    let homogeneous: Vec<Vec<[f64; 4]>> = [lo, hi]
        .iter()
        .map(|h| {
            pts.iter()
                .zip(w)
                .map(|(p, wt)| {
                    let q = plane.to_world(*p) + sweep * *h;
                    [q.x * wt, q.y * wt, q.z * wt, *wt]
                })
                .collect()
        })
        .collect();
    let surface = Surface::RationalSpline { u_knots: vec![0.0, 0.0, 1.0, 1.0], v_knots, homogeneous };
    Ok(Patch { surface, domain: [[0.0, 1.0], [first, last]], flip: false })
}

/// One patch ready to measure points against: its surface prepared once.
struct Measured {
    eval: ExactSurface,
    starts: Starts,
    domain: [[f64; 2]; 2],
    sign: f64,
}

impl Measured {
    fn new(p: &Patch) -> Result<Measured> {
        let eval = ExactSurface::new(&p.surface).map_err(|e| invalid(format!("the split tool's surface: {e}")))?;
        Ok(Measured { eval, starts: Starts::default(), domain: p.domain, sign: if p.flip { -1.0 } else { 1.0 } })
    }

    /// How far `p` is from the nearest point of the patch (its parameters kept in the patch's box,
    /// a periodic one taken round to it), and `p`'s offset along the patch's side there. A curve's
    /// wall is measured square to its `sweep`: on a wall leaning to the sweep, the point kept in
    /// the box is on the right end line but not at the height nearest `p`. Past a cone's tip the
    /// nearest point is on the ruling run on through the tip, where the surface's own normal is
    /// turned round: the side is the cone's own (`ends_at_tip`), or as the surface runs on.
    fn near(&self, p: Vec3, sweep: Option<Vec3>, ends_at_tip: bool) -> Option<(f64, f64)> {
        let uv = self.eval.project_with(&self.starts, p, None, f64::INFINITY)?;
        let period = self.eval.domain().period;
        let mut q = [0.0; 2];
        for k in 0..2 {
            let [lo, hi] = self.domain[k];
            let mut x = uv[k];
            if let Some(t) = period[k] {
                x = lo + (x - lo).rem_euclid(t);
                // Past the end of a strip: whichever end is nearer round the turn.
                if x > hi && x - hi > lo + t - x {
                    x -= t;
                }
            }
            q[k] = x.clamp(lo.min(hi), hi.max(lo));
        }
        let (at, mut su, mut sv) = self.eval.derivs(q[0], q[1])?;
        if let Some(height) = self.short_of_tip(q[1]).filter(|_| ends_at_tip) {
            (_, su, sv) = self.eval.derivs(q[0], height)?;
        }
        let n = su.cross(sv).normalized()?;
        let far = sweep.map_or_else(|| (p - at).len(), |s| solidcore_ops::measure::distance_to_line(a3(at), a3(s), a3(p)));
        Some((far, (p - at).dot(n) * self.sign))
    }

    /// Where height `v` of a cone is at its tip or past it: a height on the cone itself (its
    /// radius there is 1 mm), to read the normal at, which is one all along a ruling. `None`
    /// elsewhere, and on any other surface.
    fn short_of_tip(&self, v: f64) -> Option<f64> {
        // A radius no longer than this gives no normal (`normalized` refuses it).
        const AT_TIP: f64 = 1e-9;
        match self.eval.form() {
            Form::Cone { radius_at_origin, slope, .. } if slope != 0.0 && radius_at_origin + v * slope <= AT_TIP => {
                Some((1.0 - radius_at_origin) / slope)
            }
            _ => None,
        }
    }
}

/// The most two pieces of a curve may be apart where they join (sketch curves are chained within
/// it): walls whose distances from a point differ by no more can be one corner's.
const JOINT_GAP: f64 = 1e-6;

/// Which side of a tool a point is on, the tool's surfaces prepared once for many points.
pub(crate) struct ToolSide {
    patches: Vec<Measured>,
    /// The direction a curve's walls are swept along; `None` for a plane or a face.
    sweep: Option<Vec3>,
}

impl ToolSide {
    /// The side field of each of `groups`, the patches of `tool` ([`cutters`]).
    fn fields(tool: &SplitTool, groups: &[Vec<Patch>]) -> Result<Vec<ToolSide>> {
        groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let sweep = match tool {
                    SplitTool::Plane(_) | SplitTool::Face { .. } => None,
                    SplitTool::Curves { plane, along, .. } => Some(sweep_of(plane, *along)?),
                    SplitTool::Curves3d { wires } => wires.get(i).map(|w| w.along),
                };
                Ok(ToolSide { patches: g.iter().map(Measured::new).collect::<Result<_>>()?, sweep })
            })
            .collect()
    }

    /// The side field of `tool` (one field: a sketch tool with one curve), its patches reaching
    /// past `near`.
    pub(crate) fn of(tool: &SplitTool, near: &Body) -> Result<ToolSide> {
        ToolSide::against(tool, near, Against::Faces { body: near, faces: &[], solid: false, apart: None })
    }

    /// [`ToolSide::of`] with a face tool as it cuts `near` where it has to part `apart`
    /// ([`split_apart_if_crossed`]).
    pub(crate) fn of_apart(tool: &SplitTool, near: &Body, apart: &FarPoints) -> Result<ToolSide> {
        ToolSide::against(tool, near, Against::Faces { body: near, faces: &[], solid: false, apart: Some(apart) })
    }

    /// [`ToolSide::of`] with a face tool as it stands, never continued: for Mutual Trim's
    /// probes of a sheet of several surfaces, which asks of the face as it is.
    pub(crate) fn of_as_it_is(tool: &SplitTool, near: &Body) -> Result<ToolSide> {
        ToolSide::against(tool, near, Against::AsItIs)
    }

    fn against(tool: &SplitTool, near: &Body, against: Against) -> Result<ToolSide> {
        let mut fields = ToolSide::fields(tool, &cutters(tool, &reach_of(near), against)?)?;
        match (fields.pop(), fields.is_empty()) {
            (Some(field), true) => Ok(field),
            _ => Err(invalid("one tool at a time")),
        }
    }

    /// The side of `p`: its sign says which, zero on the tool (NaN where it can't be told): the
    /// offset from the nearest patch along its side. A cone ends at its tip, as it cuts
    /// ([`smlib_tools`]), so a point past the tip is outside it (#38589).
    ///
    /// Past a corner of a curve the walls meeting there are equally near, and their offsets can
    /// have opposite signs: the largest one is right. All walls run along one sweep, so seen along
    /// it they leave the corner as rays, and a point nearest the corner is 90° to 180° from each.
    /// Its offset from a ray is its distance times the sine of that angle, so the largest is from
    /// the ray it is turned least from. No other ray lies between them, so the point is on the side
    /// of that ray it seems to be on; from a ray turned further, another ray can lie between. That
    /// holds for convex and reflex corners, for any number of walls and, by the tangents there, for
    /// curved ones (but not at a cusp, where two walls leave along one ray and their offsets are
    /// opposite and equal, which tells nothing). It would not for faces meeting at a corner in
    /// space, which no tool has: the pieces of a continued face join smoothly, with one normal at a
    /// join.
    pub(crate) fn at(&self, p: Vec3) -> f64 {
        let near: Vec<(f64, f64)> = self.patches.iter().filter_map(|m| m.near(p, self.sweep, true)).collect();
        let least = near.iter().fold(f64::INFINITY, |d, (far, _)| d.min(*far));
        // The joint's gap, and rounding.
        let tied = least + JOINT_GAP + least * 1e-12;
        near.iter().filter(|(far, _)| *far <= tied).map(|(_, side)| *side).reduce(|a, b| if b.abs() > a.abs() { b } else { a }).unwrap_or(f64::NAN)
    }

    /// The side of `p` that names a piece of Split Face: the offset from the first of the patches
    /// nearest `p`, a corner's walls not weighed against each other as [`ToolSide::at`] does. A
    /// saved design finds a split's pieces again by these names, so they stay what they were made
    /// with: past a sharp corner the name can be the other side's, but always the same one. For the
    /// same reason a point past a cone's tip is on the side of the cone run on through it.
    fn naming(&self, p: Vec3) -> f64 {
        self.patches.iter().filter_map(|m| m.near(p, None, false)).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(f64::NAN, |(_, side)| side)
    }

    /// Whether `p` lies on one of the tool's patches, within `tol` (not where it can't be told).
    pub(crate) fn holds(&self, p: Vec3, tol: f64) -> bool {
        self.patches.iter().filter_map(|m| m.near(p, None, true)).any(|(d, _)| d <= tol)
    }
}

/// Whether a sketch curve's chain of segments closes on itself (its end on its start).
fn chain_closed(segs: &[Seg2]) -> bool {
    match (segs.first(), segs.last()) {
        (Some(first), Some(last)) => (first.start() - last.end()).len() <= 1e-9 * (1.0 + first.start().len()),
        _ => false,
    }
}

pub use solidcraft_kernel_api::picks::{FieldKind, PieceSides};

/// The heights a closed 3D curve's sheet spans about it ([`SweptCurve::span`]).
struct Span {
    points: Vec<[f64; 3]>,
    along: [f64; 3],
    heights: [f64; 2],
}

impl Span {
    fn of(w: &SweptCurve, size: f64) -> Option<Span> {
        let heights = w.span?;
        let points = chain_points(&path_segs(w).ok()?, (size * 1e-3).max(1e-6));
        Some(Span { points: points.into_iter().map(a3).collect(), along: a3(w.along), heights })
    }

    /// Whether `p` is above or below the sheet.
    fn passed_by(&self, p: Vec3) -> bool {
        solidcore_ops::curve_sweep::past_span(&self.points, self.along, self.heights, a3(p))
    }
}

/// Which side of each field of `tool` each of the faces `faces` of `split` (a body `tool` split
/// with [`split_faces`]) lies on: the tool's field ([`ToolSide::naming`]) at a point inside the
/// face, on its surface and inside its trims (SMLib's `CalculateAnInternalPoint`). Each piece of a
/// split face lies wholly on one side of every field, so one point says which; a face that lies on
/// a field says nothing, and nor does any piece about a closed 3D curve that turns no one way about
/// its sweep.
///
/// With them the edges between those faces and the others that lie along the tool
/// ([`edges_along`]).
pub fn split_piece_sides(split: &Body, faces: &[usize], tool: &SplitTool) -> Result<PieceSides> {
    let fields = ToolSide::fields(tool, &cutters(tool, &reach_of(split), Against::Faces { body: split, faces, solid: false, apart: None })?)?;
    // Each patch's positive side is a sketch curve's left: inside a counter-clockwise loop,
    // outside a clockwise one.
    // `None`: which side is which cannot be told for any piece.
    let kinds: Vec<(FieldKind, Option<bool>)> = match tool {
        SplitTool::Plane(_) => vec![(FieldKind::Plane, Some(true))],
        SplitTool::Face { .. } => vec![(FieldKind::Face, Some(true))],
        SplitTool::Curves { curves, .. } => curves
            .iter()
            .map(|c| {
                if chain_closed(c) {
                    (FieldKind::Loop, Some(solidcore_record::Loop2 { segs: c.clone() }.is_ccw()))
                } else {
                    (FieldKind::Curve, Some(true))
                }
            })
            .collect(),
        // A closed 3D curve's left is inside where it turns counter-clockwise about its sweep;
        // where it turns no one way (its view along the sweep crosses itself, or encloses
        // nothing) no piece is called inside. Sampled to a thousandth of its length, whatever
        // its size, so a small loop is still seen to turn.
        SplitTool::Curves3d { wires } => wires
            .iter()
            .map(|w| {
                // A curve that does not convert has no points (its patches refuse it).
                let segs = path_segs(w).unwrap_or_default();
                let length: f64 = segs.iter().filter_map(PathSeg::length).sum();
                let tol = (length * 1e-3).max(1e-9);
                let pts: Vec<[f64; 3]> = chain_points(&segs, tol).into_iter().map(a3).collect();
                match (pts.first(), pts.last()) {
                    (Some(a), Some(b)) if solidcore_ops::curve_sweep::closes(*a, *b) => {
                        (FieldKind::Loop, solidcore_ops::curve_sweep::loop_turn(&pts, a3(w.along)))
                    }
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
                    let side = field.naming(p?);
                    (side.is_finite() && side.abs() > tol).then_some((side > 0.0) == ahead)
                })
                .collect()
        })
        .collect();
    let along = edges_along(split, faces, &fields, tol);
    Ok(PieceSides { fields: kinds.into_iter().map(|(k, _)| k).collect(), sides, along })
}

/// The edges of `split` between one of `faces` and a face that is none of them that lie along one
/// of the tool's `fields`, within `tol` at their ends and three points inside: a tool that runs
/// along an edge the body already had cuts nothing there, so no new edge says that it did.
fn edges_along(split: &Body, faces: &[usize], fields: &[ToolSide], tol: f64) -> Vec<usize> {
    let asked: std::collections::BTreeSet<usize> = faces.iter().copied().collect();
    let topology = split.topology();
    (0..topology.edge_count())
        .filter(|&e| {
            let between = topology.edge_faces(e);
            let &[a, b] = between.as_slice() else { return false };
            if asked.contains(&a) == asked.contains(&b) {
                return false;
            }
            let Some(c) = split.edge_curve(e) else { return false };
            let [t0, t1] = c.interval();
            let on = |field: &ToolSide| (0..=4).all(|k| c.point(t0 + (t1 - t0) * f64::from(k) / 4.0).is_some_and(|p| field.holds(p, tol)));
            fields.iter().any(on)
        })
        .collect()
}

/// A point inside each face of `body` (in its face order), on its surface and inside its trims
/// (SMLib's `CalculateAnInternalPoint`); `None` for a face SMLib numbers outside the record.
pub(crate) fn inner_points(body: &Body) -> Result<Vec<Option<Vec3>>> {
    let (sm, order) = crate::native::smlib_body_ordered(body)?;
    let order = order.ok_or_else(|| KernelError::Failed("SMLib numbers the body's faces differently from its record".into()))?;
    let points = sm.face_points().map_err(|e| crate::smlib_error("SMLib: a point inside each face", e))?;
    let mut out = vec![None; body.face_count()];
    for (i, p) in points.iter().enumerate() {
        let face = if order.faces.is_empty() { i } else { order.faces.get(i).copied().unwrap_or(usize::MAX) };
        if let Some(slot) = out.get_mut(face) {
            *slot = Some(Vec3::new(p[0], p[1], p[2]));
        }
    }
    Ok(out)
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
/// before the cut parts its faces only where it lies on the tool ([`touch_of`]): a short join
/// beside the cut, or ending on it, is near the tool on a large body without being cut.
pub(crate) fn regions(split: &Body, tool: &SplitTool) -> Result<(Vec<usize>, usize)> {
    let fields = ToolSide::fields(tool, &cutters(tool, &reach_of(split), Against::Faces { body: split, faces: &[], solid: false, apart: None })?)?;
    let near = (split.size() * 2e-3).max(1e-4);
    let touch = crate::surface_trim::touch_of(split);
    let along = |e: &brep::Edge, tol: f64| -> bool {
        let Ok(c) = ExactCurve::read(e.parameters()) else { return false };
        let [t0, t1] = e.interval;
        let at: Vec<Vec3> = [0.25, 0.5, 0.75].iter().filter_map(|s| c.point(t0 + (t1 - t0) * s)).collect();
        at.len() == 3 && fields.iter().any(|g| at.iter().all(|p| g.at(*p).abs() <= tol))
    };
    let history = split.history();
    regions_where(split, |k, e| {
        // Without a history no edge can be told from the cut's.
        let had = history.and_then(|h| h.edges.get(k)).is_some_and(|p| p.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { .. })));
        Ok(along(e, if had { touch } else { near }))
    })
}

/// The regions of a body: for each face (in face order), the region it lies in, and how many
/// there are. Faces are in one region when they meet at an edge `parts` (given the edge's index
/// and the edge) does not say parts them.
pub(crate) fn regions_where(split: &Body, mut parts: impl FnMut(usize, &brep::Edge) -> Result<bool>) -> Result<(Vec<usize>, usize)> {
    let record = split.record();
    let n = record.faces.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&p) = parent.get(i).filter(|p| **p != i) {
            i = p;
        }
        i
    }
    for (k, e) in record.edges.iter().enumerate() {
        if parts(k, e)? {
            continue;
        }
        let faces: Vec<usize> = e.uses.iter().map(|u| u.face as usize).collect();
        for pair in faces.windows(2) {
            let (a, b) = (root(&mut parent, pair[0]), root(&mut parent, pair[1]));
            if let Some(slot) = parent.get_mut(a.max(b)) {
                *slot = a.min(b);
            }
        }
    }
    let mut ids = std::collections::BTreeMap::new();
    let region: Vec<usize> = (0..n)
        .map(|i| {
            let r = root(&mut parent, i);
            let next = ids.len();
            *ids.entry(r).or_insert(next)
        })
        .collect();
    Ok((region, ids.len()))
}

/// SMLib's surfaces of the tool's patches, in the tool's order, each reaching past `reach`.
fn smlib_tools(groups: &[Vec<Patch>], reach: &Aabb3) -> Result<Vec<solidcraft_smlib::ssi::Surface>> {
    let mut out = Vec::new();
    for p in groups.iter().flatten() {
        let b = p.bounded(reach)?;
        if b.domain.iter().any(|r| !(r[0] < r[1])) {
            continue;
        }
        out.push(solidcraft_smlib::ssi::Surface::from_record(&b.surface, b.domain).map_err(|e| failed("split tool", e))?);
    }
    Ok(out)
}

/// A result checked by SMLib and brought back with its history over `[body]`.
pub(crate) fn brought_back(name: &str, body: &Body, ob: &solidcraft_smlib::history::Order, r: &solidcraft_smlib::Brep) -> Result<(Body, History)> {
    let check = r.check(solidcraft_smlib::CheckLevel::All).map_err(|e| failed(name, e))?;
    if !check.is_valid() {
        return Err(failed(name, format!("SMLib's check refuses the result: {check}")));
    }
    let (out, or) = crate::native::body_from_smlib_ordered(r)?;
    let or = or.ok_or_else(|| failed(name, "the result's record is numbered unlike SMLib's body"))?;
    let h = r.history().map_err(|e| failed(name, e))?.history(std::slice::from_ref(ob), &or).map_err(|e| failed(name, e))?;
    let out = out.with_color(body.color()).with_split_lines(body.split_lines().cloned());
    Ok((out, h))
}

/// `body` in SMLib, tagged as operand 0, with its record's order.
pub(crate) fn tagged(name: &str, body: &Body) -> Result<(solidcraft_smlib::Brep, solidcraft_smlib::history::Order)> {
    let (sb, ob) = crate::native::smlib_operand_ordered(body)?;
    let ob = ob.ok_or_else(|| failed(name, "SMLib numbers the body's faces unlike its record"))?;
    Ok((sb.tagged(0).map_err(|e| failed(name, e))?, ob))
}

/// [`split_faces_with_map`] without the map.
pub fn split_faces(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Body> {
    split_faces_with_map(body, faces, tool).map(|(b, _)| b)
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
        return Err(invalid(format!("the tool does not cross face {missed}")));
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

/// Split where the tool meets the listed faces (missing some is fine; stopping inside them
/// without cutting any through is an error), with the body face each face of the result came
/// from: `None` where the tool misses every listed face; every other failure is an error.
pub(crate) fn split_if_crossed(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Option<(Body, Vec<usize>)>> {
    split_or_none(body, faces, tool, Continued::Where(None)).map(|s| s.map(|(b, map, _)| (b, map)))
}

/// [`split_if_crossed`] with a face tool as it stands, never continued: for a question asked of
/// the face as it is (Mutual Trim's probes of a sheet of several surfaces).
pub(crate) fn split_if_crossed_as_it_is(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Option<(Body, Vec<usize>)>> {
    split_or_none(body, faces, tool, Continued::AsItIs).map(|s| s.map(|(b, map, _)| (b, map)))
}

/// [`split_if_crossed`], with for each listed face how many faces it became besides itself (0:
/// the tool missed it).
pub(crate) fn split_counted_if_crossed(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Option<(Body, Vec<usize>, Vec<usize>)>> {
    split_or_none(body, faces, tool, Continued::Where(None))
}

/// [`split_counted_if_crossed`] with a face tool that has to part `apart`: a side on the rim is
/// continued too where the tool as it is doesn't ([`solidcore_ops::split::face_tool`]).
pub(crate) fn split_apart_if_crossed(
    body: &Body,
    faces: &[usize],
    tool: &SplitTool,
    apart: &FarPoints,
) -> Result<Option<(Body, Vec<usize>, Vec<usize>)>> {
    split_or_none(body, faces, tool, Continued::Where(Some(apart)))
}

/// [`split_if_crossed`] of faces that are a part of `whole`'s faces `whole_faces`, just as
/// [`split_apart_if_crossed`] cuts those: a face tool reaches as far and is continued as there, so
/// the lines on `body` are the ones that split makes. A tool that ends inside the faces of `body`
/// parts nothing of it: `None`, as where it misses them.
pub(crate) fn split_as_within(
    body: &Body,
    faces: &[usize],
    tool: &SplitTool,
    (whole, whole_faces, apart): (&Body, &[usize], &FarPoints),
) -> Result<Option<(Body, Vec<usize>)>> {
    match split_or_none(body, faces, tool, Continued::AsInto { other: whole, cut: whole_faces, apart }) {
        Ok(split) => Ok(split.map(|(b, map, _)| (b, map))),
        Err(KernelError::Invalid(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// How a split takes a face tool ([`split_or_none`]).
#[derive(Clone, Copy)]
enum Continued<'a> {
    /// As it stands.
    AsItIs,
    /// Continued where it has to be ([`Against::Faces`], with what it has to part).
    Where(Option<&'a FarPoints>),
    /// Continued as to cut the faces `cut` of the body `other`, with what it has to part there.
    AsInto { other: &'a Body, cut: &'a [usize], apart: &'a FarPoints },
}

/// The split, the body face each result face came from, and for each listed face how many faces
/// it became besides itself.
fn split(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    split_or_none(body, faces, tool, Continued::Where(None))?.ok_or_else(misses_the_faces)
}

/// The refusal of a tool that misses every listed face. A caller that goes on where the tool
/// misses asks [`split_if_crossed`] or [`split_counted_if_crossed`] and reads their `None`,
/// never these words (#32938).
pub(crate) fn misses_the_faces() -> KernelError {
    invalid("the tool does not cross the selected faces")
}

/// [`split`], `None` where the tool misses every listed face; a face tool continued where its cut
/// would end inside the listed faces, or as it stands, as `continued` says ([`face_form`]).
///
/// Spans of one sketch curve are joined into one edge ([`curve_runs`]) only where every listed
/// face is flat; a curved face is cut span by span. Where the check refuses the joined cut, it
/// is made span by span instead, if that one builds.
fn split_or_none(body: &Body, faces: &[usize], tool: &SplitTool, continued: Continued) -> Result<Option<(Body, Vec<usize>, Vec<usize>)>> {
    let SplitTool::Curves { plane, curves, along, one_curve } = tool else { return split_as_given(body, faces, tool, continued) };
    if !one_curve.iter().flatten().any(|one| *one) {
        return split_as_given(body, faces, tool, continued);
    }
    let spans = SplitTool::Curves { plane: *plane, curves: curves.clone(), along: *along, one_curve: Vec::new() };
    if !faces.iter().all(|f| body.planar_face(*f).is_some()) {
        return split_as_given(body, faces, &spans, continued);
    }
    let joined = split_as_given(body, faces, tool, continued);
    let refused = matches!(&joined, Err(e) if crate::validation::is_result_only_check_refusal(e));
    if !refused {
        return joined;
    }
    match split_as_given(body, faces, &spans, continued) {
        Ok(made) => Ok(made),
        Err(stopped @ KernelError::Stopped(_)) => Err(stopped),
        Err(_) => joined,
    }
}

/// [`split_or_none`] with the tool as it is given.
fn split_as_given(body: &Body, faces: &[usize], tool: &SplitTool, continued: Continued) -> Result<Option<(Body, Vec<usize>, Vec<usize>)>> {
    const NAME: &str = "split face";
    body.require_brep(NAME)?;
    let total = body.face_count();
    if faces.is_empty() || faces.iter().any(|f| *f >= total) {
        return Err(invalid("no such face"));
    }
    if faces.iter().enumerate().any(|(i, f)| faces.get(..i).is_some_and(|before| before.contains(f))) {
        return Err(invalid("a face is listed twice"));
    }
    let reach = match continued {
        Continued::AsInto { other, .. } => reach_of(other),
        Continued::AsItIs | Continued::Where(_) => reach_of(body),
    };
    let against = match continued {
        Continued::AsItIs => Against::AsItIs,
        Continued::Where(apart) => Against::Faces { body, faces, solid: false, apart },
        Continued::AsInto { other, cut, apart } => Against::Faces { body: other, faces: cut, solid: false, apart: Some(apart) },
    };
    let (groups, continued) = cutters_reaching(tool, &reach, against)?;
    let tools = smlib_tools(&groups, &reach)?;
    if tools.is_empty() {
        return Ok(None);
    }
    guard(NAME, || {
        let (sb, ob) = tagged(NAME, body)?;
        let at: Vec<usize> = faces
            .iter()
            .map(|f| if ob.faces.is_empty() { Some(*f) } else { ob.faces.iter().position(|c| c == f) })
            .collect::<Option<_>>()
            .ok_or_else(|| failed(NAME, "a listed face is not in SMLib's body"))?;
        let refs: Vec<&solidcraft_smlib::ssi::Surface> = tools.iter().collect();
        let Some((r, made)) = sb
            .split_faces(&at, &refs)
            .map_err(|e| if matches!(e, solidcraft_smlib::Error::ToolStopsShort) { stops_short(tool, continued.clone()) } else { failed(NAME, e) })?
        else {
            return Ok(None);
        };
        let (out, h) = brought_back(NAME, body, &ob, &r)?;
        let map = h
            .faces
            .iter()
            .map(|f| f.origins.iter().find_map(|o| if let FaceOrigin::Face { face, .. } = o { Some(*face) } else { None }))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| failed(NAME, "a face of the result comes from no face of the body"))?;
        let out = with_split_boundary(out, body, &h)?.with_checked_history(Some(h), &record::counts(&[body]));
        Ok(Some((out, map, made)))
    })
}

/// The refusal for a tool that runs into the faces and ends inside them, so it cuts nothing off.
/// An open sketch curve is taken past its ends, so extending it is no help. A face tool is its
/// surface continued past the sides of its box where its cut ends inside ([`face_form`];
/// `continued`: how far each side was), so a face tool still stopping short says how far it was
/// continued; one continued nowhere ends where its surface does (a cone at its apex).
fn stops_short(tool: &SplitTool, continued: Option<Continuation>) -> KernelError {
    let why = continued.as_ref().and_then(|c| c.why.clone());
    let far = continued.iter().flat_map(|c| c.sides).flatten().fold(None, |m: Option<f64>, d| Some(m.map_or(d, |m| m.max(d))));
    invalid(match (tool, why, far) {
        (SplitTool::Face { .. }, Some(why), _) => {
            format!("the tool face ends inside the surface, and its surface can't be continued past that edge: {why}")
        }
        (SplitTool::Face { .. }, None, Some(d)) => {
            format!("the tool face doesn't reach across the surface: continued {d:.3} mm past its edge along its surface, it still ends inside it")
        }
        (SplitTool::Face { .. }, None, None) => "the tool face's surface ends inside the surface".into(),
        (SplitTool::Curves { .. }, ..) => "the sketch curves don't reach across the surface, even extended".into(),
        (SplitTool::Curves3d { .. }, ..) => "the 3D curves don't reach across the surface, even extended".into(),
        (SplitTool::Plane(_), ..) => "the plane doesn't reach across the surface".into(),
    })
}

/// `split` (a split of `body`'s faces, `h` its history over `[body]`) with the lines its faces
/// were split along kept: `body`'s and the split's new edges, remembered so that export and later
/// rebuilds keep the pieces apart (an authored boundary, never merged back). The same for the
/// split solidcore makes and for one another kernel made of a body it holds, read through the
/// body's edge curves, so the held one reads no record.
///
/// # Errors
/// An edge of the split has no curve.
pub(crate) fn with_split_boundary(split: Body, body: &Body, h: &History) -> Result<Body> {
    let mut lines: Vec<Vec<Vec3>> = body.split_lines().map(|l| l.to_vec()).unwrap_or_default();
    lines.extend(new_lines(&split, h)?);
    let mut split = split.with_split_lines(Some(std::sync::Arc::new(lines)));
    split.regularization_protected = true;
    Ok(split)
}

/// The edges of `split` that no edge of the body was before (its split lines), as polylines
/// through their exact points.
fn new_lines(split: &Body, h: &History) -> Result<Vec<Vec<Vec3>>> {
    let mut out = Vec::new();
    for (e, prov) in h.edges.iter().enumerate() {
        if prov.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { .. })) {
            continue;
        }
        let c = split.edge_curve(e).ok_or_else(|| failed("split face", format!("edge {e} has no curve")))?;
        let n = if matches!(c.kind(), crate::EdgeCurveKind::Line) { 1 } else { 64 };
        let [t0, t1] = c.interval();
        let pts: Option<Vec<Vec3>> = (0..=n).map(|k| c.point(t0 + (t1 - t0) * k as f64 / n as f64)).collect();
        if let Some(pts) = pts.filter(|p| p.iter().all(|q| q.is_finite())) {
            out.push(pts);
        }
    }
    Ok(out)
}

/// Split a body into the parts on either side of a tool: a plane, another face's surface
/// (extended; a face of a surface body joined tangentially to others: their smooth sheet as it
/// is, and where that does not cut the body into closed solids, the whole sheet as it is), or
/// one sketch line swept along its direction. Every part is closed with the piece of the
/// tool's surface inside the body; parts on the tool's back come first, each side's in
/// face order. A body the tool misses comes back whole, and so does one it only nicks.
///
/// A face tool goes in stages, given geometry before made geometry: its surface as it reaches
/// by itself; its smooth sheet as it is; the whole sheet as it is (#17250); and where none of
/// those cuts the body into closed solids, a face alone that lies a hair off the body's own edges
/// put onto them ([`split_fitted`], #41734), and then a face alone on its surface continued
/// straight past the sides of its box that end inside the body ([`split_continued`], #15508). A
/// face of a sheet of several surfaces (smooth, or across a crease) is neither moved nor
/// continued. Where the last stages are not tried, or do not cut the body, the result is what the
/// earlier stages gave: the body whole where they left it whole, or the error of the cut by
/// the face as it reaches where that failed ([`continued_or`]); [`split_body_not_continued`]
/// says why a face alone wasn't continued. Stopped work is passed on as stopped. Each part's
/// history is over `[body]`: its faces the body's (or pieces of them), the section new.
pub fn split_body(body: &Body, tool: &SplitTool) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "split_body");
    body.require_brep(SPLIT_BODY)?;
    let SplitTool::Face { body: sheet, face } = tool else { return split_by(body, tool) };
    let smooth = smooth_sheet(sheet, *face)?;
    let parts = if smooth.len() > 1 {
        split_by_sheet(body, sheet, *face, &smooth)?
    } else {
        match split_by(body, tool) {
            Ok(p) if closed_solids(&p).unwrap_or(false) => p,
            Ok(p) if sheet.is_surface() => match split_by_sheet(body, sheet, *face, &smooth) {
                Ok(sheet_parts) if closed_solids(&sheet_parts).unwrap_or(false) => sheet_parts,
                _ => p,
            },
            Err(e) if sheet.is_surface() => match split_by_sheet(body, sheet, *face, &smooth) {
                Ok(sheet_parts) if closed_solids(&sheet_parts).unwrap_or(false) => sheet_parts,
                _ => return continued_or(body, sheet, *face, e),
            },
            Ok(p) => p,
            Err(e) => return continued_or(body, sheet, *face, e),
        }
    };
    // The picked face and its smooth neighbours are the tool where they cut the body into closed
    // solids. Where they do not (they end inside it, or miss it), the whole sheet the face
    // belongs to is, across any crease between its faces (#17250): a loft between two spline
    // curves meets itself at creases under a degree, and its picked face alone stops short.
    let whole = whole_sheet(sheet, *face)?;
    let parts = if whole.len() == smooth.len() || closed_solids(&parts)? { parts } else { split_by_sheet(body, sheet, *face, &whole)? };
    // Then the face alone put onto the body's own edges, where it lies a hair off them (#41734):
    // before it is continued, as a tool that ends on the body's edges needs no more of itself.
    // The last stage: the face alone on its surface, continued straight past the sides of its
    // box that end inside the body. A sheet of several surfaces (across a crease too) is not
    // continued here. Where the surface can't be continued, the body comes back whole as
    // before, so callers that go on from a whole body still do; the Split Body command asks
    // why ([`split_body_not_continued`]).
    if whole.len() > 1 || closed_solids(&parts)? {
        return Ok(parts);
    }
    if let Some(fitted) = split_fitted(body, sheet, *face)? {
        return Ok(fitted);
    }
    match split_continued(body, sheet, *face) {
        Ok(Some(continued)) if closed_solids(&continued)? => Ok(continued),
        Ok(_) | Err(KernelError::Invalid(_)) => Ok(parts),
        Err(e) => Err(e),
    }
}

/// The most a face tool is moved to put it onto the body it was made on ([`split_fitted`]), mm,
/// however far off their curves its edges say they lie.
const FITTED_AT_MOST: f64 = 1e-3;

/// [`split_body`]'s stage before the last, where the tool as given left the body whole or failed:
/// `body` sliced by face `face` of `sheet` as one surface, put onto the body where it lies a hair
/// off it ([`solidcore_ops::split::fitted_tool`], #41734). A surface made through a body's own edges is
/// fitted to them, so its side swings to both sides of the body's edge by more than a cut takes
/// for touching; and one that carries on a wall passes the wall a little beside their common edge.
/// Either way the cut finds no way through. The tool moves by no more at each step than its own
/// edges say they lie off their curves, [`FITTED_AT_MOST`] at most. `None` where the tool already
/// lies on the body, or does not cut it into closed solids so either: the last stage is then
/// tried, as before. Stopped work is passed on as stopped.
fn split_fitted(body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
    let parts = fitted_parts(body, sheet, face);
    match parts {
        // a part turned inside out has no volume, or one below 0
        Ok(Some(parts)) if closed_solids(&parts)? && have_volume(&parts)? => Ok(Some(parts)),
        Err(stopped @ KernelError::Stopped(_)) => Err(stopped),
        _ => Ok(None),
    }
}

/// Whether every one of `parts` has a volume above 0; one that can't be measured has none. Stopped
/// work is passed on as stopped.
fn have_volume(parts: &[Body]) -> Result<bool> {
    for p in parts {
        match p.measured_volume() {
            Ok(v) if v > 0.0 => {}
            Err(stopped @ KernelError::Stopped(_)) => return Err(stopped),
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// The parts [`split_fitted`] asks for, closed or not; `None` where nothing of the tool moves, and
/// for a face held by its definition ([`held_by_definition`]), whose net is not its own to move.
fn fitted_parts(body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
    let r = sheet.record();
    let own = face_patch(sheet, face)?;
    if r.faces.get(face).is_none_or(|f| held_by_definition(&f.surface)) || own.domain.iter().flatten().any(|x| !x.is_finite()) {
        return Ok(None);
    }
    let stated = r.edges.iter().filter(|e| e.uses.iter().any(|u| u.face as usize == face)).map(|e| e.tolerance).fold(r.tolerance, f64::max);
    let form = body.ops_body_result("split", || invalid("a mesh body can't be cut by a face"))?;
    let tool = solidcore_ops::split::Tool { surface: own.surface, domain: own.domain };
    let fitted =
        solidcore_ops::split::fitted_tool(&tool, &form.0, stated.min(FITTED_AT_MOST)).map_err(|e| crate::body::ops_failure(SPLIT_BODY, e))?;
    let Some(fitted) = fitted else { return Ok(None) };
    let tool = Patch { surface: fitted.surface, domain: fitted.domain, flip: own.flip };
    let Some(surface) = smlib_tools(&[vec![tool]], &reach_of(body))?.pop() else { return Ok(None) };
    sliced(body, own.flip, |sb| sb.split_body(&surface)).map(Some)
}

/// [`split_body`]'s last stage where the face as it reaches failed with `e` (a cut that stops
/// inside can fail so, not only come back whole): the parts by the face continued where they
/// are closed solids, else `e`. Work stopped in the last stage (cancelled, or out of fuel) is
/// passed on as stopped, not read as the answer `e`.
fn continued_or(body: &Body, sheet: &Body, face: usize, e: KernelError) -> Result<Vec<Body>> {
    if whole_sheet(sheet, face)?.len() > 1 {
        return Err(e);
    }
    if let Some(fitted) = split_fitted(body, sheet, face)? {
        return Ok(fitted);
    }
    continued_else(split_continued(body, sheet, face), e)
}

/// [`continued_or`]'s answer from what the last stage gave, `continued`: its parts where they
/// are closed solids; its error where the work was stopped (cancelled, or out of fuel), which
/// is passed on as such; else the first stage's error `e`.
fn continued_else(continued: Result<Option<Vec<Body>>>, e: KernelError) -> Result<Vec<Body>> {
    match continued {
        Ok(Some(continued)) if closed_solids(&continued)? => Ok(continued),
        Err(stopped @ KernelError::Stopped(_)) => Err(stopped),
        _ => Err(e),
    }
}

/// Why [`split_body`] by face `face` of `sheet` leaves `body` whole when it does because the
/// face's surface ends inside the body and can't be continued past that edge, in words; `None`
/// otherwise (it splits it, misses it, or the tool is a sheet of several surfaces).
pub fn split_body_not_continued(body: &Body, sheet: &Body, face: usize) -> Result<Option<String>> {
    if whole_sheet(sheet, face)?.len() > 1 {
        return Ok(None);
    }
    not_continued_into(&SplitTool::Face { body: sheet, face }, body, true)
}

/// Where `plane` crosses a place at which `body` touches itself, so that it has no thickness (or
/// no gap) there: the first such point, or `None` ([`solidcore_ops::split::touch_on_plane`]).
pub fn touch_on_plane(body: &Body, plane: &Plane) -> Result<Option<Vec3>> {
    body.require_brep(SPLIT_BODY)?;
    // a conversion that was stopped is passed on as stopped, not read as no contact
    let form = body.ops_body_result(SPLIT_BODY, || KernelError::Invalid(format!("{SPLIT_BODY}: the part is a mesh body")))?;
    let at = solidcore_ops::split::touch_on_plane(&form.0, a3(plane.origin), a3(plane.normal()))
        .map_err(|e| crate::body::ops_failure("where a body touches itself", e))?;
    Ok(at.map(v3))
}

/// [`split_body`]'s last stage: `body` sliced by face `face` of `sheet` as one surface, continued
/// straight past each side of its box whose iso-curve meets the body's inside ([`face_form`]
/// against the solid). `None` where no side is continued (the surface as it reaches already
/// did what it can, or a side that needed it couldn't be: [`split_body_not_continued`] says why).
fn split_continued(body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
    let form = face_form(sheet, face, Against::Faces { body, faces: &[], solid: true, apart: None })?;
    if form.reach.iter().all(Option::is_none) {
        return Ok(None);
    }
    let reach = reach_of(body);
    let Some(surface) = smlib_tools(&[vec![form.whole.clone()]], &reach)?.pop() else {
        return Ok(None);
    };
    sliced(body, form.whole.flip, |sb| sb.split_body(&surface)).map(Some)
}

/// Split a body with faces of another body exactly as they are, bounded where they end and never
/// extended (#9305): `faces` (in `sheet`'s face order) and `face` are the tool, and `face` gives
/// the sides (parts on its back first, as [`split_body`]). The faces must join into one sheet:
/// picks in separate pieces are refused. Faces that do not cut the body into closed solids (they
/// end inside it, or miss it) are refused, so the body never comes back with a slit. Each part's history is over `[body]`.
pub fn split_body_by_faces(body: &Body, sheet: &Body, face: usize, faces: &[usize]) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "split_body_by_faces");
    body.require_brep(SPLIT_BODY)?;
    sheet.require_brep("a split tool")?;
    let mut picked: Vec<usize> = faces.iter().copied().chain([face]).collect();
    picked.sort_unstable();
    picked.dedup();
    if let Some(missing) = picked.iter().find(|f| **f >= sheet.face_count()) {
        return Err(invalid(format!("the tool body has no face {missing}")));
    }
    let parts = split_by_sheet(body, sheet, face, &picked)?;
    if !closed_solids(&parts)? {
        return Err(invalid("the tool faces do not cut the body through"));
    }
    Ok(parts)
}

/// Split a body with every face of the surface body `sheet` exactly as it is, never extended,
/// where that cuts it through (#13303): `face` gives the sides, as [`split_body_by_faces`].
/// `None` when the sheet does not cut the body into closed solids (it misses it, or ends inside
/// it): one of several surface bodies may cross only some of the pieces the others leave, and
/// the body never comes back with a slit. Each part's history is over `[body]`.
pub fn split_body_by_sheet_where_it_cuts(body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
    let _span = solidcraft_profile::span("kernel", "split_body_by_sheet_where_it_cuts");
    body.require_brep(SPLIT_BODY)?;
    sheet.require_brep("a split tool")?;
    if !sheet.is_surface() {
        return Err(invalid("a solid cannot split as a whole surface body"));
    }
    if face >= sheet.face_count() {
        return Err(invalid(format!("the tool body has no face {face}")));
    }
    let faces: Vec<usize> = (0..sheet.face_count()).collect();
    let parts = split_by_sheet(body, sheet, face, &faces)?;
    Ok(closed_solids(&parts)?.then_some(parts))
}

/// Whether `parts` are two or more parts, each one closed manifold solid (SMLib's exact
/// topological test): a split that cut the body through.
fn closed_solids(parts: &[Body]) -> Result<bool> {
    if parts.len() < 2 {
        return Ok(false);
    }
    for part in parts {
        if !part.smlib()?.is_manifold_solid().map_err(|e| failed(SPLIT_BODY, e))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`split_body`] by `tool` as one surface: a plane, a face's surface as it reaches by itself
/// (unbounded where it is), or one sketch line swept along its direction.
fn split_by(body: &Body, tool: &SplitTool) -> Result<Vec<Body>> {
    let reach = reach_of(body);
    let groups = cutters(tool, &reach, Against::AsItIs)?;
    let [group] = groups.as_slice() else { return Err(invalid("a body is split by a plane or a face")) };
    let [patch] = group.as_slice() else { return Err(invalid("a body is split by a plane, a face or one sketch line")) };
    let Some(surface) = smlib_tools(std::slice::from_ref(group), &reach)?.pop() else {
        return Ok(vec![crate::boolean_record::operand(body, 0, &record::counts(&[body]))]);
    };
    sliced(body, patch.flip, |sb| sb.split_body(&surface))
}

/// `tool`, a prism through the surface of `face` of `target` (run on past it), cut at that
/// surface (extended) where it crosses it the way it does at `near`, a point of the face
/// ([`split_at_facing_side`]: on a cylinder the half the face lies on, #20389), keeping the
/// pieces that start at `start`: the planar faces square to
/// `plane`'s normal at that height along it. Whether the start lies in air or inside the
/// target's material does not matter, and a piece never passes the face.
///
/// The decision is the exact on-face test, made on the split itself: `Some(pieces)` when the
/// profile's section lies wholly on the face (no kept piece has its own end cap at `far`, the
/// section is not empty, and every edge of it lies on the face's surface and inside its trim,
/// [`solidcore_ops::cap::edges_lie_on_face`]); those pieces are the result (empty: no piece
/// starts at `start`). `None` when it does not, and the caller builds the body trim instead. It
/// is not a failed attempt: one split is built, once, and answers both.
///
/// The two heights are told apart by a tolerance of the body's own, never more than a quarter of
/// the distance between them.
pub fn face_split_if_on_face(tool: &Body, target: &Body, face: usize, near: Vec3, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let target_form = target.ops_body().ok_or_else(|| invalid("the To object is not a solid body"))?;
    let (ops_target, order) = &*target_form;
    let n = plane.normal();
    let mut out = Vec::new();
    let travel = if far > start { n } else { n * -1.0 };
    for part in split_at_facing_side(tool, target, face, near, travel)? {
        let own = part.tolerance();
        let cut = solidcore_ops::cap::PrismCut {
            origin: a3(plane.origin),
            normal: a3(n),
            start,
            far,
            cap_tolerance: own.min(0.25 * (far - start).abs()),
            section_tolerance: own.max(target.tolerance()),
        };
        let planar: Vec<_> = (0..part.face_count())
            .filter_map(|i| part.planar_face(i))
            .map(|p| solidcore_ops::cap::PlanarFace { origin: a3(p.origin), normal: a3(p.normal()) })
            .collect();
        let part_form = part.ops_body().ok_or_else(|| invalid("a piece of the prism is not a solid body"))?;
        let (ops_part, part_order) = &*part_form;
        match solidcore_ops::cap::prism_part(ops_target, order, face, ops_part, part_order, &planar, &section_edges(&part), &cut)
            .map_err(|e| KernelError::Failed(format!("split prism: {e}")))?
        {
            solidcore_ops::cap::PrismPart::Dropped => {}
            solidcore_ops::cap::PrismPart::ReachesPast => return Ok(None),
            solidcore_ops::cap::PrismPart::Kept => out.push(part),
        }
    }
    Ok(Some(out))
}

/// `tool`, a prism run along `travel`, cut at the surface of face `face` of `sheet` where it
/// crosses that surface the way it does at `near` (a point of the face): the pieces, as
/// [`split_body`] gives them. A cylinder, extended, meets a line along the travel twice, once on
/// each half of it either side of its axis, and only the half the face's pick lies on ends the
/// tool there (#20389): the tool is cut by that half, its long edges carried on tangentially
/// along the travel (back the way it came where the tool leaves the cylinder at the pick, on
/// ahead where it goes in), a smooth sheet a line along the travel crosses once at most; the
/// sheet reaches past the tool every way. Every other surface (and a travel along the axis, or a
/// pick on the cylinder's edge as seen along the travel) splits at the face's surface extended,
/// as [`split_body`] does.
pub fn split_at_facing_side(tool: &Body, sheet: &Body, face: usize, near: Vec3, travel: Vec3) -> Result<Vec<Body>> {
    let whole = SplitTool::Face { body: sheet, face };
    let Some(crate::FaceSurface::Cylinder { origin, axis, radius }) = crate::face_surface(sheet, face) else {
        return split_body(tool, &whole);
    };
    let b = tool.exact_bounds()?;
    let Some(t) = solidcore_ops::facing_trough::facing_trough(a3(origin), a3(axis.vec()), radius, a3(near), a3(travel), a3(b.min), a3(b.max)) else {
        return split_body(tool, &whole);
    };
    let v3 = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let v2 = |[x, y]: [f64; 2]| Vec2::new(x, y);
    // The frame across the axis: x along the travel, its normal along the axis.
    let plane = Plane { origin: v3(t.origin), x: v3(t.x), y: v3(t.y) };
    let chain = vec![
        Seg2::Line { a: v2(t.wing_top), b: v2(t.top) },
        Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: t.radius, start: t.start, sweep: t.sweep },
        Seg2::Line { a: v2(t.bottom), b: v2(t.wing_bottom) },
    ];
    let trough = crate::extrude_sheet(&plane, &[chain], -t.reach, t.reach)?;
    // Named by its round face: were the sheet not taken whole, that face's surface extended
    // is the whole cylinder again, never a plane of the sheet.
    let round = (0..trough.face_count())
        .find(|&f| matches!(crate::face_surface(&trough, f), Some(crate::FaceSurface::Cylinder { .. })))
        .ok_or_else(|| invalid("the sheet across the round has no round face"))?;
    split_body(tool, &SplitTool::Face { body: &trough, face: round })
}

/// `tool`, a prism run on past the surface of `face` of `target`, cut at that surface carried on
/// past the face's edges (a plane without end, a cylinder, cone, sphere or torus along its
/// surface), keeping the pieces that start at `start`: no on-face test, as the whole profile ends
/// on the extended surface. `None` when a kept piece still has its end cap at `far`: the
/// surface does not cross the prism's path over some of the profile (a cone's apex side, a plane
/// running along the path), so that part has no end.
///
/// The two heights are told apart by the body's own tolerance, never more than a quarter of the
/// distance between them, as in [`face_split_if_on_face`].
pub fn face_split_extended(tool: &Body, target: &Body, face: usize, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    face_split_extended_with(tool, target, face, plane, start, far, split_body)
}

/// [`face_split_extended`], the prism cut at the face's extended surface by `split` (the router's,
/// for bodies another kernel holds: that kernel cuts it).
pub fn face_split_extended_with(
    tool: &Body,
    target: &Body,
    face: usize,
    plane: &Plane,
    start: f64,
    far: f64,
    split: impl FnOnce(&Body, &SplitTool) -> Result<Vec<Body>>,
) -> Result<Option<Vec<Body>>> {
    let mut out = Vec::new();
    for part in split(tool, &SplitTool::Face { body: target, face })? {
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
/// ([`solidcore_ops::cap::is_square_plane_at_height`]).
pub fn has_cap_at(body: &Body, plane: &Plane, height: f64, span: f64) -> bool {
    let tol = body.tolerance().min(0.25 * span.abs());
    let n = a3(plane.normal());
    (0..body.face_count())
        .filter_map(|i| body.planar_face(i))
        .any(|p| solidcore_ops::cap::is_square_plane_at_height(a3(p.origin), a3(p.normal()), a3(plane.origin), n, height, tol))
}

/// Whether the swept body's named end cap lies on the target plane and faces its specified side.
pub fn has_sweep_end_cap_at(body: &Body, plane: &Plane, positive: bool) -> bool {
    let Some(history) = body.history() else { return false };
    let tol = body.record().tolerance.min(0.25 * body.size());
    let normal = plane.normal();
    history
        .faces
        .iter()
        .enumerate()
        .filter(|(_, face)| face.origins.contains(&FaceOrigin::Cap { end: true }))
        .filter_map(|(i, _)| body.planar_face(i))
        .any(|cap| {
            let outward = cap.normal();
            solidcore_ops::revolve_plane::sweep_end_cap_faces(
                [cap.origin.x, cap.origin.y, cap.origin.z],
                [outward.x, outward.y, outward.z],
                [plane.origin.x, plane.origin.y, plane.origin.z],
                [normal.x, normal.y, normal.z],
                positive,
                tol,
            )
        })
}

/// The record edges of the section a split made (the faces with no origin in the body it
/// split).
fn section_edges(part: &Body) -> Vec<usize> {
    let Some(history) = part.history() else { return Vec::new() };
    let record = part.record();
    let mut edges = std::collections::BTreeSet::new();
    for (face, prov) in history.faces.iter().enumerate() {
        if !prov.origins.is_empty() {
            continue;
        }
        for l in record.faces.get(face).map(|f| f.loops.as_slice()).unwrap_or_default() {
            if let brep::Loop::Edges { edges: used } = l {
                edges.extend(used.iter().map(|e| e.edge as usize));
            }
        }
    }
    edges.into_iter().collect()
}

const SPLIT_BODY: &str = "split body";

/// `body` cut in two by `cut` (SMLib's slice of its tagged copy, giving the parts behind and in
/// front of the tool's surface), the parts in the tool's order of sides (`flip`: the tool's side
/// is its surface's back), each solid of a part its own body. The body whole where the tool
/// cuts nothing.
fn sliced(
    body: &Body,
    flip: bool,
    cut: impl FnOnce(&solidcraft_smlib::Brep) -> solidcraft_smlib::Result<Option<(solidcraft_smlib::Brep, solidcraft_smlib::Brep)>>,
) -> Result<Vec<Body>> {
    let counts = record::counts(&[body]);
    let whole = || crate::boolean_record::operand(body, 0, &counts);
    guard(SPLIT_BODY, || {
        let (sb, ob) = tagged(SPLIT_BODY, body)?;
        let Some((back, front)) = cut(&sb).map_err(|e| failed(SPLIT_BODY, e))? else { return Ok(vec![whole()]) };
        // SMLib's sides are the surface's; the tool's are the face's.
        let sides = if flip { [front, back] } else { [back, front] };
        let (mut parts, mut cut) = (Vec::new(), false);
        for side in &sides {
            let (part, h) = brought_back(SPLIT_BODY, body, &ob, side)?;
            // The section comes from no face of the body.
            cut |= h.faces.iter().any(|f| f.origins.is_empty());
            let part = part.with_checked_history(Some(h), &counts);
            let lumps = part.lumps()?;
            if lumps.len() < 2 {
                parts.push(part);
                continue;
            }
            for lump in lumps {
                let h = crate::boolean_record::through(&lump, 0, part.history());
                parts.push(lump.with_checked_history(h, &counts));
            }
        }
        Ok(if cut { parts } else { vec![whole()] })
    })
}

/// The faces of the surface body `sheet` joined to its face `face` tangentially, through edges
/// along which the faces' normals agree all along (within the one angle for smooth,
/// [`crate::smooth_edges::ANGLE`]), and through those faces' tangent neighbours in turn: the
/// smooth surface the face is part of, in face order (solidcore's walk,
/// [`solidcore_ops::tangent::tangent_face_chain_ordered`]). Only `face` for a closed body (a
/// solid's face splits with its own surface extended).
fn smooth_sheet(sheet: &Body, face: usize) -> Result<Vec<usize>> {
    sheet.require_brep("a split tool")?;
    let r = sheet.record();
    if r.faces.get(face).is_none() {
        return Err(invalid(format!("the tool body has no face {face}")));
    }
    if !r.edges.iter().any(|e| e.uses.len() == 1) {
        return Ok(vec![face]);
    }
    let form = sheet.ops_body_result("a split tool", || invalid("a mesh tool has no smooth faces"))?;
    let (ops, order) = &*form;
    let mut joined = solidcore_ops::tangent::tangent_face_chain_ordered(ops, order, &[face], crate::smooth_edges::ANGLE)
        .map_err(|e| crate::body::ops_failure("the smooth faces of a split tool", e))?
        .members;
    joined.sort_unstable();
    joined.dedup();
    Ok(joined)
}

/// The faces of the surface body `sheet` joined to its face `face`, edge to edge, and through
/// those faces' neighbours in turn: the whole sheet the face is part of, in face order, however
/// its faces meet (smoothly or at a crease, #17250). Only `face` for a closed body.
fn whole_sheet(sheet: &Body, face: usize) -> Result<Vec<usize>> {
    sheet.require_brep("a split tool")?;
    let r = sheet.record();
    if r.faces.get(face).is_none() {
        return Err(invalid(format!("the tool body has no face {face}")));
    }
    if !r.edges.iter().any(|e| e.uses.len() == 1) {
        return Ok(vec![face]);
    }
    let mut joined = std::collections::BTreeSet::from([face]);
    let mut todo = vec![face];
    while let Some(f) = todo.pop() {
        let Some(this) = r.faces.get(f) else { continue };
        for l in &this.loops {
            let brep::Loop::Edges { edges } = l else { continue };
            for u in edges {
                let Some([a, b]) = r.edges.get(u.edge as usize).map(|edge| edge.uses.as_slice()) else { continue };
                let g = if a.face as usize == f { b.face } else { a.face } as usize;
                if joined.insert(g) {
                    todo.push(g);
                }
            }
        }
    }
    Ok(joined.into_iter().collect())
}

/// `body` cut in two by the faces `faces` of the surface body `sheet` as they are (a smooth sheet
/// of several faces, or a whole one, bounded where they end), its sides those of `sheet`'s face
/// `face`: SMLib's slice by the sheet ([`solidcraft_smlib::Brep::split_body_by_sheet`]). A sheet that does not
/// cross the body cuts nothing.
fn split_by_sheet(body: &Body, sheet: &Body, face: usize, faces: &[usize]) -> Result<Vec<Body>> {
    let picked: Vec<(usize, bool)> = faces.iter().map(|f| (*f, false)).collect();
    let c = crate::surfaces::Parts::of_body(sheet, sheet.record(), &picked)?.canonical()?;
    let at = c.faces.iter().position(|p| faces.get(*p) == Some(&face)).ok_or_else(|| failed(SPLIT_BODY, "the tool face is not in its sheet"))?;
    let (tool, order) = crate::native::smlib_record_ordered_unchecked(&c.brep, &c.unchecked)?;
    let order = order.ok_or_else(|| failed(SPLIT_BODY, "SMLib numbers the tool sheet's faces unlike its record"))?;
    // SMLib's face `i` is the record's `order.faces[i]` (the same where none is given).
    let k = if order.faces.is_empty() { Some(at) } else { order.faces.iter().position(|f| *f == at) };
    let k = k.ok_or_else(|| failed(SPLIT_BODY, "the tool face has no SMLib face"))?;
    // SMLib's import gives each tool face its record's side in its surface.
    sliced(body, false, |sb| sb.split_body_by_sheet(&tool, k))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{box_solid, cylinder, measure, split_faces};
    use cad_geom::det::DetMath;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    fn top(b: &Body, z: f64) -> usize {
        b.faces(0.01).unwrap().iter().position(|f| (f.centroid.z - z).abs() < 1e-6 && f.plane_normal.is_some()).unwrap()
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
        // has, and the next operation joins them as it joins any pieces on one surface (SMLib's
        // booleans at their end, the local modifiers through the heal).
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
        let mut tops: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 20.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        let pi = std::f64::consts::PI;
        // (Face areas come from meshes: within their sag, which depends on where seams lie.)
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
        use solidcore_record::{Loop2, Region2};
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

    /// A U-shaped block (x 0…40, y −10…30, z 0…10, open at x 10…30 over y = 0: 1000 × 10) and a spline
    /// wall exactly as wide as its left leg, crossing it at y = 15 in the mean and rising by 0.3 at its
    /// ends (#42540). Split Face parts the top into 150 and 850, and leaves the right leg's top whole,
    /// though the top's rim there joins it to the block's sides. Split Body cuts the leg's end off,
    /// 1500 of the 10000, as before.
    #[test]
    fn a_spline_face_as_wide_as_one_leg_leaves_the_other_whole() {
        let whole = crate::box_solid(Vec3::new(0.0, -10.0, 0.0), Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let gap = crate::box_solid(Vec3::new(10.0, 0.0, -1.0), Vec3::new(30.0, 31.0, 11.0)).unwrap();
        let block = crate::boolean(&whole, &gap, crate::BoolOp::Cut).unwrap().unwrap();
        let s = Seg2::Cubic { p0: Vec2::new(0.0, 15.0), p1: Vec2::new(10.0 / 3.0, 16.0), p2: Vec2::new(20.0 / 3.0, 14.0), p3: Vec2::new(10.0, 15.0) };
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![s]], -5.0, 15.0).unwrap();
        let tool = SplitTool::Face { body: &wall, face: 0 };
        let split = split_faces(&block, &[top(&block, 10.0)], &tool).unwrap();
        let mut tops: Vec<f64> = split.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 10.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        // `faces` measures each face's area on its mesh, so to its chord
        assert!(tops.len() == 2 && rel(tops[0], 150.0) < 1e-3 && rel(tops[1], 850.0) < 1e-3, "{tops:?}");
        let mut v = volumes(&split_body(&block, &tool).unwrap());
        v.sort_by(f64::total_cmp);
        assert!(v.len() == 2 && rel(v[0], 1500.0) < 1e-6 && rel(v[1], 8500.0) < 1e-6, "{v:?}");
    }

    /// A single-face open sheet that crosses the body cuts it through into closed solids (#18891).
    #[test]
    fn a_single_face_sheet_that_crosses_the_body_splits_it() {
        use crate::{PointPath, PointPiece, SweepOptions};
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
        let path = PointPath { pieces: vec![PointPiece::Spline { fit: wavy, reversed: false }] };
        let flat_at = Plane { origin: Vec3::new(0.0, 0.0, 9.0), x: Vec3::X, y: Vec3::Y };
        let radial = vec![Seg2::Line { a: Vec2::new(15.0, 0.0), b: Vec2::new(25.0, 0.0) }];
        let wall = crate::sweep_sheet_point_path_with(&flat_at, &[radial], &path, &SweepOptions::default()).unwrap();
        assert_eq!(wall.face_count(), 1);
        let cube = crate::box_solid(Vec3::new(18.0, -2.0, 7.0), Vec3::new(22.0, 2.0, 11.0)).unwrap();
        let parts = split_body(&cube, &SplitTool::Face { body: &wall, face: 0 }).unwrap();
        assert_eq!(parts.len(), 2, "parts: {:?}", parts.len());
        assert!(closed_solids(&parts).unwrap());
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
            assert!(parts.iter().all(|b| b.smlib().unwrap().is_manifold_solid().unwrap()));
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
        assert!(parts.iter().all(|b| b.smlib().unwrap().is_manifold_solid().unwrap()));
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
        assert!(closed_solids(&parts).unwrap(), "{v:?}");
    }

    fn volumes(parts: &[Body]) -> Vec<f64> {
        let mut v: Vec<f64> = parts.iter().map(|b| measure(b).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    }

    /// A cylinder r 5 along z through a sphere r 15 on its axis, split by the sphere's face:
    /// the core inside the sphere and the two ends outside it. The sphere is closed, so its face
    /// has no edge to extend past; the split takes the sphere as it is (SMLib refused it with
    /// status 1001, and Extrude To a sphere fell back to its old trim).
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
            assert!(matches!(b.record().faces[i].surface, Surface::Blend { .. }), "face {i} of the r {r} round keeps its definition");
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
        assert!(matches!(round.record().faces[0].surface, Surface::Blend { .. }), "the copy keeps the round's definition");
        let block = box_solid(Vec3::new(12.0, -2.0, -5.0), Vec3::new(18.0, 2.0, 4.0)).unwrap();
        if let Ok(parts) = split_body(&block, &SplitTool::Face { body: &round, face: 0 }) {
            assert_eq!(parts.len(), 1, "{:?}", volumes(&parts));
        }
        // nor is its net put onto a body in the round's place
        assert!(fitted_parts(&rounded, &round, 0).unwrap().is_none());
        let why = split_body_not_continued(&block, &round, 0).unwrap().unwrap_or_default();
        assert!(why.contains("a round, a sweep or a ball patch"), "{why}");
    }

    /// Split Body's last stage passes stopped work on as stopped (cancelled, or out of fuel), not
    /// as the first stage's error, which it keeps for a continuation that cuts no closed solids.
    #[test]
    fn stopped_work_in_the_last_stage_is_passed_on() {
        let first = || KernelError::Invalid("the first stage's refusal".into());
        assert!(matches!(continued_else(Err(KernelError::Stopped("cancelled".into())), first()), Err(KernelError::Stopped(_))));
        assert!(matches!(continued_else(Err(KernelError::Failed("no section".into())), first()), Err(KernelError::Invalid(_))));
        assert!(matches!(continued_else(Ok(None), first()), Err(KernelError::Invalid(_))));
    }

    /// A flat bilinear B-spline sheet through four corners, in the order u0v0, u1v0, u0v1, u1v1.
    fn net_sheet(c: [Vec3; 4]) -> Body {
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([1, 1], knots, &c, &[1.0; 4]).unwrap()).unwrap()
    }

    /// The square `lo…hi` in x and y on z = 0, with holes `holes`.
    fn square_sheet(lo: [f64; 2], hi: [f64; 2], holes: Vec<solidcore_record::Loop2>) -> Body {
        crate::patch_region(&Plane::XY, &solidcore_record::Region2 { outer: square_loop(lo, hi), holes }).unwrap()
    }

    fn square_loop(lo: [f64; 2], hi: [f64; 2]) -> solidcore_record::Loop2 {
        solidcore_record::Loop2::polygon(&[Vec2::new(lo[0], lo[1]), Vec2::new(hi[0], lo[1]), Vec2::new(hi[0], hi[1]), Vec2::new(lo[0], hi[1])])
    }

    /// A side of a spline tool lying on a face across a hole meets the face inside it: each piece
    /// of the overlap is classified on its own, not the whole by its middle, which is in the
    /// hole. A wall on y = 5 (x 1…9, z 0…10) stands on a floor z = 0 (x and y 0…10); its bottom
    /// side (v low) lies on the floor, for x 1…4 and 6…9 where the floor has a hole x and y 4…6,
    /// and is continued (down through the floor) with the hole as without it.
    #[test]
    fn a_side_lying_on_a_face_across_its_hole_is_continued() {
        let wall = net_sheet([Vec3::new(1.0, 5.0, 0.0), Vec3::new(9.0, 5.0, 0.0), Vec3::new(1.0, 5.0, 10.0), Vec3::new(9.0, 5.0, 10.0)]);
        for holes in [vec![], vec![square_loop([4.0, 4.0], [6.0, 6.0])]] {
            let floor = square_sheet([0.0, 0.0], [10.0, 10.0], holes);
            let form = face_form(&wall, 0, Against::Faces { body: &floor, faces: &[], solid: false, apart: None }).unwrap();
            assert!(form.reach[2].is_some(), "{:?} {:?}", form.reach, form.why);
        }
    }

    /// A side of a spline tool ending at a vertex inside a sheet meets the sheet inside, as it
    /// does where the sheet is one face: a wall on x = y (from (−20, −20) to the origin, z
    /// −10…10, u along it) ends, side u high, at the corner the four tiles of a floor z = 0 (x and
    /// y −10…10) share, none of whose edges lies on the wall.
    #[test]
    fn a_side_ending_at_a_vertex_inside_a_sheet_is_continued() {
        let wall = net_sheet([Vec3::new(-20.0, -20.0, -10.0), Vec3::new(0.0, 0.0, -10.0), Vec3::new(-20.0, -20.0, 10.0), Vec3::new(0.0, 0.0, 10.0)]);
        let tiles: Vec<Body> = [[-10.0, -10.0], [0.0, -10.0], [-10.0, 0.0], [0.0, 0.0]]
            .iter()
            .map(|&[x, y]| square_sheet([x, y], [x + 10.0, y + 10.0], vec![]))
            .collect();
        let tiled = crate::stitch(&tiles.iter().collect::<Vec<_>>(), 0.0).unwrap();
        assert_eq!(tiled.face_count(), 4);
        for floor in [square_sheet([-10.0, -10.0], [10.0, 10.0], vec![]), tiled] {
            let form = face_form(&wall, 0, Against::Faces { body: &floor, faces: &[], solid: false, apart: None }).unwrap();
            assert!(form.reach[1].is_some(), "{:?} {:?}", form.reach, form.why);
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
        let record = s.record();
        assert!(record.edges.iter().any(|e| matches!(e.curve, brep::Curve::Circle { .. } | brep::Curve::RationalSpline { .. })));
        // A listed face the tool misses is named: the plane z = 10 crosses the sides, not the top.
        let mid = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
        let side = b.faces(0.01).unwrap().iter().position(|f| (f.centroid.x - 10.0).abs() < 1e-6).unwrap();
        assert!(split_faces(&b, &[side], &SplitTool::Plane(mid)).is_ok());
        let e = split_faces(&b, &[side, t], &SplitTool::Plane(mid)).unwrap_err().to_string();
        assert!(e.contains(&format!("face {t}")), "{e}");
    }

    /// The closed chain `segs` begun at each of its segments in turn.
    fn begun_anywhere(segs: &[Seg2]) -> Vec<Vec<Seg2>> {
        (0..segs.len()).map(|k| segs.iter().cycle().skip(k).take(segs.len()).copied().collect()).collect()
    }

    /// The closed chain through `pts`, in lines.
    fn polygon(pts: &[[f64; 2]]) -> Vec<Seg2> {
        let at = |p: &[f64; 2]| Vec2::new(p[0], p[1]);
        pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| Seg2::Line { a: at(a), b: at(b) }).collect()
    }

    /// The offsets of `p` from the closed chain `segs` swept `along`, begun at each segment in
    /// turn and run both ways, a clockwise run's turned over: all the counter-clockwise loop's.
    fn offsets(segs: &[Seg2], along: Option<Vec3>, p: Vec3) -> Vec<f64> {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let back: Vec<Seg2> = segs.iter().rev().map(Seg2::reversed).collect();
        let mut out = Vec::new();
        for (sign, chain) in [(1.0, segs), (-1.0, back.as_slice())] {
            for c in begun_anywhere(chain) {
                let tool = SplitTool::Curves { plane: Plane::XY, curves: vec![c], along, one_curve: Vec::new() };
                out.push(sign * ToolSide::of(&tool, &b).unwrap().at(p));
            }
        }
        out
    }

    /// #37148: past a sharp corner of a loop both walls are equally near, and one can have the
    /// point on its wrong side. The corner's own side is the answer, wherever the loop begins and
    /// whichever way it runs. By hand, the point less the corner, crossed with a wall's unit
    /// direction:
    /// - the triangle's corner (75, 60), walls along (0.6, 0.8) and (-50, -20)/√2900: from (95, 95),
    ///   (20, 35) is +5 off the first and (20·20 - 50·35)/√2900 = -1350/√2900 off the second, the
    ///   larger and right; (60, 47) is inside, 0.6·7 = 4.2 off the first wall, the nearest;
    /// - the notch's tip (60, 30), a reflex corner, walls along (0.6, 0.8) and (-5, -20)/√425: from
    ///   (62, 50), (2, 20) is 0.6·20 - 0.8·2 = +10.4 off the first (inside, right) and
    ///   (-5·20 + 20·2)/√425 = -2.9 off the second.
    #[test]
    fn past_a_sharp_corner_the_side_is_the_corners() {
        let triangle = polygon(&[[25.0, 40.0], [60.0, 40.0], [75.0, 60.0]]);
        let notched = polygon(&[[10.0, 10.0], [45.0, 10.0], [60.0, 30.0], [55.0, 10.0], [90.0, 10.0], [90.0, 90.0], [10.0, 90.0]]);
        for (segs, p, want) in [(&triangle, [95.0, 95.0], -1350.0 / 2900f64.sqrt()), (&triangle, [60.0, 47.0], 4.2), (&notched, [62.0, 50.0], 10.4)] {
            let got = offsets(segs, None, Vec3::new(p[0], p[1], 0.0));
            assert!(got.iter().all(|x| (x - want).abs() < 1e-9), "{p:?}: {got:?}, not {want}");
        }
    }

    /// The same corner made by a curved wall: from (30, 50) below the line y = 50 to (70, 50), an
    /// arc about (50, 65) or a cubic, both ending along (0.6, 0.8), and the line back along
    /// (-1, 0). (73, 70) is past the corner in x and y both, and the loop lies at x ≤ 70, y ≤ 50,
    /// so the corner is nearest: (3, 20) is 0.6·20 - 0.8·3 = +9.6 off the curve's end and -20 off
    /// the line, the larger and right.
    #[test]
    fn past_a_corner_of_a_curved_wall_the_side_is_the_corners() {
        let v = Vec2::new;
        let back = Seg2::Line { a: v(70.0, 50.0), b: v(30.0, 50.0) };
        let lean = 0.75f64.det_atan();
        let arc = Seg2::Arc { center: v(50.0, 65.0), radius: 25.0, start: std::f64::consts::PI + lean, sweep: std::f64::consts::PI - 2.0 * lean };
        let cubic = Seg2::Cubic { p0: v(30.0, 50.0), p1: v(36.0, 42.0), p2: v(64.0, 42.0), p3: v(70.0, 50.0) };
        for curve in [arc, cubic] {
            let got = offsets(&[curve, back], None, Vec3::new(73.0, 70.0, 0.0));
            assert!(got.iter().all(|x| (x + 20.0).abs() < 1e-6), "{curve:?}: {got:?}");
        }
    }

    /// Walls swept aslant, along (1, 0, 1): a point is on the side its foot along the sweep is of
    /// the loop drawn at z = 0, past the corners too, and as far up as down. The walls lean to
    /// the sweep differently, so their distances are only equal at a corner measured square to it.
    #[test]
    fn past_a_corner_swept_aslant_the_side_is_the_corners() {
        let triangle = polygon(&[[25.0, 40.0], [60.0, 40.0], [75.0, 60.0]]);
        for (x, y, inside) in [(95.0, 95.0, false), (95.0, 5.0, false), (5.0, 95.0, false), (80.0, 62.0, false), (60.0, 47.0, true)] {
            for h in [0.0, 7.0] {
                let got = offsets(&triangle, Some(Vec3::new(1.0, 0.0, 1.0)), Vec3::new(x + h, y, h));
                assert!(got.iter().all(|s| (*s > 0.0) == inside && s.abs() > 1.0), "({x}, {y}) up {h}: {got:?}");
            }
        }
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
    #[test]
    fn offset_face_keeps_split_pocket_regardless_of_spline_outline_direction() {
        use solidcore_record::{Loop2, Region2};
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

        let outer = solidcore_record::Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: 101.0, start: 0.0, sweep: TAU }] };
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
        assert!((fwd_vol - 1_477_519.984).abs() < 0.05, "forward volume {fwd_vol:.3}");
        assert!((fwd_vol - rev_vol).abs() < 1e-3, "forward ({fwd_vol:.3}) and reversed ({rev_vol:.3}) volumes must match");
        assert!(fwd_faces > 6 && rev_faces > 6, "recess walls must exist: fwd={fwd_faces}, rev={rev_faces}");
    }

    /// The plate of #41734, 9 by 60 by 40 with a pocket under its last 6 mm along the curve
    /// `curve` (x and y), and the skin that carries the pocket's wall on up to the plate's side
    /// `x = 9 + shift`: over the pocket's edge, a line along the plate's top and one up its side,
    /// and at the open end a line or (`bent`) a curve. The skin is a Boundary Surface, or a loft.
    fn skin_over_a_pocket(curve: [[f64; 2]; 4], bent: bool, loft: bool, shift: f64) -> (Body, Body) {
        use crate::{BoundaryCurve, Continuity, CurveSource, boundary_surface};
        let [c0, c1, c2, c3] = curve.map(|[x, y]| Vec2::new(x, y));
        let edge = Seg2::Cubic { p0: c0, p1: c1, p2: c2, p3: c3 };
        let corner = Vec2::new(9.0, -30.0);
        let outer = solidcore_record::Loop2 { segs: vec![edge, Seg2::Line { a: c3, b: corner }, Seg2::Line { a: corner, b: c0 }] };
        let plate = box_solid(Vec3::new(0.0, -30.0, 0.0), Vec3::new(9.0, 30.0, 40.0)).unwrap();
        let pocket = crate::extrude(&Plane::XY, &[solidcore_record::Region2 { outer, holes: vec![] }], 0.0, 34.0).unwrap().remove(0);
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
            let mut v: Vec<f64> = parts.iter().map(|p| p.volume_at(1e-8).unwrap()).collect();
            v.sort_by(f64::total_cmp);
            assert!((v[0] - wedge).abs() < within, "{case}: a wedge of {}, not {wedge}", v[0]);
            let whole = plate.volume_at(1e-8).unwrap();
            assert!((v[0] + v[1] - whole).abs() < 0.01, "{case}: {v:?} of {whole}");
        }
        // faces asked to cut exactly as they are never move: this one is refused, a hair off
        let (plate, skin) = skin_over_a_pocket(POCKETS[0], false, false, 0.0);
        assert!(split_body_by_faces(&plate, &skin, 0, &[0]).is_err());
    }

    /// A fitted cut whose volume check is cancelled is passed on as stopped, not taken
    /// for a cut without a volume.
    #[test]
    fn a_stopped_volume_check_is_passed_on() {
        let [part, other] = [5.0, 6.0].map(|r| [cylinder(Vec3::ZERO, Vec3::Z, r, 10.0).unwrap()]);
        assert!(have_volume(&part).unwrap());
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let stopped = stop.within(|| have_volume(&other));
        assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
    }

    /// The skin of #41734 moved off the plate cuts nothing and leaves it whole.
    #[test]
    fn a_boundary_surface_off_the_plate_leaves_it_whole() {
        let (plate, skin) = skin_over_a_pocket(POCKETS[0], false, false, 20.0);
        let parts = split_body(&plate, &SplitTool::Face { body: &skin, face: 0 }).unwrap();
        assert_eq!(parts.len(), 1);
        assert!((parts[0].volume_at(1e-8).unwrap() - plate.volume_at(1e-8).unwrap()).abs() < 1e-6);
    }
}
