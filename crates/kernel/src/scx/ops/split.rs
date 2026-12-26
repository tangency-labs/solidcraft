//! Splits and trims: split faces, split a body by a plane/face/curves/sheet, trim and keep.
//!
//! Each function answers the `HeldKernel`/`HeldBody` method of its name; `None` falls back to
//! solidcore (counted).
//!
//! - **Split faces** is `scx_boolean::split_faces` with one unbounded surface per tool: a plane,
//!   the surface of a face of a body scx holds (plane, cylinder, cone, sphere), a sketch line
//!   swept (its plane) or a whole sketch circle swept square to its sketch (its cylinder).
//!   Bounded sheets (several segments to a curve, open arcs, 3D curves) wait: see
//!   [`face_tools`].
//! - **Split body** is `scx_boolean::split`: one body holding both sides as solid regions,
//!   walls between them. Each solid region (a lump of one side) is taken out as a body of its
//!   own ([`part`]), back regions first as solidcore orders them.
//! - **By a face of a surface body** follows solidcore's rules (the old `splitface::split_body`):
//!   the face and the faces joined to it smoothly as they are when there are several; one face
//!   alone by its surface extended, or as it is where that cuts the body through instead; and
//!   where the tool so far does not cut the body through, the whole sheet the face is part of.
//!   A sheet tool is `split` with `Tool::Sheet`, a sheet of some faces alone made by removing
//!   the others ([`sub_sheet`]).
//! - **By a sheet** (split by faces of a surface body, where it cuts) is `split` with
//!   `Tool::Sheet`.
//! - **Trim and keep** makes a sheet, which the exporter cannot write yet: refused.

use crate::scx::gaps::{Gap, unported};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use scx_boolean::{BooleanError, SplitRefusal, Tool};
use scx_brep::{Brep, Document, EdgeId, FaceId, FaceSide, RegionId, ShellId, ShellRecord, VertexId};
use scx_num::frame::{Frame, Sense};
use scx_num::units::Length;
use scx_surface::{Cylinder, Plane as XPlane, Surface};
use solidcraft_geom::{PlaneGeom as _, Vec3Geom as _};
use solidcraft_kernel_api::{BackendError, HeldBody, HeldSplitTool, Seg2};

use crate::scx::{ScxBody, ScxKernel, arr, failed, made, ours, point, vector, with_cx};

/// An scx error of a split as the router reads it: what scx does not answer yet as
/// `Unsupported` (its text a gap), the rest as failures.
fn scx_error(stage: &str, e: &BooleanError) -> BackendError {
    match e {
        BooleanError::Unsupported(_) => unported(Gap::ScxRefuses, format!("{stage}: {e}")),
        _ => failed(stage, e),
    }
}

/// The scx face of face index `face` of `b`.
fn scx_face(b: &ScxBody, face: u64) -> Result<FaceId, BackendError> {
    usize::try_from(face).ok().and_then(|i| b.ids().faces.get(i).copied()).ok_or_else(|| BackendError::Invalid(format!("no face {face}")))
}

/// Whether every face of `b` has material on one side only and some region is solid.
fn is_solid(b: &Brep) -> bool {
    b.regions().any(|r| r.is_solid())
        && b.faces().all(|f| f.shell(FaceSide::Front).region().is_solid() != f.shell(FaceSide::Back).region().is_solid())
}

/// A SolidCraft plane as scx's, its normal the plane's.
fn plane_of(p: &solidcraft_kernel_api::Plane) -> Result<XPlane, BackendError> {
    let n = p.normal();
    Frame::new(point(arr(p.origin)), vector(arr(n)), vector(arr(p.x)))
        .map(XPlane::new)
        .ok_or_else(|| BackendError::Invalid("a split plane with no normal".into()))
}

/// The direction a sketch tool is swept along: `along`, turned to the sketch normal's side, or
/// the normal (solidcore's `sweep_of`).
fn sweep_of(plane: &solidcraft_kernel_api::Plane, along: Option<solidcraft_kernel_api::Vec3>) -> Result<solidcraft_kernel_api::Vec3, BackendError> {
    let n = plane.normal().normalized().ok_or_else(|| BackendError::Invalid("a sketch plane with no normal".into()))?;
    let Some(d) = along else { return Ok(n) };
    let d =
        d.normalized().filter(|d| d.is_finite()).ok_or_else(|| BackendError::Invalid("the projection direction must be a nonzero vector".into()))?;
    if d.dot(n).abs() < 1e-6 {
        return Err(BackendError::Invalid("the projection direction runs along the sketch plane".into()));
    }
    Ok(if d.dot(n) < 0.0 { d * -1.0 } else { d })
}

