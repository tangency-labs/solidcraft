//! Exact planar face capture for sketch attachment. World labels are lookup keys only.
use crate::params::{bad, vec3};
use crate::{Result, Session};
use cad_values::Plane;
use serde_json::Value;
use solidcraft_doc::{EmbossFace, PlaneRef, apply_point, apply_vector, mat_inverse, mat_mul};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::SketchPlane;

pub(in crate::cmd) fn is_face(p: &Value) -> bool {
    p.get("plane").and_then(|plane| plane.get("face")).is_some()
}

/// What a pick's face `index` means to [`capture_with`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::cmd) enum IndexMode {
    /// The index names a face of the body as it is where the sketch attaches: a point on another
    /// face is refused, never attached to silently.
    Exact,
    /// The index was read off the finished design, where a feature after the sketch may have
    /// numbered the faces differently (Redefine Sketch Plane): when no face of the body has that
    /// index at the picked point, the point alone names the face on that body.
    MayBeStale,
}

pub(in crate::cmd) fn capture(s: &Session, value: &Value, cmd: &str) -> Result<PlaneRef> {
    capture_with(s, value, cmd, IndexMode::Exact)
}

/// [`capture`], with how the pick's face index is read.
pub(in crate::cmd) fn capture_with(s: &Session, value: &Value, cmd: &str, index: IndexMode) -> Result<PlaneRef> {
    capture_attempt(s, value, cmd, false, index, false)
}

/// [`capture`], with the plane's origin at the middle of the face (its area centroid) instead of
/// where the world origin falls on it: what Offset Plane builds on. Attached, the origin follows
/// the face's middle as the face changes ([`PlaneRef::Face`]'s `centred`); fixed, it stays where
/// the middle is now.
pub(in crate::cmd) fn capture_centred(s: &Session, value: &Value, cmd: &str) -> Result<PlaneRef> {
    capture_attempt(s, value, cmd, false, IndexMode::Exact, true)
}

/// Internal face-profile compatibility only; never exposed as a command parameter.
pub(in crate::cmd) fn capture_internal(s: &Session, value: &Value, cmd: &str) -> Result<PlaneRef> {
    capture_attempt(s, value, cmd, true, IndexMode::Exact, false)
}

/// A planar face pick `{face, fixed?, body?, index?, path?}` as [`capture`] reads it before it
/// looks at the design.
pub(crate) struct FacePickForm<'a> {
    /// The picked point, in world coordinates.
    pub point: cad_values::Vec3,
    /// Keep the plane as it is now instead of following the face.
    pub fixed: bool,
    /// The exact pick: the world body and the face's index, given together.
    pub body: Option<&'a str>,
    pub index: Option<usize>,
    /// The occurrence path of the body's placement.
    pub path: Option<Vec<u64>>,
}

/// What [`capture`] reads `value` as, or its message for the first key it refuses, in the order
/// `face`, `fixed`, `body`, `index`, the two together, then `path`.
pub(crate) fn face_pick_form(value: &Value) -> std::result::Result<FacePickForm<'_>, &'static str> {
    let point = value
        .get("face")
        .and_then(vec3)
        .filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        .ok_or("face point must be three finite world coordinates")?;
    let fixed = match value.get("fixed") {
        None => false,
        Some(Value::Bool(fixed)) => *fixed,
        _ => return Err("fixed must be a boolean"),
    };
    let body = match value.get("body") {
        None => None,
        Some(Value::String(body)) if !body.is_empty() => Some(body.as_str()),
        _ => return Err("body must be the picked world body name"),
    };
    let index = match value.get("index") {
        None => None,
        Some(value) => Some(value.as_u64().and_then(|index| usize::try_from(index).ok()).ok_or("index must be a nonnegative face index")?),
    };
    if body.is_some() != index.is_some() {
        return Err("an exact face pick requires both body and index");
    }
    let path = match value.get("path") {
        None => None,
        Some(value) => Some(
            value
                .as_array()
                .filter(|path| path.len() <= 64)
                .ok_or("path must contain at most64 occurrence ids")?
                .iter()
                .map(|id| id.as_u64().filter(|id| *id != 0).ok_or("path ids must be nonzero integers"))
                .collect::<std::result::Result<Vec<_>, _>>()?,
        ),
    };
    Ok(FacePickForm { point, fixed, body, index, path })
}

