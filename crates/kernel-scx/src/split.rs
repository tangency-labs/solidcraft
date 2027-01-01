//! A solid split into the parts on either side of a tool.
//!
//! A tool that is a face goes in solidcore's order, the geometry given before any made for the cut:
//! a face alone by its surface as far as that reaches, or faces that join smoothly as they are; then
//! the whole sheet the face is part of, across its creases; and last a face alone on its surface run
//! on past the sides that end inside the solid. A solid none of these cut through stays whole.

use std::collections::BTreeSet;

use cad_geom::about_line::{lean, less_along, turned_to};
use cad_geom::prelude::*;
use scx_boolean::{BooleanError, BooleanRefusal, Sides, SplitRefusal, Tool};
use scx_brep::op::{Cx, WarningKind};
use scx_brep::{Brep, Changes, Document, Entity, FaceId, FaceSide, Origin, Region};
use scx_surface::Surface;
use solidcraft_kernel_api::history::generated;
use solidcraft_kernel_api::{BackendError, HeldSplitTool, Plane, Seg2, Vec3};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::picks::SMOOTH;
use crate::refusal::{fault, not_asked, sorted};
use crate::{frame, ours, warned};

const WHAT: &str = "split";

/// The parts of `body` on either side of `tool`, those behind it first; `body` whole where the tool
/// doesn't cut it through.
pub(crate) fn by_tool(body: &ScxBody, tool: &HeldSplitTool<'_>) -> Result<Vec<ScxBody>, BackendError> {
    solid(body)?;
    let sides = match tool {
        HeldSplitTool::Plane(plane) => by_surface(body, &plane_of(plane)?).map_err(|e| said(&e))?,
        HeldSplitTool::Face { body: tool, face } => {
            let tool = ours(*tool)?;
            by_face(body, tool, face_of(tool, *face)?)?
        }
        HeldSplitTool::Curves { plane, curves, along, one_curve: _ } => {
            let [chain] = curves else { return Err(one_line()) };
            let [Seg2::Line { a, b }] = chain.as_slice() else { return Err(one_line()) };
            let line = [plane.to_world(*a), plane.to_world(*b)];
            by_surface(body, &swept_line(plane, line, *along)?).map_err(|e| said(&e))?
        }
        HeldSplitTool::Curves3d { .. } => return Err(not_asked(WHAT, "a body split by a curve in space")),
    };
    match sides {
        Some(sides) => parts(body, &sides),
        None => ScxBody::from_operands(body.brep().clone(), &Changes::default(), &[body], |_| None).map(|whole| vec![whole]),
    }
}

/// The parts of `body` on either side of the faces `faces` and `face` of `tool` as they are, those
/// behind `face` first.
pub(crate) fn by_faces(body: &ScxBody, tool: &ScxBody, face: u64, faces: &[u64]) -> Result<Vec<ScxBody>, BackendError> {
    solid(body)?;
    let facing = face_of(tool, face)?;
    let mut picked = faces.iter().map(|&f| face_of(tool, f)).collect::<Result<BTreeSet<_>, _>>()?;
    picked.insert(facing);
    match by_sheet(body, tool, facing, &picked)? {
        Some(sides) => parts(body, &sides),
        None => Err(BackendError::Invalid("the tool faces do not cut the body through".into())),
    }
}

/// The parts of `body` on either side of the surface body `sheet` as it is, those behind its face
/// `face` first; `None` where it doesn't cut the body through.
pub(crate) fn where_it_cuts(body: &ScxBody, sheet: &ScxBody, face: u64) -> Result<Option<Vec<ScxBody>>, BackendError> {
    solid(body)?;
    let facing = face_of(sheet, face)?;
    let all = sheet.brep().faces().map(|f| f.id()).collect();
    by_sheet(body, sheet, facing, &all)?.map(|sides| parts(body, &sides)).transpose()
}

fn one_line() -> BackendError {
    BackendError::Invalid("a body is split by a plane, a face or one sketch line".into())
}