/// One sketch curve swept along `sweep` as one unbounded surface, its front the curve's left
/// (the sweep crossed with the curve's direction), as solidcore's `curve_patches` makes it: a
/// lone line is its plane (an open curve runs on past its ends), a whole circle swept square to
/// its sketch is its cylinder. `None` for any other curve: it is a bounded sheet.
fn curve_surface(plane: &solidcraft_kernel_api::Plane, chain: &[Seg2], sweep: solidcraft_kernel_api::Vec3) -> Result<Option<Surface>, BackendError> {
    match chain {
        [Seg2::Line { a, b }] => {
            let (wa, wb) = (plane.to_world(*a), plane.to_world(*b));
            let d = (wb - wa).normalized().ok_or_else(|| BackendError::Invalid("a zero-length split line".into()))?;
            let n = sweep.cross(d);
            Ok(Frame::new(point(arr(wa)), vector(arr(n)), vector(arr(sweep))).map(|f| Surface::Plane(XPlane::new(f))))
        }
        [Seg2::Arc { center, radius, sweep: turn, .. }] if (turn.abs() - std::f64::consts::TAU).abs() < 1e-9 => {
            let n = plane.normal().normalized().ok_or_else(|| BackendError::Invalid("a sketch plane with no normal".into()))?;
            if sweep.dot(n) < 1.0 - 1e-12 {
                return Ok(None);
            }
            // The left of a counter-clockwise circle (seen along the sweep) is its inside: the
            // cylinder's front faces in, so it is reversed; a clockwise one faces out.
            let sense = if *turn > 0.0 { Sense::Reversed } else { Sense::Forward };
            let f = Frame::new(point(arr(plane.to_world(*center))), vector(arr(n)), vector(arr(plane.x)))
                .ok_or_else(|| BackendError::Invalid("a sketch plane with no normal".into()))?;
            Cylinder::new(f, Length::from_mm(*radius), sense)
                .map(|c| Some(Surface::Cylinder(c)))
                .map_err(|e| BackendError::Invalid(format!("a split circle: {e}")))
        }
        _ => Ok(None),
    }
}

/// The surfaces `tool` cuts faces with, each unbounded, for `scx_boolean::split_faces`.
fn face_tools(tool: &HeldSplitTool<'_>) -> Result<Vec<Surface>, BackendError> {
    match tool {
        HeldSplitTool::Plane(p) => Ok(vec![Surface::Plane(plane_of(p)?)]),
        HeldSplitTool::Face { body, face } => {
            let t = ours(*body)?;
            let f = scx_face(t, *face)?;
            let s = t.body.face(f).map(|f| f.surface().clone()).ok_or_else(|| BackendError::Invalid(format!("no face {face}")))?;
            Ok(vec![s])
        }
        HeldSplitTool::Curves { plane, curves, along, one_curve: _ } => {
            let sweep = sweep_of(plane, *along)?;
            curves
                .iter()
                .map(|c| {
                    curve_surface(plane, c, sweep)?.ok_or_else(|| {
                        unported(
                            Gap::CurveSheetTools,
                            "split faces by a sketch curve that is not one line or one whole circle swept square: its sweep is a bounded sheet, and \
                             the adapter builds no sheet from curves yet (scx_boolean::curve_sweep gives the surfaces; a sheet Brep of them is needed for \
                             Tool::Sheet)",
                        )
                    })
                })
                .collect()
        }
        HeldSplitTool::Curves3d { .. } => Err(unported(
            Gap::CurveSheetTools,
            "split faces by 3D curves: scx_boolean::curve_sweep gives each piece's surface, but nothing assembles them into the sheet Tool::Sheet takes",
        )),
    }
}