/// The message when no face holds the picked point (and, given, carries the picked index).
const NO_SUCH_FACE: &str = "the selected planar face no longer exists; choose another face or an explicit fixed plane";

/// No face holds the picked point (or carries the picked index): the one refusal a stale face
/// index is retried after, told apart from every other by its type. Holds the refusal.
struct NoSuchFace(crate::EngineError);

/// A sketch on a face is built where the design has the face. On the copy that a flexible
/// occurrence of a linked subassembly has in another pose than its linked design was saved in,
/// that is not where the face is shown, so the sketch would not be on the face picked.
const POSED: &str = "that face is inside a flexible occurrence of a linked subassembly that does not stand as its design has it: make the occurrence rigid (component.link_mode) first, or sketch in the linked design";

fn capture_attempt(s: &Session, value: &Value, cmd: &str, internal: bool, index: IndexMode, centred: bool) -> Result<PlaneRef> {
    let NoSuchFace(refused) = match capture_impl(s, value, cmd, internal, true, centred)? {
        Ok(plane) => return Ok(plane),
        Err(none) => none,
    };
    // A face index counts faces of the body as the picker showed it, which can be the finished
    // design, while a sketch attaches to the design before itself (Redefine Sketch Plane): a
    // feature after the sketch can add or remove faces, so the same face has another index here.
    // Only a caller that says so retries by the point on the same body, and the retry's own
    // refusal is the answer (two faces holding the point are refused as ambiguous).
    if index == IndexMode::MayBeStale && value.get("index").is_some() {
        return capture_impl(s, value, cmd, internal, false, centred)?.map_err(|NoSuchFace(error)| error);
    }
    Err(refused)
}