fn solid(body: &ScxBody) -> Result<(), BackendError> {
    if body.brep().regions().any(Region::is_solid) { Ok(()) } else { Err(not_asked(WHAT, "the body is a sheet")) }
}

fn face_of(body: &ScxBody, face: u64) -> Result<FaceId, BackendError> {
    let id = usize::try_from(face).ok().and_then(|at| body.ids().faces.get(at));
    id.copied().ok_or_else(|| BackendError::Invalid(format!("the body has no face {face}")))
}

fn plane_of(plane: &Plane) -> Result<Surface, BackendError> {
    Ok(scx_surface::Plane::new(frame::frame(plane.origin, plane.normal(), plane.x)?).into())
}

/// The direction a sketch on `plane` is swept along, on its normal's side.
fn sweep_of(plane: &Plane, along: Option<Vec3>) -> Result<Vec3, BackendError> {
    let square = Plane::new(plane.origin, plane.x, plane.y).ok_or_else(|| BackendError::Invalid("a sketch plane with no normal".into()))?;
    let normal = square.normal();
    let Some(along) = along else { return Ok(normal) };
    let along = less_along(along, normal, 0.0)
        .filter(|d| d.is_finite())
        .ok_or_else(|| BackendError::Invalid("the projection direction must be a nonzero vector".into()))?;
    if lean(along, normal).abs() < 1e-6 {
        return Err(BackendError::Invalid("the projection direction runs along the sketch plane".into()));
    }
    Ok(turned_to(along, normal))
}

/// The plane a sketch line of `plane` sweeps going along `along`, or square to the sketch: its front
/// is on the line's left, seen from where the sketch's normal points to.
fn swept_line(plane: &Plane, [a, b]: [Vec3; 2], along: Option<Vec3>) -> Result<Surface, BackendError> {
    let sweep = sweep_of(plane, along)?;
    plane_of(&Plane::new(a, sweep, b - a).ok_or_else(|| BackendError::Invalid("a zero-length split line".into()))?)
}

/// Whether face `f` of a split body is a piece of the tool: it comes from no face of the body.
fn on_tool(changes: &Changes, f: FaceId) -> bool {
    changes.faces.origins(f).is_some_and(|from| !from.iter().any(|o| matches!(o, Origin::Face(_))))
}