pub(crate) fn split_faces(
    k: &ScxKernel,
    body: &dyn HeldBody,
    faces: &[u64],
    tool: &HeldSplitTool<'_>,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = k;
    Some((|| {
        let b = ours(body)?;
        let asked: Vec<FaceId> = faces.iter().map(|&f| scx_face(b, f)).collect::<Result<_, _>>()?;
        let surfaces = face_tools(tool)?;
        let tools: Vec<Tool<'_>> = surfaces.iter().map(Tool::Surface).collect();
        let done = with_cx(|cx| scx_boolean::split_faces(&b.body, &asked, &tools, cx)).map_err(|e| scx_error("split_faces", &e))?;
        // Solidcore refuses a listed face the tool misses; so does this (the router then asks
        // solidcore, which leaves it whole where the caller allows that).
        for (&f, &id) in asked.iter().zip(faces) {
            let pieces = done
                .body
                .faces()
                .filter(|g| g.id() == f || done.changes.faces.origins(g.id()).is_some_and(|o| o.contains(scx_brep::Origin::Face(f))))
                .count();
            if pieces < 2 {
                return Err(BackendError::Invalid(format!("{} face {id}", crate::splitface::NOT_CROSSED)));
            }
        }
        crate::scx::warned::say_all("split", Some(&b.as_body()), &done.report.warnings);
        made(done.body, &done.changes, &[b])
    })())
}

/// The scx tool of a body split by `tool`, or why scx cannot take it.
fn body_tool(tool: &HeldSplitTool<'_>) -> Result<Surface, BackendError> {
    match tool {
        HeldSplitTool::Plane(p) => Ok(Surface::Plane(plane_of(p)?)),
        HeldSplitTool::Face { body, face } => {
            let t = ours(*body)?;
            let f = scx_face(t, *face)?;
            let f = t.body.face(f).ok_or_else(|| BackendError::Invalid(format!("no face {face}")))?;
            if !is_solid(&t.body) {
                // A sheet's face: its surface, front its normal's side.
                return Ok(f.surface().clone());
            }
            // The tool's front is the face's outside: the surface's normal side where the front
            // of the face is void, else the surface turned. scx_boolean::split takes planes,
            // quadrics and NURBS (its own SplitUnsupported::Surface for the rest).
            let outside_in_front = !f.shell(FaceSide::Front).region().is_solid();
            Ok(match f.surface() {
                Surface::Plane(p) if !outside_in_front => {
                    let fr = p.frame();
                    let flipped = Frame::new(fr.origin(), -fr.z().as_vec(), fr.x().as_vec()).ok_or_else(|| failed("split body", "a face's frame"))?;
                    Surface::Plane(XPlane::new(flipped))
                }
                surface if outside_in_front => surface.clone(),
                surface => surface.reversed(scx_nurbs_surface::ParamAxis::U).0,
            })
        }
        HeldSplitTool::Curves { plane, curves, along, one_curve: _ } => {
            let sweep = sweep_of(plane, *along)?;
            match curves {
                [c] => match curve_surface(plane, c, sweep)? {
                    Some(s @ Surface::Plane(_)) => Ok(s),
                    _ => Err(BackendError::Invalid("a body is split by a plane, a face or one sketch line".into())),
                },
                _ => Err(BackendError::Invalid("a body is split by a plane, a face or one sketch line".into())),
            }
        }
        HeldSplitTool::Curves3d { .. } => Err(BackendError::Invalid("a body is split by a plane, a face or one sketch line".into())),
    }
}

pub(crate) fn split_body(k: &ScxKernel, body: &dyn HeldBody, tool: &HeldSplitTool<'_>) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
    let _ = k;
    Some((|| {
        let b = ours(body)?;
        if let HeldSplitTool::Face { body: t, face } = tool {
            let t = ours(*t)?;
            if !is_solid(&t.body) {
                return by_sheet_face(b, t, *face, tool);
            }
        }
        let surface = body_tool(tool)?;
        let sides = with_cx(|cx| scx_boolean::split(&b.body, &Tool::Surface(&surface), cx)).map_err(|e| scx_error("split", &e))?;
        parts(b, sides, true)
    })())
}

/// The angle within which two faces of a sheet meet smoothly: the one solidcore's rule used
/// (`smooth_edges::ANGLE`, half a degree).
const SMOOTH: f64 = crate::smooth_edges::ANGLE;