/// Finds the one planar face a pick names, among the placements that show it, and gives the
/// plane to sketch on in the active component's frame: attached to the face, which it then
/// follows, or with `fixed` as the plane is now. `internal` lets a face that cannot keep an
/// attachment through without one, for `capture_internal` alone. `centred` puts the origin at the
/// face's middle ([`capture_centred`]).
fn capture_impl(
    s: &Session,
    value: &Value,
    cmd: &str,
    internal: bool,
    use_index: bool,
    centred: bool,
) -> Result<std::result::Result<PlaneRef, NoSuchFace>> {
    let FacePickForm { point, fixed, body: requested_body, index: requested_index, path: requested_path } =
        face_pick_form(value).map_err(|why| bad(cmd, why))?;
    let requested_index = requested_index.filter(|_| use_index);
    let state = s.model.state();
    let doc = s.placed_document();
    let author_path = s.active_occurrence_path.clone().unwrap_or_else(|| doc.first_path(s.active_component));
    let author_frame = EmbossFace::component_frame(&doc, s.active_component, &author_path)?;
    let author_inverse = mat_inverse(&author_frame).ok_or_else(|| bad(cmd, "invalid sketch author frame"))?;
    let selected_path = requested_path
        .clone()
        .or_else(|| requested_body.and_then(|name| state.body(name)).map(|body| doc.first_path(doc.model_body_component(body))));
    let placements = if let Some(path) = selected_path {
        let component = path
            .last()
            .and_then(|id| doc.occurrences.iter().find(|occurrence| occurrence.id == *id))
            .map(|occurrence| occurrence.component)
            .unwrap_or(0);
        let frame = EmbossFace::component_frame(&doc, component, &path)?;
        if doc.path_is_posed(&path) {
            return Err(bad(cmd, POSED));
        }
        vec![(component, path, frame)]
    } else {
        // Every placement, where the world shows it: the pick is a point on what is seen.
        crate::cmd::component::properties::placements(&doc, cmd)?
    };
    let mut by_component: std::collections::BTreeMap<u64, Vec<_>> = std::collections::BTreeMap::new();
    for body in &state.bodies {
        by_component.entry(doc.model_body_component(body)).or_default().push(body);
    }
    let mut chosen = None;
    // A face holds the picked point but has no exact plane: a curved face (or a flat one the kernel does not know as a plane), not a missing one.
    let mut curved = false;
    // The first body whose faces the kernel could not be asked, for when no other body has the face.
    let mut unread: Option<String> = None;
    // A flat face that a default placement cannot anchor: refused only when no other face is chosen.
    let mut needs_fixed: Option<String> = None;
    let mut work = state.bodies.len().saturating_add(doc.occurrences.len());
    for (component, path, placement) in placements {
        let Some(bodies) = by_component.get(&component) else {
            continue;
        };
        for body in bodies {
            if let Some(source) = requested_body.and_then(|name| state.body(name))
                && source.name != body.name
            {
                continue;
            }
            work = work.saturating_add(1);
            if let Some(requested) = requested_body {
                work = work.saturating_add(doc.occurrences.len()).saturating_add(state.bodies.len()).saturating_add(path.len());
                if work > 2_000_000 {
                    return Err(bad(cmd, "face capture work limit exceeded; supply exact path"));
                }
                if requested != doc.world_body_name(&state, &body.name, component, &path) {
                    continue;
                }
            }
            let frame = doc.model_body_offset(body).map(|offset| mat_mul(&placement, offset)).unwrap_or(placement);
            let inverse = mat_inverse(&frame).ok_or_else(|| bad(cmd, "invalid selected face frame"))?;
            let local_point = apply_point(&inverse, point);
            let tolerance = (body.body.size() * 1e-4).max(1e-5);
            // The cost of asking a body for its faces grows with their number (a large body of
            // B-spline faces is the slow case), so each body is charged by its faces.
            work = work.saturating_add(body.body.face_count());
            if work > 2_000_000 {
                return Err(bad(cmd, "face capture work limit exceeded; use an exact body and face index"));
            }
            // A face of a sheet metal body attaches as every body's does, by the model's name for
            // the face, in the frame the sheet gives it (a panel's: its flat pattern's, see
            // `ModelBody::sketch_frame`). The faces holding the point are the body's own exact
            // faces: each is within the model tolerance of the point by its distance to the
            // trimmed face (its edges and rims, never display triangles), so nothing is meshed to
            // find them. A body with no exact faces (a mesh body) holds none; a body whose faces
            // the kernel cannot be asked is passed over, so it does not stop a face of another
            // body from being captured.
            let holding = match body.body.faces_within(local_point, tolerance) {
                Ok(holding) => holding,
                Err(why) => {
                    unread.get_or_insert_with(|| why.to_string());
                    continue;
                }
            };
            work = work.saturating_add(holding.len());
            for (index, _) in holding {
                if requested_index.is_some_and(|requested| requested != index) {
                    continue;
                }
                let known = if fixed {
                    body.body.planar_face(index).or_else(|| body.body.face_plane(index))
                } else {
                    body.body.face_plane(index).or_else(|| body.body.planar_face(index))
                };
                // A blend or a revolution the kernel finds flat is a plane too, as New Sketch's
                // picker takes it (`Body::sketch_plane_of_face`); the other faces are as before.
                let exact_plane = match known {
                    Some(plane) => plane,
                    None => match body.body.sketch_plane_of_face(index) {
                        SketchPlane::Flat(plane) => {
                            // A default placement anchors to the face's history, which a flat blend
                            // or revolution gives no exact anchor for; a fixed plane takes the plane.
                            if !fixed {
                                needs_fixed
                                    .get_or_insert_with(|| "this face is flat but has no exact plane it can follow; use a fixed plane".to_string());
                                continue;
                            }
                            plane
                        }
                        SketchPlane::NotFlat => {
                            curved = true;
                            continue;
                        }
                        SketchPlane::Undecided => {
                            unread.get_or_insert_with(|| "the kernel could not decide this face just now".to_string());
                            continue;
                        }
                    },
                };
                let normal = exact_plane.normal();
                let on_plane = exact_plane.origin;
                if chosen.is_some() {
                    return Err(bad(cmd, "face point is ambiguous; pick an exact body and face index"));
                }
                if doc.path_is_posed(&path) {
                    return Err(bad(cmd, POSED));
                }
                let relative = mat_mul(&author_inverse, &frame);
                let normal = apply_vector(&relative, normal).normalized().ok_or_else(|| bad(cmd, "invalid planar face normal"))?;
                let on_plane = apply_point(&relative, on_plane);
                // The frame the body gives the face (a sheet's panel: its flat pattern's), else one
                // through the face.
                let picked = match body.sketch_frame(index).filter(|_| !fixed) {
                    Some(own) => Plane::new(apply_point(&relative, own.origin), apply_vector(&relative, own.x), apply_vector(&relative, own.y)),
                    None => Plane::from_normal(normal * on_plane.dot(normal), normal),
                }
                .ok_or_else(|| bad(cmd, "invalid selected planar face"))?;
                // The face's middle, on its plane; the axes stay as the face gives them.
                let picked = match centred.then(|| solidcraft_doc::face_anchor::face_centroid(body, &[index])).flatten() {
                    Some(middle) => {
                        let middle = apply_point(&relative, middle);
                        Plane::new(picked.to_world(picked.to_local(middle)), picked.x, picked.y)
                            .ok_or_else(|| bad(cmd, "invalid selected planar face"))?
                    }
                    None => picked,
                };
                chosen = Some((body, index, path.clone(), picked, component, relative));
            }
        }
    }
    let Some((body, index, path, plane, component, relative)) = chosen else {
        if let Some(message) = needs_fixed {
            return Err(bad(cmd, message));
        }
        if curved {
            return Err(bad(cmd, "the selected face is curved or is not an exact plane; choose a flat face or an explicit fixed plane"));
        }
        if let Some(why) = unread {
            return Err(bad(cmd, format!("face capture: {why}")));
        }
        return Ok(Err(NoSuchFace(bad(cmd, NO_SUCH_FACE))));
    };
    // The point is on the face where the world shows it. An exploded view's placements are
    // display only ([`Session::uncaptured_moves`]), so the plane is taken, and the attachment
    // made, where the design places the face: hiding the view keeps the sketch on it (#31065).
    let design = to_design_frame(s, body, component, &path, &author_path, &relative, cmd)?;
    let (doc, plane, at) = match &design {
        Some((design, to_design)) => {
            let plane = solidcraft_doc::map_plane(to_design, &plane).ok_or_else(|| bad(cmd, "invalid selected planar face"))?;
            (&**design, plane, apply_point(to_design, apply_point(&author_inverse, point)))
        }
        None => (&*doc, plane, apply_point(&author_inverse, point)),
    };
    if fixed {
        return Ok(Ok(PlaneRef::Custom { plane }));
    }
    let name = solidcraft_doc::naming::face_names(body).get(index).cloned();
    let anchor = match doc.capture_face_anchor(body, index, &plane, &path, s.active_component, &author_path) {
        Ok(anchor) => Some(Box::new(anchor)),
        Err(solidcraft_doc::DocError::Invalid(message))
            if internal
                && matches!(
                    message.as_str(),
                    "this face has no exact planar source; choose a fixed plane instead"
                        | "this face has no supported construction certificate; choose a fixed plane instead"
                ) =>
        {
            if path.iter().any(|id| s.pending_moves.contains_key(id) && !shown_only(s, *id) && !author_path.contains(id)) {
                return Err(bad(cmd, "capture the source occurrence position before generating a legacy face profile across components"));
            }
            None
        }
        Err(solidcraft_doc::DocError::Invalid(message))
            if matches!(
                message.as_str(),
                "this face has no exact planar source; choose a fixed plane instead"
                    | "this face has no supported construction certificate; choose a fixed plane instead"
            ) =>
        {
            return Err(bad(
                cmd,
                "this face can't keep an attachment: its history can't tell it apart from other faces (an edit reshaped it, \
                 or more than one face could claim its name). \
                 Pick another face, or use a fixed plane here (add \"fixed\": true to the face pick), which won't follow later changes to the face",
            ));
        }
        Err(error) => return Err(bad(cmd, format!("{error}; choose a supported exact face or add \"fixed\": true to the face pick"))),
    };
    Ok(Ok(PlaneRef::Face { plane, at, name, anchor, centred }))
}