/// The two sides `run` cuts `body` into: `None` where the tool misses it, only touches it, passes
/// between two of its pieces, or ends inside it.
fn through(body: &Brep, run: impl Fn(&Brep, &mut Cx<'_>) -> Result<Sides, BooleanError>) -> Result<Option<Sides>, Uncut> {
    let made = once(|cx| run(body, cx));
    if !matches!(made, Err(Uncut::Undivided)) {
        return made;
    }
    // A tool that ends may cut one of several parts and pass by the others, which scx answers as a
    // tool that cuts none: the parts are asked one by one which it was.
    let solids: Vec<_> = body.regions().filter(|r| r.is_solid()).map(|r| r.id()).collect();
    for &one in solids.iter().filter(|_| solids.len() > 1) {
        let (alone, _) = body.part(&[one], &Document::default()).map_err(|e| Uncut::Stopped(fault(WHAT, format_args!("one part as a body: {e}"))))?;
        match once(|cx| run(&alone, cx)) {
            Ok(Some(_)) => return Err(Uncut::Undivided),
            Err(stopped @ Uncut::Stopped(_)) => return Err(stopped),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(None)
}

/// `run`'s two sides, `None` where no piece of the tool is in them.
fn once(run: impl FnOnce(&mut Cx<'_>) -> Result<Sides, BooleanError>) -> Result<Option<Sides>, Uncut> {
    let mut failed = None;
    let sides = with_cx(WHAT, &Document::default(), |cx| match run(cx) {
        Ok(sides) if sides.done.body.faces().any(|f| on_tool(&sides.done.changes, f.id())) => Ok(Some(sides)),
        Ok(_) | Err(BooleanError::Refused(BooleanRefusal::Split(SplitRefusal::NotCarried(_)))) => Ok(None),
        Err(e) => {
            failed = Some(e);
            Ok(None)
        }
    });
    match (sides, failed) {
        // Cancelled, whatever else went wrong.
        (Err(stopped), _) => Err(Uncut::Stopped(stopped)),
        (Ok(_), Some(BooleanError::Refused(BooleanRefusal::Split(SplitRefusal::DoesNotDivide)))) => Err(Uncut::Undivided),
        (Ok(_), Some(e)) => Err(Uncut::Failed(e)),
        (Ok(sides), None) => Ok(sides),
    }
}

/// Why a cut was not made: another way to cut may be tried after a failure, not after a stop.
enum Uncut {
    Stopped(BackendError),
    /// The tool doesn't divide the whole body; out of [`through`], it does divide a part of it.
    Undivided,
    Failed(BooleanError),
}

fn said(e: &Uncut) -> BackendError {
    match e {
        Uncut::Stopped(e) => e.clone(),
        Uncut::Undivided => BackendError::Unsupported(format!(
            "scx {WHAT}: the tool cuts one part of the body and ends before another that stands apart. Split the parts as bodies of their own, or use a plane"
        )),
        Uncut::Failed(e) => sorted(WHAT, e.kind(), e),
    }
}

fn by_surface(body: &ScxBody, surface: &Surface) -> Result<Option<Sides>, Uncut> {
    through(body.brep(), |body, cx| scx_boolean::split(body, &Tool::Surface(surface), cx))
}

/// `body` cut by the faces `faces` of `tool` as they are, their sides named by `facing`.
fn by_sheet(body: &ScxBody, tool: &ScxBody, facing: FaceId, faces: &BTreeSet<FaceId>) -> Result<Option<Sides>, BackendError> {
    let is_solid = tool.brep().regions().any(Region::is_solid);
    let others: Vec<FaceId> = tool.brep().faces().map(|f| f.id()).filter(|f| !faces.contains(f)).collect();
    // A closed sheet has no material either, and goes as it is.
    let some = if others.is_empty() && !is_solid {
        None
    } else {
        Some(tool.brep().without_faces(&others, &Document::default()).map_err(|e| fault(WHAT, format_args!("some faces of the tool: {}", e.cause)))?)
    };
    let sheet = some.as_ref().unwrap_or(tool.brep());
    through(body.brep(), |body, cx| scx_boolean::split(body, &Tool::Sheet { sheet, facing }, cx)).map_err(|e| said(&e))
}

/// `body` cut by the face `face` of `tool`, in the order the module says.
fn by_face(body: &ScxBody, tool: &ScxBody, face: FaceId) -> Result<Option<Sides>, BackendError> {
    let sheet = !tool.brep().regions().any(Region::is_solid);
    let (smooth, whole) = if sheet { (smooth(tool, face)?, joined(tool.brep(), face)) } else { (BTreeSet::from([face]), BTreeSet::from([face])) };
    let surface = outward(tool.brep(), face)?;
    let mut failed = None;
    if smooth.len() > 1 {
        if let Some(sides) = by_sheet(body, tool, face, &smooth)? {
            return Ok(Some(sides));
        }
    } else {
        match by_surface(body, &surface) {
            Ok(Some(sides)) => return Ok(Some(sides)),
            Ok(None) => {}
            Err(stopped @ Uncut::Stopped(_)) => return Err(said(&stopped)),
            Err(e) => failed = Some(said(&e)),
        }
        // The face as it is, where its surface alone doesn't do it.
        if sheet {
            match by_sheet(body, tool, face, &smooth) {
                Ok(Some(sides)) => return Ok(Some(sides)),
                Err(stopped @ BackendError::Cancelled(_)) => return Err(stopped),
                Ok(None) | Err(_) => {}
            }
        }
    }
    if whole.len() > 1 {
        if let Some(e) = failed {
            return Err(e);
        }
        return if whole.len() > smooth.len() { by_sheet(body, tool, face, &whole) } else { Ok(None) };
    }
    match through(body.brep(), |body, cx| scx_boolean::split_carried(body, &surface, cx)) {
        Ok(Some(sides)) => Ok(Some(sides)),
        Err(stopped @ Uncut::Stopped(_)) => Err(said(&stopped)),
        Err(e @ Uncut::Undivided) => Err(failed.unwrap_or_else(|| said(&e))),
        Ok(None) | Err(Uncut::Failed(_)) => failed.map_or(Ok(None), Err),
    }
}

/// The surface of `face`, its front out of the material where the face bounds any.
fn outward(tool: &Brep, face: FaceId) -> Result<Surface, BackendError> {
    let face = tool.face(face).ok_or_else(|| fault(WHAT, "the tool's face is gone"))?;
    let into = face.shell(FaceSide::Front).region().is_solid();
    Ok(if into { face.surface().reversed(scx_nurbs_surface::ParamAxis::U).0 } else { face.surface().clone() })
}

/// `face` and the faces of `sheet` joined to it smoothly, and to those in turn.
fn smooth(sheet: &ScxBody, face: FaceId) -> Result<BTreeSet<FaceId>, BackendError> {
    let chain = with_cx(WHAT, &Document::default(), |cx| {
        let mut budget = cx.budget();
        scx_bodyq::tangent_face_chain_ordered(sheet.brep(), &[face], SMOOTH, &mut budget, cx.stop).map_err(|e| sorted(WHAT, e.kind(), e))
    })?;
    if let Some(edge) = chain.undecided.first() {
        return Err(BackendError::Unsupported(format!("scx {WHAT}: whether two faces of the tool join smoothly can't be told ({:?})", edge.why)));
    }
    Ok(chain.faces.into_iter().collect())
}

/// `face` and the faces of `sheet` joined to it edge to edge, and to those in turn.
fn joined(sheet: &Brep, face: FaceId) -> BTreeSet<FaceId> {
    let mut joined = BTreeSet::from([face]);
    let mut todo = vec![face];
    while let Some(face) = todo.pop().and_then(|f| sheet.face(f)) {
        for beside in face.uses().flat_map(|u| u.edge().fins().map(|fin| fin.face).collect::<Vec<_>>()) {
            if joined.insert(beside) {
                todo.push(beside);
            }
        }
    }
    joined
}

/// Each solid of `sides` as a body of its own, those in front of the tool last, with its history over
/// `body`: the faces on the tool come from none of its faces. A solid on neither side, which the tool
/// passes by, comes with those behind it, where solidcore has it first.
fn parts(body: &ScxBody, sides: &Sides) -> Result<Vec<ScxBody>, BackendError> {
    let (done, front) = (&sides.done, &sides.front);
    // Every solid of the body is a part, whether or not the sides name it: none may be lost.
    let others: Vec<_> = done.body.regions().filter(|r| r.is_solid()).map(|r| r.id()).filter(|r| !front.contains(r)).collect();
    // Where the two sides touch at a point is no fault of either: each part is asked for its own.
    let (touching, common): (Vec<_>, Vec<_>) = done.report.warnings.iter().copied().partition(|w| matches!(w.kind, WarningKind::Pinched { .. }));
    let common = warned::notes(WHAT, &common, &done.body, &[body], |_| None)?;
    let mut parts = Vec::with_capacity(others.len() + front.len());
    for &region in others.iter().chain(front) {
        let (part, _) = done.body.part(&[region], &Document::default()).map_err(|e| fault(WHAT, format_args!("one part as a body: {e}")))?;
        let own: BTreeSet<_> = scx_brep::pinched(&part).into_iter().map(|p| Entity::Vertex(p.vertex)).collect();
        let own: Vec<_> = touching.iter().copied().filter(|w| own.contains(&w.entity)).collect();
        // What holds for both sides is said once, with the first part.
        let mut notes = if parts.is_empty() { common.clone() } else { Vec::new() };
        if !own.is_empty() {
            notes.extend(warned::notes(WHAT, &own, &part, &[body], |_| None)?.into_iter().filter(|n| !common.contains(n)));
        }
        parts.push(
            ScxBody::from_operands(part, &done.changes, &[body], |f| on_tool(&done.changes, f).then(|| generated(Vec::new())))?.with_notes(notes),
        );
    }
    Ok(parts)
}