/// `b` split by face `face` of the sheet `t` (`tool`), by solidcore's rules: the face and the
/// faces joined to it smoothly, as they are, when there are several; one face alone by its
/// surface extended, or as it is where only that cuts the body through (and the extended
/// surface's error where neither does and scx refused the extension). Where the tool so far
/// does not cut the body through, the whole sheet the face is part of, across creases. A body
/// nothing cuts through comes back whole.
fn by_sheet_face(b: &ScxBody, t: &ScxBody, face: u64, tool: &HeldSplitTool<'_>) -> Result<Vec<Arc<dyn HeldBody>>, BackendError> {
    let facing = scx_face(t, face)?;
    let smooth = smooth_run(t, facing)?;
    let cut = if smooth.len() > 1 {
        by_sheet(b, t, facing, &smooth)?
    } else {
        let surface = body_tool(tool)?;
        match through(b, &Tool::Surface(&surface)) {
            Ok(Some(sides)) => Some(sides),
            Ok(None) => by_sheet(b, t, facing, &smooth)?,
            Err(e) => match by_sheet(b, t, facing, &smooth) {
                Ok(Some(sides)) => Some(sides),
                _ => return Err(scx_error("split", &e)),
            },
        }
    };
    let cut = match cut {
        Some(sides) => Some(sides),
        None => {
            let whole = whole_sheet(t, facing);
            if whole.len() == smooth.len() { None } else { by_sheet(b, t, facing, &whole)? }
        }
    };
    match cut {
        Some(sides) => parts(b, sides, true),
        None => made((*b.body).clone(), &scx_brep::Changes::default(), &[b]).map(|m| vec![m]),
    }
}

/// `b` split by `tool` where that cuts it through (both sides some solid), `None` where it
/// does not (it misses the body or ends inside it).
fn through(b: &ScxBody, tool: &Tool<'_>) -> Result<Option<scx_boolean::Sides>, BooleanError> {
    match with_cx(|cx| scx_boolean::split(&b.body, tool, cx)) {
        Ok(s) if !s.front.is_empty() && !s.back.is_empty() => Ok(Some(s)),
        Ok(_) | Err(BooleanError::Refused(scx_boolean::BooleanRefusal::Split(SplitRefusal::DoesNotDivide))) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `b` split by the faces `faces` of the sheet `s` as they are, sides named by `facing`, where
/// that cuts it through.
fn by_sheet(b: &ScxBody, s: &ScxBody, facing: FaceId, faces: &BTreeSet<FaceId>) -> Result<Option<scx_boolean::Sides>, BackendError> {
    let sub = if faces.len() == s.body.faces().len() { None } else { Some(sub_sheet(&s.body, faces)?) };
    let sheet = sub.as_ref().unwrap_or(&s.body);
    through(b, &Tool::Sheet { sheet, facing }).map_err(|e| scx_error("split by sheet", &e))
}

/// The faces of the sheet `s` joined to `facing` across edges where they meet within
/// [`SMOOTH`] all along (`scx_bodyq::tangent_face_chain_ordered`), `facing` among them. An
/// edge scx cannot settle is refused, never guessed.
fn smooth_run(s: &ScxBody, facing: FaceId) -> Result<BTreeSet<FaceId>, BackendError> {
    let stage = "split: the tool's smooth faces";
    let chain = with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::tangent_face_chain_ordered(&s.body, &[facing], SMOOTH, &mut budget, cx.stop)
    })
    .map_err(|e| failed(stage, e))?;
    if let Some(u) = chain.undecided.first() {
        return Err(match u.why {
            scx_bodyq::Doubt::Unsupported(w) => {
                unported(Gap::ScxRefuses, format!("{stage}: scx_bodyq::tangent_face_chain_ordered cannot read edge {:?} ({w:?})", u.edge))
            }
            scx_bodyq::Doubt::Straddles { at, angle } => {
                failed(stage, format!("edge {:?} meets at the smooth angle itself at {at} ({angle:?}): smooth or creased cannot be told", u.edge))
            }
        });
    }
    Ok(chain.faces.into_iter().collect())
}