/// The sole durable face attachment beneath an offset/angle wrapper.
pub(in crate::cmd) fn anchor(mut plane: &PlaneRef) -> Option<&solidcraft_doc::FaceAnchor> {
    loop {
        match plane {
            PlaneRef::Offset { base, .. } | PlaneRef::ThroughPoint { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::Flipped { base, .. } => {
                plane = base
            }
            PlaneRef::Face { anchor, .. } => return anchor.as_deref(),
            _ => return None,
        }
    }
}

pub(in crate::cmd) fn anchor_mut(mut plane: &mut PlaneRef) -> Option<&mut solidcraft_doc::FaceAnchor> {
    loop {
        match plane {
            PlaneRef::Offset { base, .. } | PlaneRef::ThroughPoint { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::Flipped { base, .. } => {
                plane = base
            }
            PlaneRef::Face { anchor, .. } => return anchor.as_deref_mut(),
            _ => return None,
        }
    }
}

/// Occurrence `id` is placed by an exploded view alone: its entry of `pending_moves` is still the
/// view's ([`Session::uncaptured_moves`]), display only.
fn shown_only(s: &Session, id: u64) -> bool {
    s.pending_moves.get(&id).is_some_and(|m| s.exploded.get(&id) == Some(m))
}

/// A point picked on what the world shows, as the world point that the active component's frame
/// ([`Session::active_component_frame`], which has the view) turns into a point of the design: on
/// a body an exploded view places, the same point of that body where the design has it. A point
/// on no such body is left where it is. For a second pick that goes with a face capture, such as
/// the point an Offset Plane passes through (#31065).
pub(in crate::cmd) fn shown_point_in_design(s: &Session, at: cad_values::Vec3, cmd: &str) -> Result<cad_values::Vec3> {
    if !s.pending_moves.keys().any(|id| shown_only(s, *id)) {
        return Ok(at);
    }
    let (shown, design) = (s.placed_document(), s.design_document());
    let world = s.world_state()?;
    let paths = solidcraft_doc::world_body_paths(&s.doc, &s.model.state());
    let on_body = world.bodies.iter().zip(&paths).find(|(body, path)| {
        let tolerance = (body.body.size() * 1e-4).max(1e-5);
        path.iter().any(|id| shown_only(s, *id)) && body.body.faces_within(at, tolerance).is_ok_and(|holding| !holding.is_empty())
    });
    let at = match on_body {
        Some((body, path)) => {
            let from = EmbossFace::component_frame(&shown, body.component, path)?;
            let to = EmbossFace::component_frame(&design, body.component, path)?;
            let inverse = mat_inverse(&from).ok_or_else(|| bad(cmd, "invalid picked body frame"))?;
            apply_point(&mat_mul(&to, &inverse), at)
        }
        None => at,
    };
    let author_path = s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(s.active_component));
    if !author_path.iter().any(|id| shown_only(s, *id)) {
        return Ok(at);
    }
    let author_shown = EmbossFace::component_frame(&shown, s.active_component, &author_path)?;
    let author_design = EmbossFace::component_frame(&design, s.active_component, &author_path)?;
    let inverse = mat_inverse(&author_design).ok_or_else(|| bad(cmd, "invalid sketch author frame"))?;
    Ok(apply_point(&mat_mul(&author_shown, &inverse), at))
}

/// The design ([`Session::design_document`]) and the matrix from the active component's frame as
/// the world shows it to the same frame as the design has it, for points on the body at `path`:
/// `None` when the two agree, that is when no exploded view places the author's or the face's
/// occurrences ([`Session::uncaptured_moves`]). `relative` is the body's shown frame in the
/// author's shown frame.
fn to_design_frame<'a>(
    s: &'a Session,
    body: &solidcraft_doc::ModelBody,
    component: u64,
    path: &[u64],
    author_path: &[u64],
    relative: &solidcraft_doc::Mat,
    cmd: &str,
) -> Result<Option<(std::borrow::Cow<'a, solidcraft_doc::Document>, solidcraft_doc::Mat)>> {
    if !path.iter().chain(author_path).any(|id| shown_only(s, *id)) {
        return Ok(None);
    }
    let design = s.design_document();
    let design_ref: &solidcraft_doc::Document = &design;
    let placement = EmbossFace::component_frame(design_ref, component, path)?;
    let frame = design_ref.model_body_offset(body).map(|offset| mat_mul(&placement, offset)).unwrap_or(placement);
    let author = EmbossFace::component_frame(design_ref, s.active_component, author_path)?;
    let author_inverse = mat_inverse(&author).ok_or_else(|| bad(cmd, "invalid sketch author frame"))?;
    let shown_inverse = mat_inverse(relative).ok_or_else(|| bad(cmd, "invalid selected face frame"))?;
    let to_design = mat_mul(&mat_mul(&author_inverse, &frame), &shown_inverse);
    Ok(Some((design, to_design)))
}

