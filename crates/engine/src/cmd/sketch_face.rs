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
    capture_attempt(s, value, cmd, false, index, false, None)
}

/// [`capture`], with the plane's origin at the middle of the face (its area centroid) instead of
/// where the world origin falls on it: what Offset Plane builds on. Attached, the origin follows
/// the face's middle as the face changes ([`PlaneRef::Face`]'s `centred`); fixed, it stays where
/// the middle is now.
pub(in crate::cmd) fn capture_centred(s: &Session, value: &Value, cmd: &str) -> Result<PlaneRef> {
    capture_attempt(s, value, cmd, false, IndexMode::Exact, true, None)
}

/// [`capture`] for a tool that takes a face as a plane of its own (a draft's plane, the plane a
/// revolve turns to) and took any flat face before it followed one (#39321): a face that cannot
/// keep an attachment still gives its plane, fixed where the face is now, with a note that says so.
pub(in crate::cmd) fn capture_or_fixed(s: &Session, value: &Value, cmd: &str) -> Result<(PlaneRef, Option<&'static str>)> {
    // An edit picks on the design before the feature, where the face can have another index.
    let index = if s.redefining.is_some() { IndexMode::MayBeStale } else { IndexMode::Exact };
    let refused = match capture_with(s, value, cmd, index) {
        Ok(plane) => return Ok((plane, None)),
        Err(refused) => refused,
    };
    let mut fixed = value.clone();
    if let Some(pick) = fixed.as_object_mut() {
        pick.insert("fixed".into(), Value::Bool(true));
    }
    match capture_with(s, &fixed, cmd, index) {
        Ok(plane) => Ok((plane, Some("the picked face can't be found again when the model changes, so its plane stays where the face is now"))),
        Err(_) => Err(refused),
    }
}