/// The faces of the sheet `s` joined to `facing` edge to edge, and their neighbours in turn:
/// the whole sheet the face is part of, however its faces meet.
fn whole_sheet(s: &ScxBody, facing: FaceId) -> BTreeSet<FaceId> {
    let mut next: BTreeMap<FaceId, BTreeSet<FaceId>> = BTreeMap::new();
    for e in s.body.edges() {
        let faces: Vec<FaceId> = e.uses().map(|u| u.face().id()).collect();
        for &f in &faces {
            next.entry(f).or_default().extend(faces.iter().copied().filter(|g| *g != f));
        }
    }
    let mut joined = BTreeSet::from([facing]);
    let mut todo = vec![facing];
    while let Some(f) = todo.pop() {
        for &g in next.get(&f).into_iter().flatten() {
            if joined.insert(g) {
                todo.push(g);
            }
        }
    }
    joined
}

/// The sheet `sheet` with only the faces `keep`: the others gone, with the edges and vertices
/// only they used and the shells left with no face. Every id kept keeps its number.
fn sub_sheet(sheet: &Brep, keep: &BTreeSet<FaceId>) -> Result<Brep, BackendError> {
    let stage = "split: some faces of a sheet";
    let gone: BTreeSet<FaceId> = sheet.faces().map(|f| f.id()).filter(|f| !keep.contains(f)).collect();
    let edges_gone: BTreeSet<EdgeId> = sheet.edges().filter(|e| e.uses().all(|u| gone.contains(&u.face().id()))).map(|e| e.id()).collect();
    let vertices_gone: Vec<VertexId> = sheet.vertices().filter(|v| v.edges().all(|e| edges_gone.contains(&e.id()))).map(|v| v.id()).collect();
    // Faces kept from a solid (a solid tool body's faces picked as a sheet) bound its material on
    // one side; on their own they are a sheet in the void, so both sides take the void side's
    // shell, and the material's shells and region go with no face left on them.
    let solid_side = |s: ShellId| sheet.shell(s).is_some_and(|s| s.region().is_solid());
    let one_sided: Vec<(FaceId, ShellId)> = sheet
        .faces()
        .filter(|f| keep.contains(&f.id()))
        .filter_map(|f| {
            let [front, back] = f.record().sides;
            match (solid_side(front), solid_side(back)) {
                (false, true) => Some((f.id(), front)),
                (true, false) => Some((f.id(), back)),
                _ => None,
            }
        })
        .collect();
    let mut d = sheet.edit();
    for f in &gone {
        d.remove_face(*f);
    }
    for e in edges_gone {
        d.remove_edge(e);
    }
    for v in vertices_gone {
        d.remove_vertex(v);
    }
    for (f, void) in one_sided {
        let rec = d.face_mut(f).ok_or_else(|| failed(stage, "a kept face went missing"))?;
        rec.sides = [void, void];
    }
    let used: BTreeSet<ShellId> = d.faces().flat_map(|f| f.record().sides).collect();
    let shells: Vec<ShellId> = d
        .shells()
        .filter(|s| s.record().wires.is_empty() && s.record().lone_vertices.is_empty())
        .map(|s| s.id())
        .filter(|s| !used.contains(s))
        .collect();
    for s in shells {
        d.remove_shell(s);
    }
    let bounded: BTreeSet<RegionId> = d.shells().map(|s| s.record().region).collect();
    let unbounded: Vec<RegionId> = d.regions().map(|r| r.id()).filter(|r| *r != RegionId::OUTSIDE && !bounded.contains(r)).collect();
    for r in unbounded {
        d.remove_region(r);
    }
    let doc = Document::with_resolution(sheet.resolution());
    d.finish(&doc).map(|(b, _)| b).map_err(|e| failed(stage, e))
}

/// The sheet tool `sheet`'s face `face` names, both checked.
fn sheet_tool(sheet: &dyn HeldBody, face: u64) -> Result<(&ScxBody, FaceId), BackendError> {
    let s = ours(sheet)?;
    let f = scx_face(s, face)?;
    Ok((s, f))
}

pub(crate) fn split_body_by_faces(
    k: &ScxKernel,
    body: &dyn HeldBody,
    sheet: &dyn HeldBody,
    face: u64,
    faces: &[u64],
) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
    let _ = k;
    Some((|| {
        let b = ours(body)?;
        let (s, facing) = sheet_tool(sheet, face)?;
        let mut picked: BTreeSet<FaceId> = faces.iter().map(|&f| scx_face(s, f)).collect::<Result<_, _>>()?;
        picked.insert(facing);
        let sides = by_sheet(b, s, facing, &picked)?.ok_or_else(|| BackendError::Invalid("the tool faces do not cut the body through".into()))?;
        parts(b, sides, false)
    })())
}