pub(in crate::cmd) fn capture_positions(s: &mut Session, plane: &PlaneRef) -> Result<()> {
    let mut involved = std::collections::BTreeSet::new();
    if let Some(anchor) = anchor(plane) {
        involved.extend(anchor.path.iter().copied());
        involved.extend(anchor.author_path.iter().copied());
    } else {
        involved.extend(s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(s.active_component)));
    }
    // Only the design's own moves ([`Session::uncaptured_moves`]): an exploded view's
    // placements are display only (#31065).
    let changes: Vec<_> =
        involved.into_iter().filter(|id| !shown_only(s, *id)).filter_map(|id| s.pending_moves.get(&id).copied().map(|matrix| (id, matrix))).collect();
    for (id, matrix) in &changes {
        let occurrence = s
            .doc_mut()
            .occurrences
            .iter_mut()
            .find(|occurrence| occurrence.id == *id)
            .ok_or_else(|| bad("sketch attachment", "pending author/source path disappeared"))?;
        let prev = occurrence.transform;
        occurrence.transform = *matrix;
        occurrence.adjust_base_for_direct_move(&prev, matrix);
    }
    for (id, _) in changes {
        s.clear_pending_move(id);
    }
    Ok(())
}

/// The component and placement (occurrence path, empty for the design) whose body a face pick
/// `value` lies on: the pick's `path`, else its `body`'s first placement, else the exact
/// attachment `captured` from it. `None` when none of them names one (a sheet metal panel
/// face picked by its point alone, or a fixed plane picked by its point alone).
pub(in crate::cmd) fn pick_owner(s: &Session, value: &Value, captured: &PlaneRef, cmd: &str) -> Result<Option<(u64, Vec<u64>)>> {
    let form = face_pick_form(value).map_err(|why| bad(cmd, why))?;
    if let Some(path) = form.path {
        if path.is_empty() {
            return Ok(Some((0, path)));
        }
        let component = s.occurrence_placement(&path)?.component;
        return Ok(Some((component, path)));
    }
    if let Some(body) = form.body {
        let state = s.model.state();
        let doc = s.placed_document();
        return Ok(state.body(body).map(|body| doc.model_body_component(body)).map(|component| (component, doc.first_path(component))));
    }
    Ok(anchor(captured).map(|anchor| (anchor.component, anchor.path.clone())))
}

#[cfg(test)]
#[path = "sketch_face_tests.rs"]
mod tests;