/// Internal face-profile compatibility only; never exposed as a command parameter. `clicked` is
/// where the user picked the face, in its body's own coordinates, when `value` has another point of it.
pub(in crate::cmd) fn capture_internal(s: &Session, value: &Value, cmd: &str, clicked: Option<cad_values::Vec3>) -> Result<PlaneRef> {
    capture_attempt(s, value, cmd, true, IndexMode::Exact, false, clicked)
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

/// The message when no face of the picked body that holds the picked point carries the picked
/// index. A pick by its point alone that no face holds says where it is instead.
const NO_SUCH_FACE: &str = "the selected planar face no longer exists; choose another face or an explicit fixed plane";

/// No face holds the picked point (or carries the picked index): the one refusal a stale face
/// index is retried after, told apart from every other by its type. Holds the refusal.
struct NoSuchFace(crate::EngineError);

/// A sketch on a face is built where the design has the face. On the copy that a flexible
/// occurrence of a linked subassembly has in another pose than its linked design was saved in,
/// that is not where the face is shown, so the sketch would not be on the face picked.
const POSED: &str = "that face is inside a flexible occurrence of a linked subassembly that does not stand as its design has it: make the occurrence rigid (component.link_mode) first, or sketch in the linked design";

/// The refusal of a pick at `point` that two flat faces hold, the first of body `first` and the
/// second of body `second` (world names): it names the bodies and the way out. Two bodies hold a
/// face at one point where they touch flush, as the halves of a split do at their cut.
fn ambiguous_pick(point: cad_values::Vec3, first: &str, second: &str) -> String {
    let at = format!("[{}, {}, {}]", point.x, point.y, point.z);
    if first == second {
        format!("the face pick {at} is ambiguous: it is on two faces of {first}, where they meet; pick a point inside one of them")
    } else {
        format!(
            "the face pick {at} is ambiguous: it is on a face of {first} and a face of {second}; give the pick the `body` and face `index` of the one to use"
        )
    }
}

/// The refusal of a pick at `at` whose face index `requested` is not a face holding the point:
/// the faces that do hold it, each with its body, so the index isn't read as a lost face. A pick
/// by its point alone drops `body` too: the two go together.
fn wrong_index(requested: usize, at: String, holding: &[(String, usize)]) -> String {
    let faces = holding.iter().map(|(body, index)| format!("face {index} of {body}")).collect::<Vec<_>>().join(", ");
    format!(
        "face index {requested} is not the face at {at}, which is on {faces}; give that body and index, or, where the command takes a point alone, leave out both `body` and `index`"
    )
}

fn capture_attempt(
    s: &Session,
    value: &Value,
    cmd: &str,
    internal: bool,
    index: IndexMode,
    centred: bool,
    clicked: Option<cad_values::Vec3>,
) -> Result<PlaneRef> {
    let NoSuchFace(refused) = match capture_impl(s, value, cmd, internal, true, centred, clicked)? {
        Ok(plane) => return Ok(plane),
        Err(none) => none,
    };
    // A face index counts faces of the body as the picker showed it, which can be the finished
    // design, while a sketch attaches to the design before itself (Redefine Sketch Plane): a
    // feature after the sketch can add or remove faces, so the same face has another index here.
    // Only a caller that says so retries by the point on the same body, and the retry's own
    // refusal is the answer (two faces holding the point are refused as ambiguous).
    if index == IndexMode::MayBeStale && value.get("index").is_some() {
        return capture_impl(s, value, cmd, internal, false, centred, clicked)?.map_err(|NoSuchFace(error)| error);
    }
    Err(refused)
}

/// Finds the one planar face a pick names, among the placements that show it, and gives the
/// plane to sketch on in the active component's frame: attached to the face, which it then
/// follows, or with `fixed` as the plane is now. `internal` lets a face that cannot keep an
/// attachment through without one, for `capture_internal` alone. `centred` puts the origin at the
/// face's middle ([`capture_centred`]). `clicked` is as in [`capture_internal`].
fn capture_impl(
    s: &Session,
    value: &Value,
    cmd: &str,
    internal: bool,
    use_index: bool,
    centred: bool,
    clicked: Option<cad_values::Vec3>,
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
    // The world name of the chosen face's body, for the refusal of a second face at the point.
    let mut chosen_name: Option<String> = None;
    // A face holds the picked point but has no exact plane: a curved face (or a flat one the kernel does not know as a plane), not a missing one.
    let mut curved = false;
    // The first body whose faces the kernel could not be asked, for when no other body has the face.
    let mut unread: Option<String> = None;
    // A flat face that a default placement cannot anchor: refused only when no other face is chosen.
    let mut needs_fixed: Option<String> = None;
    // A mesh body holds the picked point (or was named explicitly): it has no exact planar faces.
    let mut mesh_body: Option<String> = None;
    // The faces holding the point whose index isn't the one asked for, with their body's world
    // name: a pick whose index names another face is told which face the point is on.
    let mut elsewhere: Vec<(String, usize)> = Vec::new();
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
            if body.body.is_mesh() {
                if requested_body.is_some() || solidcraft_doc::construct::lies_on_mesh(body, local_point) {
                    mesh_body.get_or_insert_with(|| doc.world_body_name(&state, &body.name, component, &path));
                }
                continue;
            }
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
                    elsewhere.push((doc.world_body_name(&state, &body.name, component, &path), index));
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
                let world_name = doc.world_body_name(&state, &body.name, component, &path);
                if let Some(first) = &chosen_name {
                    return Err(bad(cmd, ambiguous_pick(point, first, &world_name)));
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
                chosen = Some((body, index, path.clone(), picked, clicked.unwrap_or(local_point)));
                chosen_name = Some(world_name);
            }
        }
    }
    let Some((body, index, path, plane, local_click)) = chosen else {
        if let Some(message) = needs_fixed {
            return Err(bad(cmd, message));
        }
        if curved {
            return Err(bad(cmd, "the selected face is curved or is not an exact plane; choose a flat face or an explicit fixed plane"));
        }
        if let Some(name) = mesh_body {
            return Err(bad(
                cmd,
                format!(
                    "`{name}` is a mesh body and has no exact planar faces; convert it to a solid with Convert Mesh (`mesh.convert`) first, or choose a flat face on a solid"
                ),
            ));
        }
        if let Some(why) = unread {
            return Err(bad(cmd, format!("face capture: {why}")));
        }
        // A pick by its point alone that no face holds was picked off every face, not lost.
        let at = format!("[{}, {}, {}]", point.x, point.y, point.z);
        let missing = match (requested_index, requested_body) {
            (Some(requested), _) if !elsewhere.is_empty() => wrong_index(requested, at, &elsewhere),
            (Some(_), _) => NO_SUCH_FACE.to_string(),
            (None, Some(body)) => format!("no face of {body} is at {at}; pick a point on one of its flat faces, or a plane"),
            (None, None) => format!("no face of a body is at {at}; pick a point on a flat face, or a plane"),
        };
        return Ok(Err(NoSuchFace(bad(cmd, missing))));
    };
    // The face, or the component the sketch would be made in, is where an exploded view shows
    // it, which is not where the design has it (#31065).
    refuse_exploded(s, path.iter().chain(&author_path), cmd)?;
    if fixed {
        return Ok(Ok(PlaneRef::Custom { plane }));
    }
    let at = apply_point(&author_inverse, point);
    let name = body.picked_face_name(index, local_click);
    let anchor = match doc.capture_face_anchor_at((&state, local_click), body, index, &plane, &path, s.active_component, &author_path) {
        Ok(mut anchor) => {
            solidcraft_doc::Document::hold_to_bend(&mut anchor, &state, body, index);
            Some(Box::new(anchor))
        }
        Err(solidcraft_doc::DocError::Invalid(message))
            if internal
                && matches!(
                    message.as_str(),
                    "this face has no exact planar source; choose a fixed plane instead"
                        | "this face has no supported construction certificate; choose a fixed plane instead"
                ) =>
        {
            // An exploded view's entry that got this far moves nothing (a zero move): no position
            // to capture, and Capture Position would not take it.
            if path.iter().any(|id| s.pending_moves.contains_key(id) && !view_entry(s, *id) && !author_path.contains(id)) {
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

/// Occurrence `id`'s entry of `pending_moves` is an exploded view's placement, not a move of the
/// user's own: still the one `explode.show` put there ([`Session::uncaptured_moves`]).
pub(crate) fn view_entry(s: &Session, id: u64) -> bool {
    s.pending_moves.get(&id).is_some_and(|m| s.exploded.get(&id) == Some(m))
}

/// Occurrence `id` is shown by an exploded view elsewhere than the design places it: its entry of
/// `pending_moves` is the view's ([`view_entry`]) and differs from the design's placement. A part
/// the view lists with no move (the middle of an automatic view, a zero move) stands where the
/// design has it.
fn shown_only(s: &Session, id: u64) -> bool {
    view_entry(s, id)
        && s.pending_moves.get(&id).is_some_and(|m| s.doc.occurrences.iter().find(|o| o.id == id).is_none_or(|o| !same_place(&o.transform, m)))
}

/// Two placements are the same place within the model's tolerances: the translations within
/// [`solidcraft_geom::LINEAR_TOL`], the axes within [`solidcraft_doc::ROTATION_TOLERANCE`]. An
/// automatic exploded view leaves the part it does not move with a rounding residue, and a joint
/// solve under a shown view works the view's entries out again with rounding (`joints.rs`, where
/// a shown entry follows the part the solve moves) (#31065).
pub(crate) fn same_place(a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat) -> bool {
    a.iter().zip(b).enumerate().all(|(row, (a, b))| {
        let tolerance = if row == 3 { solidcraft_geom::LINEAR_TOL } else { solidcraft_doc::ROTATION_TOLERANCE };
        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tolerance)
    })
}

/// Refuses a face pick when one of the occurrences `ids` is where an exploded view shows it,
/// which is not where the design has it, in the words Pattern, Mirror and body copy refuse such a
/// source with (`features::shown_as_placed`). Unlike them, a part the view lists with no move
/// (a zero move, the middle of an automatic view) is not refused here: it stands where the design
/// has it.
fn refuse_exploded<'a>(s: &Session, ids: impl IntoIterator<Item = &'a u64>, cmd: &str) -> Result<()> {
    let Some(id) = ids.into_iter().copied().find(|id| shown_only(s, *id)) else {
        return Ok(());
    };
    let name = s.doc.occurrences.iter().find(|o| o.id == id).map_or_else(|| id.to_string(), |o| o.name.clone());
    let view = crate::cmd::motion::exploded_view_placing(s, id)
        .map_or_else(|| "an exploded view".to_string(), |v| format!("the exploded view `{}`", v.name));
    // Showing the design assembled keeps the moves not captured yet (`explode.show` with no view),
    // so that is the one advice, with or without such a move.
    Err(bad(cmd, format!("`{name}` is shown in {view}: show it assembled (explode.show with no view) first")))
}

pub(in crate::cmd) fn capture_positions(s: &mut Session, plane: &PlaneRef) -> Result<()> {
    let mut involved = std::collections::BTreeSet::new();
    if let Some(anchor) = anchor(plane) {
        involved.extend(anchor.path.iter().copied());
        involved.extend(anchor.author_path.iter().copied());
    } else {
        involved.extend(s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(s.active_component)));
    }
    // An exploded view's placements are display only: they are never written into the design.
    // A backstop: a face pick is refused before this (`capture_impl`), but a caller may pass a
    // plane captured earlier.
    refuse_exploded(s, &involved, "sketch attachment")?;
    // A view's entry that gets this far moves nothing (a zero move, with its rounding residue): it
    // is left to the view, never written into the design.
    let changes: Vec<_> =
        involved.into_iter().filter(|id| !view_entry(s, *id)).filter_map(|id| s.pending_moves.get(&id).copied().map(|matrix| (id, matrix))).collect();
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