pub(crate) fn split_body_by_sheet_where_it_cuts(
    k: &ScxKernel,
    body: &dyn HeldBody,
    sheet: &dyn HeldBody,
    face: u64,
) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
    let _ = k;
    Some((|| {
        let b = ours(body)?;
        let (s, facing) = sheet_tool(sheet, face)?;
        if is_solid(&s.body) {
            return Err(BackendError::Invalid("a solid cannot split as a whole surface body".into()));
        }
        match with_cx(|cx| scx_boolean::split(&b.body, &Tool::Sheet { sheet: &s.body, facing }, cx)) {
            Err(BooleanError::Refused(scx_boolean::BooleanRefusal::Split(SplitRefusal::DoesNotDivide))) => Ok(None),
            Err(e) => Err(scx_error("split by sheet", &e)),
            Ok(sides) => parts(b, sides, false).map(Some),
        }
    })())
}

pub(crate) fn trim_keep(
    k: &ScxKernel,
    body: &dyn HeldBody,
    tool: &HeldSplitTool<'_>,
    keep: solidcraft_kernel_api::TrimKeep<'_>,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = (k, body, tool, keep);
    Some(Err(unported(
        Gap::TrimKeep,
        "trim and keep makes a sheet, and the adapter's exporter (exact.rs) writes solids only; scx_boolean::trim also wants the tool as a sheet Brep \
         (a plane or swept curves made into one) and keeps only the regions the points pick (TrimKeep::Side keeps every piece on a side)",
    )))
}

/// The parts of a split, held, each with its history over `[b]`: the back side's regions
/// first, then the front's, each a body of its own. A tool that leaves one side empty leaves the
/// body whole (with `whole_when_missed`), or is refused.
fn parts(b: &ScxBody, sides: scx_boolean::Sides, whole_when_missed: bool) -> Result<Vec<Arc<dyn HeldBody>>, BackendError> {
    let scx_boolean::Sides { done, front, back } = sides;
    // The two sides are one body here, so a point at which only they touch is none of either part.
    crate::scx::warned::say("split", Some(&b.as_body()), &done.report.warnings, |k| matches!(k, scx_brep::op::WarningKind::Pinched { .. }));
    if front.is_empty() || back.is_empty() {
        if !whole_when_missed {
            return Err(BackendError::Invalid("the tool does not cut the body through".into()));
        }
        return Ok(vec![made(done.body, &done.changes, &[b])?]);
    }
    let doc = Document::with_resolution(done.body.resolution());
    back.iter()
        .chain(&front)
        .map(|&r| {
            let piece = part(&done.body, r, &doc)?;
            made(piece, &done.changes, &[b])
        })
        .collect()
}

/// The solid region `keep` of `body` as a body of its own: every face with `keep` on neither
/// side gone (with the edges and vertices only they used), the other solid regions and the
/// voids they opened to the outside gone, and a face between `keep` and a region gone turned to
/// face the outside. Every id kept keeps its number, so the split's changes still say where
/// each face came from. scx has no call for this (a split holds both sides in one body).
fn part(body: &Brep, keep: RegionId, doc: &Document) -> Result<Brep, BackendError> {
    let stage = "split: one side as a body";
    if body.shells().any(|s| !s.record().wires.is_empty() || !s.record().lone_vertices.is_empty()) {
        return Err(unported(Gap::SheetsAndWires, "split: a body with wire edges or lone vertices (the adapter takes one side out of solids alone)"));
    }
    let region_of = |s: ShellId| body.shell(s).map(|s| s.region().id());
    let kept_face = |f: scx_brep::Face<'_>| f.shell(FaceSide::Front).region().id() == keep || f.shell(FaceSide::Back).region().id() == keep;
    let gone: BTreeSet<FaceId> = body.faces().filter(|f| !kept_face(*f)).map(|f| f.id()).collect();
    // A void region stays (a cavity of `keep`) when no face of it goes.
    let intact = |r: RegionId| -> bool {
        body.region(r)
            .is_some_and(|reg| !reg.is_solid() && !reg.is_outside() && reg.shells().all(|s| s.faces().all(|(f, _)| !gone.contains(&f.id()))))
    };
    // Each kept face side facing a region that goes: to face the outside, in one outside shell
    // per shell of `keep` it pairs with.
    let mut turned: Vec<(FaceId, usize, ShellId)> = Vec::new();
    let mut outer_of: BTreeMap<ShellId, Option<ShellId>> = BTreeMap::new();
    for f in body.faces().filter(|f| !gone.contains(&f.id())) {
        let sides = f.record().sides;
        let Some(k) = (0..2).find(|&i| region_of(sides[i]) == Some(keep)) else { continue };
        let o = 1 - k;
        let Some(other) = region_of(sides[o]) else { continue };
        if other == keep {
            continue;
        }
        let entry = outer_of.entry(sides[k]).or_insert(None);
        if other == RegionId::OUTSIDE {
            entry.get_or_insert(sides[o]);
        } else if !intact(other) {
            turned.push((f.id(), o, sides[k]));
        }
    }
    let mut d = body.edit();
    let mut shell_for: BTreeMap<ShellId, ShellId> = BTreeMap::new();
    // A shell of `keep` that meets the outside nowhere while another of its shells does is a
    // cavity of it (a ball the other side holds inside `keep`): its turned faces bound a new void.
    let meets_outside = outer_of.values().any(Option::is_some);
    for (&kept, outer) in &outer_of {
        if turned.iter().any(|t| t.2 == kept) {
            let s = match outer {
                Some(s) => *s,
                None if meets_outside => {
                    let void = d.add_region(false).map_err(|e| failed(stage, format!("{e:?}")))?;
                    d.add_shell(ShellRecord::new(void)).map_err(|e| failed(stage, format!("{e:?}")))?
                }
                None => d.add_shell(ShellRecord::new(RegionId::OUTSIDE)).map_err(|e| failed(stage, format!("{e:?}")))?,
            };
            shell_for.insert(kept, s);
        }
    }
    for &(f, side, kept) in &turned {
        let s = shell_for.get(&kept).copied().ok_or_else(|| failed(stage, "no outside shell"))?;
        let rec = d.face_mut(f).ok_or_else(|| failed(stage, "a face went missing"))?;
        if let Some(slot) = rec.sides.get_mut(side) {
            *slot = s;
        }
    }
    // Every other face of the outside shells this side's faces now use is gone or kept: a face
    // still facing another outside shell of the same kept shell is moved onto the chosen one.
    for f in body.faces().filter(|f| !gone.contains(&f.id())) {
        let sides = f.record().sides;
        let Some(k) = (0..2).find(|&i| region_of(sides[i]) == Some(keep)) else { continue };
        let o = 1 - k;
        if let Some(&s) = shell_for.get(&sides[k])
            && region_of(sides[o]) == Some(RegionId::OUTSIDE)
            && sides[o] != s
            && let Some(rec) = d.face_mut(f.id())
            && let Some(slot) = rec.sides.get_mut(o)
        {
            *slot = s;
        }
    }
    let edges_gone: Vec<EdgeId> = body.edges().filter(|e| e.uses().all(|u| gone.contains(&u.face().id()))).map(|e| e.id()).collect();
    let edges_gone_set: BTreeSet<EdgeId> = edges_gone.iter().copied().collect();
    let vertices_gone: Vec<VertexId> = body.vertices().filter(|v| v.edges().all(|e| edges_gone_set.contains(&e.id()))).map(|v| v.id()).collect();
    for f in &gone {
        d.remove_face(*f);
    }
    for e in edges_gone {
        d.remove_edge(e);
    }
    for v in vertices_gone {
        d.remove_vertex(v);
    }
    let used: BTreeSet<ShellId> = d.faces().flat_map(|f| f.record().sides).collect();
    let shells: Vec<ShellId> = d.shells().map(|s| s.id()).filter(|s| !used.contains(s)).collect();
    for s in shells {
        d.remove_shell(s);
    }
    let regions: Vec<RegionId> = body.regions().map(|r| r.id()).filter(|&r| r != RegionId::OUTSIDE && r != keep && !intact(r)).collect();
    for r in regions {
        d.remove_region(r);
    }
    let (piece, _) = d.finish(doc).map_err(|e| failed(stage, e))?;
    Ok(piece)
}
