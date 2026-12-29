//! Control-net features: Rebuild Surface (`surface.rebuild`), the B-spline faces of one body
//! refitted to a degree and a number of spans along u and v, Insert Knot (`surface.insert_knot`)
//! and Remove Knots (`surface.remove_knots`), knots put into or taken out of one face's net (each
//! `kernel::nets::edit_nets`), and Convert to NURBS (`surface.convert_to_nurbs`), picked faces of
//! one body put on their exact NURBS forms (`kernel::nets::convert_to_nurbs`), the body keeping its
//! name, its faces, edges and their names in all; and Surface from Net (`surface.from_net`), a new
//! sheet of one face on a B-spline surface given as data (`kernel::nets::sheet_from_net`). Each is
//! one feature and one undo step.
//!
//! Surface from Net takes `model.control_net`'s reply as it prints (`net`), so a face's net read
//! out can be given back. The handler reads and cross-checks the net and keeps it as given: the
//! kernel makes the record spline (clamping by knot insertion, weighted products), and the reply reads back
//! what was built.
//!
//! The feature's own evaluation is the one edit: a refusal is the feature's error, which leaves the
//! design as it was and says why (the kernel's message and its stable code), and the reply carries
//! each face's net before and after with the kernel's certified bound, read back from the
//! evaluated state.
//!
//! Picks go into the frame of the body under them as every face command's do (`frames`'s table:
//! Offset Faces, Split Face, Delete Face), so a face of a moved component is found whichever
//! component is active. Which body a point picks is decided where the bodies are shown, among the
//! shown ones, as Control Net Analysis decides it; a body the command names can be a hidden one.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::{BodyName, FacePick, FeatureKind, KnotDirection, NetContinuity, NetCounts, NetData, NetKnot, NetKnots, NetMadeOn};
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::features::{add_feature, add_feature_local, built_length, in_design_units};
use crate::kernel::nets::NetShape;
use crate::params::{bad, expr, expr_problem};
use crate::schema::control_net::{NetFrame, NetSurface, Uv, body_name};
use crate::schema::net_edits::{
    BODY, CONTINUITY, ConvertParams, ConvertResult, ConvertedFace, DEGREE, DIRECTION, FACE, FACES, FromNetParams, FromNetResult, InsertKnotParams,
    KNOTS, KnotAlong, MAX_DEGREE, MAX_POINTS, NetCreaseReply, RebuildContinuity, RebuildFace, RebuildParams, RebuildResult, RebuiltEdge, RebuiltFace,
    RebuiltNet, RemoveKnotsParams, SPANS, TIMES, TOLERANCE, VALUE, counts_fit, given_net, knot_along, knot_times, knot_value, net_continuity,
    net_counts, net_knots, rebuild_face, rebuild_faces, tolerance_in_range,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const REBUILD_CONTRACT: TypedContract<RebuildParams> = TypedContract::new();
const INSERT_KNOT_CONTRACT: TypedContract<InsertKnotParams> = TypedContract::new();
const REMOVE_KNOTS_CONTRACT: TypedContract<RemoveKnotsParams> = TypedContract::new();

/// The reply's tail every knot edit gives, as `surface.rebuild` words it.
macro_rules! edit_reply_words {
    () => {
        "→ the feature's result, plus body, tolerance_mm, faces [{face, face_name, before {degree {u,v}, count {u,v}, spans {u,v}}, \
         after {…}, bound_mm, area_mm2_before, area_mm2_after}] and edges [{edge, kind: free|seam|inner|followed|held, moved_at_most_mm, \
         angle_after_deg}]"
    };
}
const CONVERT_CONTRACT: TypedContract<ConvertParams> = TypedContract::new();
const FROM_NET_CONTRACT: TypedContract<FromNetParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("surface.from_net", "Surface from Net", crate::checked!("surface.from_net", from_net))
        .begins_edit()
        .icon("surface_fair")
        .contract(&FROM_NET_CONTRACT)
        .output(output_schema_for::<FromNetResult>)
        .params(concat!(
            "net: model.control_net's reply as it prints, or {control_points: [[[x,y,z], …], …] (control_points[i][j] the point of u \
             index i and v index j, mm; at most 65536 in all and 16384 along u or v), degree: {u, v} (1…16), knots?: {u: […], v: […]} \
             (count + degree + 1 each; left out: clamped uniform), distinct_knots?: {u: [{value, multiplicity}], v: […]}, \
             weights?: [[w, …], …] (laid out as the points: a rational surface), frame?: world (default) | component}",
            feature_common_doc!(),
            ". Makes a sheet body of one face on that surface over its whole parameter box: a polynomial net's \
             points and knots, as stored in the active component's frame, are the face's bit for bit, a rational one's stored as x·w (one rounding each); unclamped knots are clamped first by knot insertion, no refit \
             (clamped_input). The sheet faces ∂S/∂u × ∂S/∂v. A crease (an interior knot repeated degree times) is allowed and \
             reported. The net is data, not expressions: it does not follow parameters. Refused with a code: too_many_points, \
             count, degree, knot_count, knots, empty_domain, point (not finite or past 1e9 mm), weight, ragged, knots_too_close, \
             split_knot, knots_disagree (knots and distinct_knots, count or surface not agreeing with the net), net (a field \
             no net has, or of the wrong type), degenerate, internal_pole, invalid_sheet (the body check, which also refuses a \
             net that doubles back on itself). → the feature's result, plus body, face_name, surface, degree {u,v}, count {u,v}, \
             knots {u,v}, clamped_input {u,v}, closed {u,v}, poles [u_min|u_max|v_min|v_max], creases [{direction, value, \
             multiplicity}], kink_findings, faces, edges, vertices, area_mm2, frame",
        )),
    CommandSpec::new("surface.rebuild", "Rebuild Surface", crate::checked!("surface.rebuild", rebuild))
        .begins_edit()
        .icon("surface_fair")
        .contract(&REBUILD_CONTRACT)
        .output(output_schema_for::<RebuildResult>)
        .params(concat!(
            "faces: [[x,y,z] a point on a face | {\"name\": face name from model.faces}] (1…4096, all on one body); \
         body?: name (narrows the picks to its faces); degree: {u, v} (1…16 each); spans: {u, v} (at least 1 each, \
         spans plus degree at most 4096 each way); tolerance: a length, a bare number in the design's unit (0 < t <= 100 mm; \
         inspect.control_net_check's presets: print 0.2 mm, machine 0.05 mm); continuity?: keep (default: an edge that was \
         tangent or curvature continuous stays so) | g0 (position only)",
            feature_common_doc!(),
            ". Refits each picked untrimmed B-spline \
         face to the degree and spans asked for, keeping the body's faces and edges, and refuses where the kernel \
         cannot certify the refit within the tolerance (code past_tolerance), a neighbour that is not rebuilt \
         cannot keep the edge (held_edge), the face is trimmed or no spline (trimmed, not_spline). A face on \
         a rational surface (a revolve, an imported NURBS) is refitted to a non-rational net. → the feature's result, plus body, tolerance_mm, faces [{face, face_name, before {degree {u,v}, \
         count {u,v}, spans {u,v}}, after {…}, bound_mm, area_mm2_before, area_mm2_after}] and edges [{edge, kind: \
         free|seam|inner|followed|held, moved_at_most_mm, angle_after_deg (largest normal angle after across its two \
         uses, a closed face's seam included; null for a free edge)}]",
        )),
    CommandSpec::new("surface.insert_knot", "Insert Knot", crate::checked!("surface.insert_knot", insert_knot_edit))
        .begins_edit()
        .icon("surface_fair")
        .contract(&INSERT_KNOT_CONTRACT)
        .output(output_schema_for::<RebuildResult>)
        .params(concat!(
            "face: [x,y,z] a point on the face | {\"name\": face name}; body?: name; direction: u | v (the knot vector, as \
             model.control_net reads its knots); value: a number on the face's own parameters, strictly inside its knots; \
             times?: 1…16 (default 1; the knot's multiplicity after at most the degree that way)",
            feature_common_doc!(),
            ". Inserts the knot \
             into the untrimmed B-spline face's net (Boehm's insertion): the same surface on more control points, so the \
             face moves by rounding only (bound_mm, certified within the body's tolerance) and every edge is held. Refused \
             for a value at or past the ends (knot_outside, with the ends), past the degree (argument), a rational face (rational: \
             surface.rebuild refits it first), trimmed or no spline. ",
            edit_reply_words!()
        )),
    CommandSpec::new("surface.remove_knots", "Remove Knots", crate::checked!("surface.remove_knots", remove_knots_edit))
        .begins_edit()
        .icon("surface_fair")
        .contract(&REMOVE_KNOTS_CONTRACT)
        .output(output_schema_for::<RebuildResult>)
        .params(concat!(
            "face: [x,y,z] a point on the face | {\"name\": face name}; body?: name; tolerance: a length, a bare number in \
             the design's unit (0 < t <= 100 mm); knots?: [{direction: u | v, value, times?: 1…16}] (1…64; absent: every \
             knot removable within the tolerance, the removable_knots inspect.control_net_check reports); continuity?: \
             keep (default) | g0",
            feature_common_doc!(),
            ". Removes knots from the untrimmed B-spline face's net, keeping the body's faces and \
             edges. With no knots given and none removable the body is left as it is, with a warning. Refused where the kernel \
             cannot certify the face within the tolerance (past_tolerance, with the bound it reached), a knot named is not \
             one of the face's (not_a_knot, with the nearest; knot_outside, with the ends), a neighbour cannot keep the edge \
             (held_edge) or the face is rational (rational: surface.rebuild refits it first). ",
            edit_reply_words!()
        )),
    CommandSpec::new("surface.convert_to_nurbs", "Convert to NURBS", crate::checked!("surface.convert_to_nurbs", convert))
        .begins_edit()
        .icon("surface_fair")
        .contract(&CONVERT_CONTRACT)
        .output(output_schema_for::<ConvertResult>)
        .params(concat!(
            "faces: [[x,y,z] a point on a face | {\"name\": face name from model.faces}] (1…4096, all on one body); \
             body?: name (narrows the picks to its faces)",
            feature_common_doc!(),
            ". Puts each picked plane, cylinder, cone, sphere or torus \
             face on its exact NURBS form (rational for the round ones): the body keeps its faces, edges and names and every \
             point stays where it was, so model.control_net, inspect.control_net_check and the net edits read it. The net \
             is the one model.control_net gives with edit: true and surface.edit_face moves with freeform: true, so an \
             edit saved on it holds. A plane with a hole, with other than three or four edges, whose outline folds that \
             net, with an edge the net doesn't follow at the edge's own pace within its tolerance (an arc cut from a \
             longer arc), or with two edges that run on smoothly at a corner (a round end, a slot, a corner within half a degree \
             of straight: the body check refuses that net) is instead put on the rectangle around it, trimmed; a round face that is only a part of its \
             surface (the wall of a hole cut by a longer tool) stays trimmed too. The reply says so (trimmed: true): the net \
             edits refuse such a face, and so does a surface.edit_face later in the timeline (code trimmed). \
             solid.offset_face doesn't move a converted flat face yet, and solid.shell refuses one with three edges as a wall: \
             do those before the conversion. A face already on a B-spline surface is left \
             as it is (the feature's warning says how many); a blend or sweep face is refused (code definition), and so is a \
             conversion whose body would fail the body check where it passed before (code check). A later \
             feature that makes the body again (a thicken, a boolean, a net edit) can put a converted cylinder back on its \
             cylinder: the shape stays exact, but its control net no longer reads (surface.edit_face takes it with \
             freeform: true). → the feature's result, plus body and \
             faces [{face, face_name, was (plane, cylinder, …), now (spline | rational_spline), already, exact (always \
             true: no fit, no point moved), trimmed (true: the net edits refuse the face), degree {u,v}, spans {u,v}, area_mm2_before, area_mm2_after}]",
        )),
];

/// The net `shape` for the reply, its spans read from `body`, whose face `face` is on it.
fn net(shape: NetShape, body: &solidcraft_kernel::Body, face: usize) -> RebuiltNet {
    let read = crate::kernel::nets::face_net(body, face, crate::kernel::nets::MAX_NET_POINTS);
    RebuiltNet { degree: Uv::from(shape.degree), count: Uv::from(shape.count), spans: read.ok().map(|n| Uv::from(n.spans())) }
}

/// The body with a face at `at` among `bodies`, decided on their exact faces, never their
/// display meshes: a body with a face that holds the point (at the body's tolerance,
/// [`solidcraft_doc::appearance::faces_within`]) first, the nearest exactly among several such;
/// else the body whose exact faces come nearest it within its pick tolerance. A point on a
/// curved face lies off that face's display triangles, so another body's mesh can be nearer it.
/// The initial nearest-face query narrows the bodies looked at to those within twice their
/// pick tolerance, on their exact surfaces and trims.
pub(crate) fn face_near<'a>(bodies: impl Iterator<Item = &'a solidcraft_doc::ModelBody>, at: Vec3) -> Option<&'a solidcraft_doc::ModelBody> {
    use solidcraft_doc::appearance::{faces_within, nearest_face, pick_tolerance};
    let near: Vec<(f64, &solidcraft_doc::ModelBody)> = bodies
        .filter_map(|b| {
            let (d, _) = nearest_face(b, at)?;
            (d <= 2.0 * pick_tolerance(b)).then_some((d, b))
        })
        .collect();
    let holding = near.iter().filter(|(_, b)| !faces_within(b, at, b.body.tolerance()).is_empty()).min_by(|x, y| x.0.total_cmp(&y.0));
    if let Some(&(_, b)) = holding {
        return Some(b);
    }
    let p = [at.x, at.y, at.z];
    near.into_iter()
        .filter_map(|(_, b)| {
            let faces: Vec<usize> = (0..b.body.face_count()).collect();
            let d = b.body.closest_to_point(&faces, &[], p).ok().flatten()?.distance;
            (d <= pick_tolerance(b)).then_some((d, b))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, b)| b)
}

/// The model name of the body `frames` took the command's `nth` pick seen at `at` to, in whose frame
/// `at` is; `None` where it took it to none, or to another than the `body` named. A name stands for
/// one placement of a part placed more than once, and only `frames` knows which: the command is
/// given the part's own name for each of them.
pub(super) fn taken_to(body: &str, at: Vec3, nth: usize) -> Option<String> {
    crate::frames::picked_nth(at, nth)?.into_iter().next().filter(|own| own == body)
}

/// Where the placed body `shown` (its world name) stands; `None` for a body with no frame.
pub(super) fn placed_frame(s: &Session, shown: &str) -> Option<solidcraft_doc::Mat> {
    s.body_frames().iter().find(|(w, _, _)| w == shown).map(|(_, _, m)| *m)
}

/// The placed body a pick is on ([`picked_body`]).
pub(super) struct PickedBody {
    /// Its name as the messages give it.
    pub shown: String,
    /// Its name in the model.
    pub model_name: String,
    /// The pick in its frame.
    pub at: Vec3,
    /// Where it stands: the frame of the placement whose face was found, which isn't always the
    /// one the command named. `None` for a body with no frame.
    pub frame: Option<solidcraft_doc::Mat>,
}

/// The body the command's `nth` pick seen at `at` is on, as shown in `world`. With `body` named it
/// is the placement of that name, hidden or not, where that one has a face there ([`taken_to`]):
/// another placement can have a face at the same point. Else it is the shown body with a face there
/// ([`face_near`]), so a hidden body never takes a pick meant for what is on screen; with `body`
/// named only the placements of that part count. Where no shown one is there either, a hidden one is
/// taken only by its name: the part's own name (`Bar`) is every placement's, that of a further
/// placement (`Bar (Part:2)`) only its own.
pub(super) fn picked_body(
    s: &Session,
    cmd: &str,
    world: &solidcraft_doc::ModelState,
    model: &solidcraft_doc::ModelState,
    body: Option<&str>,
    at: Vec3,
    nth: usize,
) -> Result<PickedBody> {
    let named = body.and_then(|name| taken_to(name, at, nth));
    if let Some(own) = named.filter(|own| face_near(model.body(own).into_iter(), at).is_some()) {
        return Ok(PickedBody { shown: own.clone(), model_name: own, at, frame: crate::frames::picked_frame_nth(at, nth) });
    }
    let picked = crate::frames::picked_world(at, nth);
    let seen = picked.unwrap_or(at);
    let scoped = || world.bodies.iter().filter(|b| body.is_none_or(|n| b.name == n || b.definition_name() == n));
    let shown = || scoped().filter(|b| s.body_visible(&b.name));
    let b = match (face_near(shown(), seen), body) {
        (Some(b), _) => b,
        (None, Some(name)) => {
            let placement = crate::frames::named_placement(name);
            let named = scoped().filter(|b| placement.as_ref().is_none_or(|n| b.name == *n));
            face_near(named, seen).ok_or_else(|| no_face_near(cmd, scoped(), Some(placement.as_deref().unwrap_or(name)), seen))?
        }
        (None, None) => return Err(no_face_near(cmd, shown(), None, seen)),
    };
    let own = picked.and_then(|seen| crate::frames::in_body_frame(s, &b.name, seen)).unwrap_or(at);
    Ok(PickedBody { shown: b.name.clone(), model_name: b.definition_name().to_owned(), at: own, frame: placed_frame(s, &b.name) })
}

/// Why no face of `bodies` was found at `at` ([`face_near`]): a mesh body is there, which has no
/// faces and is named with the way on (#38985), or there is nothing. `body` is the name they were
/// narrowed to; without one they are the shown bodies.
fn no_face_near<'a>(cmd: &str, bodies: impl Iterator<Item = &'a solidcraft_doc::ModelBody>, body: Option<&str>, at: Vec3) -> crate::EngineError {
    use solidcraft_doc::appearance::{nearest_face, pick_tolerance};
    let mesh = bodies
        .filter(|b| b.body.is_mesh())
        .filter_map(|b| nearest_face(b, at).filter(|(d, _)| *d <= pick_tolerance(b)).map(|(d, _)| (d, b)))
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let of = body.map_or_else(|| "a shown body".to_owned(), |name| format!("`{name}`"));
    match mesh {
        Some((_, b)) => mesh_has_no_faces(cmd, &b.name),
        None => bad(cmd, format!("no face of {of} at [{}, {}, {}]", at.x, at.y, at.z)),
    }
}

/// The refusal of a face picked on the mesh body `name`.
pub(super) fn mesh_has_no_faces(cmd: &str, name: &str) -> crate::EngineError {
    bad(cmd, format!("`{name}` is a mesh body, which has no faces to edit; use Convert Mesh on it first"))
}

/// The model name of the one body `faces` are on (`body` narrows the picks to its faces) and the
/// point of each pick in that body's frame, refused in `cmd`'s words (`verb` says what is done to
/// each body). `picked_body` finds the body for a point, which is then read in that body's frame. A
/// name is looked up in the model, where `model.faces` lists it.
fn picked_on_one_body(s: &Session, cmd: &str, body: Option<&str>, faces: &[RebuildFace], verb: &str) -> Result<(String, Vec<Vec3>)> {
    let world = s.world_state()?;
    let model = s.model.state();
    let scoped = |b: &solidcraft_doc::ModelBody| body.is_none_or(|n| b.name == n || b.definition_name() == n);
    if let Some(name) = body
        && !world.bodies.iter().any(&scoped)
    {
        return Err(bad(cmd, super::no_body(name, world.bodies.iter().map(|b| b.name.as_str()))));
    }
    let mut owner: Option<(String, String)> = None;
    let mut picks: Vec<Vec3> = Vec::with_capacity(faces.len());
    for (i, face) in faces.iter().enumerate() {
        let (shown, model_name, at) = match face {
            RebuildFace::Point(at) => {
                // the same point given earlier in this call was another pick seen there
                let nth = faces.iter().take(i).filter(|f| matches!(f, RebuildFace::Point(p) if p == at)).count();
                let b = picked_body(s, cmd, &world, &model, body, *at, nth)?;
                (b.shown, b.model_name, b.at)
            }
            RebuildFace::Name(name) => {
                let hit = solidcraft_doc::naming::locate_one(&model, body, name).map_err(|why| bad(cmd, why))?;
                let b = model.bodies.get(hit.body).ok_or_else(|| bad(cmd, format!("no face is named `{name}`")))?;
                let at = solidcraft_doc::naming::named_face_point(&model, Some(b.name.as_str()), name).map_err(|why| bad(cmd, why))?;
                (b.name.clone(), b.name.clone(), at)
            }
        };
        match &owner {
            Some((first, own)) if *own != model_name => {
                return Err(bad(cmd, format!("all the faces must be on one body: `{first}` and `{shown}`; {verb} each body on its own")));
            }
            Some(_) => {}
            None => owner = Some((shown, model_name)),
        }
        picks.push(at);
    }
    let Some((_, model_name)) = owner else { return Err(bad(cmd, FACES)) };
    Ok((model_name, picks))
}

/// The reply of a net edit added as feature `out`: each edited face's nets, bound and areas, and
/// each edge's kind, read back from the evaluated state (`mb`: the body before). One kept in its
/// failed state ([`Session::set_keep_failed_features`]) says why in `error` and edited none.
fn edit_reply(s: &mut Session, cmd: &str, mut out: Value, model_name: String, mb: &solidcraft_doc::ModelBody, tolerance_mm: f64) -> Result<Value> {
    let report = if out.get("error").is_some_and(|why| !why.is_null()) {
        crate::kernel::nets::NetEdited { faces: Vec::new(), edges: Vec::new() }
    } else {
        out.get("feature")
            .and_then(Value::as_u64)
            .and_then(|id| s.model.result(id).and_then(|res| res.state.net_edit_report(id)).cloned())
            .ok_or_else(|| bad(cmd, "the edit made no report"))?
    };
    let after = s.model.state();
    let rebuilt = after.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}` after the edit")))?;
    let names = solidcraft_doc::naming::face_names(rebuilt);
    let faces = report
        .faces
        .iter()
        .map(|e| RebuiltFace {
            face: e.face,
            face_name: names.get(e.face).filter(|n| !n.is_empty()).cloned(),
            before: net(e.before, &mb.body, e.face),
            after: net(e.after, &rebuilt.body, e.face),
            bound_mm: e.bound,
            area_mm2_before: super::measure_exact::face_area(&mb.body, e.face),
            area_mm2_after: super::measure_exact::face_area(&rebuilt.body, e.face),
        })
        .collect::<Vec<_>>();
    let edges = report
        .edges
        .iter()
        .map(|e| RebuiltEdge { edge: e.edge, kind: e.kind.code().to_owned(), moved_at_most_mm: e.moved_at_most, angle_after_deg: e.angle_after_deg })
        .collect::<Vec<_>>();
    let json = |v: serde_json::Result<Value>| v.map_err(|e| EngineError::Other(e.to_string()));
    if let Some(o) = out.as_object_mut() {
        o.insert("body".into(), Value::String(model_name));
        o.insert("tolerance_mm".into(), json(serde_json::to_value(tolerance_mm))?);
        o.insert("faces".into(), json(serde_json::to_value(faces))?);
        o.insert("edges".into(), json(serde_json::to_value(edges))?);
    }
    Ok(out)
}

/// `surface.rebuild`: the picked faces of one body rebuilt to `degree` and `spans` within
/// `tolerance`.
fn rebuild(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.rebuild";
    // Every parameter is read, and refused with its own message, before the model is.
    let body = body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let faces = rebuild_faces(p.get("faces")).ok_or_else(|| bad(cmd, FACES))?;
    let degree = net_counts(p.get("degree"), 1..=MAX_DEGREE).ok_or_else(|| bad(cmd, DEGREE))?;
    let spans = net_counts(p.get("spans"), 1..=MAX_POINTS).filter(|sp| counts_fit(sp, &degree)).ok_or_else(|| bad(cmd, SPANS))?;
    let continuity = net_continuity(p.get("continuity")).ok_or_else(|| bad(cmd, CONTINUITY))?;
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => return Err(bad(cmd, TOLERANCE)),
        given => expr(p, "tolerance").ok_or_else(|| bad(cmd, format!("`tolerance` {}", expr_problem(given))))?,
    };
    super::features::typed(&tolerance).map_err(|e| bad(cmd, format!("tolerance: {e}")))?;
    let (model_name, picks) = picked_on_one_body(s, cmd, body, &faces, "rebuild")?;
    let model = s.model.state();
    let kind = FeatureKind::SurfaceRebuild {
        body: BodyName::from(model_name.clone()),
        faces: picks.into_iter().map(FacePick).collect(),
        degree: NetCounts { u: degree.u, v: degree.v },
        spans: NetCounts { u: spans.u, v: spans.v },
        tolerance,
        continuity: match continuity {
            RebuildContinuity::Keep => NetContinuity::Keep,
            RebuildContinuity::G0 => NetContinuity::G0,
        },
        keeps_directions: true,
    };
    // The feature as it will be evaluated: its picks in the active component's frame, its bare
    // lengths in the design's unit.
    let mut probe = kind.clone();
    super::component::to_active_frame(s, &mut probe);
    in_design_units(s, &mut probe);
    let FeatureKind::SurfaceRebuild { faces: local, tolerance: written, .. } = &probe else {
        return Err(bad(cmd, "the rebuild was not made"));
    };
    let tolerance_mm = built_length(s, written.as_str()).map_err(|err| bad(cmd, format!("tolerance: {err}")))?;
    if !tolerance_in_range(tolerance_mm) {
        return Err(bad(cmd, TOLERANCE));
    }
    let mb = model.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}`")))?.clone();
    // every pick on a face of the body, named in the command's own words before the feature runs
    for pick in local {
        solidcraft_doc::appearance::one_face_at(&mb, pick.0)
            .map_err(|held| bad(cmd, solidcraft_doc::appearance::one_face_problem(&model_name, pick.0, &held)))?;
    }
    // The feature's own evaluation is the one edit: its report is read back from the evaluated
    // state, and a refusal is the feature's error.
    let out = add_feature(s, p, kind)?;
    edit_reply(s, cmd, out, model_name, &mb, tolerance_mm)
}

/// The design's knot vector for the command's.
fn knot_direction(along: KnotAlong) -> KnotDirection {
    match along {
        KnotAlong::U => KnotDirection::U,
        KnotAlong::V => KnotDirection::V,
    }
}

/// The face a knot edit picks (`face`, narrowed by `body`), found as Rebuild Surface finds its
/// faces: the body's model name and the pick in that body's frame.
fn knot_face(s: &mut Session, cmd: &str, p: &Value) -> Result<(String, FacePick)> {
    let body = body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let face = p.get("face").and_then(rebuild_face).ok_or_else(|| bad(cmd, FACE))?;
    let (model_name, picks) = picked_on_one_body(s, cmd, body, std::slice::from_ref(&face), "edit")?;
    let at = picks.first().copied().ok_or_else(|| bad(cmd, FACE))?;
    Ok((model_name, FacePick(at)))
}

/// A knot edit added as one feature, and its reply. The feature as it will be evaluated (its pick
/// in the active component's frame, its bare lengths in the design's unit) has its pick checked
/// on one face of the body and a removal's tolerance in range before it runs; an insertion is
/// held to the body's own tolerance. A refusal is the feature's error and adds nothing. The net
/// the knots were read on is kept with the feature (`made_on`), so a later evaluation finds their
/// direction where an edit upstream swapped the face's u and v.
fn add_knot_edit(s: &mut Session, cmd: &str, p: &Value, model_name: String, mut kind: FeatureKind) -> Result<Value> {
    let mut probe = kind.clone();
    super::component::to_active_frame(s, &mut probe);
    in_design_units(s, &mut probe);
    let (face, written) = match &probe {
        FeatureKind::SurfaceInsertKnot { face, .. } => (face.0, None),
        FeatureKind::SurfaceRemoveKnots { face, tolerance, .. } => (face.0, Some(tolerance.clone())),
        _ => return Err(bad(cmd, "the knot edit was not made")),
    };
    let before = s.model.state();
    let mb = before.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}`")))?.clone();
    let fi = solidcraft_doc::appearance::one_face_at(&mb, face)
        .map_err(|held| bad(cmd, solidcraft_doc::appearance::one_face_problem(&model_name, face, &held)))?;
    // A face with no net of its own is refused by the feature, in the kernel's words.
    if let Ok(net) = crate::kernel::nets::face_net(&mb.body, fi, usize::MAX) {
        match &mut kind {
            FeatureKind::SurfaceInsertKnot { made_on, .. } => *made_on = NetMadeOn::of(&s.doc, &before, &mb, fi, face, &net),
            FeatureKind::SurfaceRemoveKnots { knots, made_on, .. } if !knots.is_empty() => {
                *made_on = Some(NetMadeOn::of(&s.doc, &before, &mb, fi, face, &net))
            }
            _ => {}
        }
    }
    let tolerance_mm = match written {
        Some(t) => {
            let mm = built_length(s, t.as_str()).map_err(|err| bad(cmd, format!("tolerance: {err}")))?;
            if !tolerance_in_range(mm) {
                return Err(bad(cmd, TOLERANCE));
            }
            mm
        }
        None => mb.body.tolerance(),
    };
    let out = add_feature(s, p, kind)?;
    edit_reply(s, cmd, out, model_name, &mb, tolerance_mm)
}

/// `surface.insert_knot`: a knot inserted into one face's net.
fn insert_knot_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.insert_knot";
    // Every parameter is read, and refused with its own message, before the model is.
    let direction = knot_along(p.get("direction")).ok_or_else(|| bad(cmd, DIRECTION))?;
    let value = knot_value(p.get("value")).ok_or_else(|| bad(cmd, VALUE))?;
    let times = knot_times(p.get("times")).ok_or_else(|| bad(cmd, TIMES))?;
    let (model_name, face) = knot_face(s, cmd, p)?;
    let kind = FeatureKind::SurfaceInsertKnot {
        body: BodyName::from(model_name.clone()),
        face,
        direction: knot_direction(direction),
        value,
        times,
        // read by `add_knot_edit`, as a removal's
        made_on: NetMadeOn::default(),
    };
    add_knot_edit(s, cmd, p, model_name, kind)
}

/// `surface.remove_knots`: knots removed from one face's net within a tolerance.
fn remove_knots_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.remove_knots";
    let knots = net_knots(p.get("knots")).ok_or_else(|| bad(cmd, KNOTS))?;
    let continuity = net_continuity(p.get("continuity")).ok_or_else(|| bad(cmd, CONTINUITY))?;
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => return Err(bad(cmd, TOLERANCE)),
        given => expr(p, "tolerance").ok_or_else(|| bad(cmd, format!("`tolerance` {}", expr_problem(given))))?,
    };
    let (model_name, face) = knot_face(s, cmd, p)?;
    let kind = FeatureKind::SurfaceRemoveKnots {
        body: BodyName::from(model_name.clone()),
        face,
        knots: knots.into_iter().map(|(along, value, times)| NetKnot { direction: knot_direction(along), value, times }).collect(),
        made_on: None,
        tolerance,
        continuity: match continuity {
            RebuildContinuity::Keep => NetContinuity::Keep,
            RebuildContinuity::G0 => NetContinuity::G0,
        },
    };
    add_knot_edit(s, cmd, p, model_name, kind)
}

/// What a face whose control net read gave `read` is on: `spline` or `rational_spline`, or the
/// kind of surface that has no net of its own; `None` for a net too large to read, or a face that
/// does not read.
fn surface_of(read: &std::result::Result<crate::kernel::nets::FaceNet, crate::kernel::nets::NetRefused>) -> Option<&'static str> {
    use crate::kernel::nets::NetRefused;
    match read {
        Ok(net) if net.rational => Some("rational_spline"),
        Ok(_) => Some("spline"),
        Err(NetRefused::NotSpline { kind }) => Some(kind),
        Err(_) => None,
    }
}

/// Whether a face whose net read gave `read` is on a B-spline surface: its net read, or it is a
/// B-spline whose net is only too large to show. The conversion leaves such a face as it is, so
/// the reply's `already` does not hang on the size cap of `surface_of`'s read.
fn on_spline<T>(read: &std::result::Result<T, crate::kernel::nets::NetRefused>) -> bool {
    matches!(read, Ok(_) | Err(crate::kernel::nets::NetRefused::TooLarge { .. }))
}

/// `surface.convert_to_nurbs`: the picked faces of one body put on their exact NURBS forms.
fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::kernel::nets::{MAX_NET_POINTS, face_net};
    let cmd = "surface.convert_to_nurbs";
    // Every parameter is read, and refused with its own message, before the model is.
    let body = body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let faces = rebuild_faces(p.get("faces")).ok_or_else(|| bad(cmd, FACES))?;
    let (model_name, picks) = picked_on_one_body(s, cmd, body, &faces, "convert")?;
    let model = s.model.state();
    let kind = FeatureKind::SurfaceConvertToNurbs { body: BodyName::from(model_name.clone()), faces: picks.into_iter().map(FacePick).collect() };
    // The feature as it will be evaluated: its picks in the active component's frame.
    let mut probe = kind.clone();
    super::component::to_active_frame(s, &mut probe);
    let FeatureKind::SurfaceConvertToNurbs { faces: local, .. } = &probe else {
        return Err(bad(cmd, "the conversion was not made"));
    };
    let mb = model.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}`")))?.clone();
    // every pick on a face of the body, named in the command's own words before the feature runs
    let mut picked: Vec<usize> = Vec::new();
    for pick in local {
        let face = solidcraft_doc::appearance::one_face_at(&mb, pick.0)
            .map_err(|held| bad(cmd, solidcraft_doc::appearance::one_face_problem(&model_name, pick.0, &held)))?;
        if !picked.contains(&face) {
            picked.push(face);
        }
    }
    let mut out = add_feature(s, p, kind)?;
    let after = s.model.state();
    let converted = after.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}` after the conversion")))?;
    let names = solidcraft_doc::naming::face_names(converted);
    let faces = picked
        .iter()
        .map(|&face| {
            let now = face_net(&converted.body, face, MAX_NET_POINTS);
            ConvertedFace {
                face,
                face_name: names.get(face).filter(|n| !n.is_empty()).cloned(),
                was: surface_of(&face_net(&mb.body, face, MAX_NET_POINTS)).map(str::to_owned),
                now: surface_of(&now).map(str::to_owned),
                // a net of one point is never one: a B-spline face is read as too large at once
                already: on_spline(&face_net(&mb.body, face, 1)),
                exact: true,
                trimmed: now.as_ref().ok().map(|n| n.trimmed),
                degree: now.as_ref().ok().map(|n| n.degree.into()),
                spans: now.as_ref().ok().map(|n| n.spans().into()),
                area_mm2_before: super::measure_exact::face_area(&mb.body, face),
                area_mm2_after: super::measure_exact::face_area(&converted.body, face),
            }
        })
        .collect::<Vec<_>>();
    let json = |v: serde_json::Result<Value>| v.map_err(|e| EngineError::Other(e.to_string()));
    if let Some(o) = out.as_object_mut() {
        o.insert("body".into(), Value::String(model_name));
        o.insert("faces".into(), json(serde_json::to_value(faces))?);
    }
    Ok(out)
}

/// `surface.from_net`: a new sheet of one face on the net given. The net is kept as given (in the
/// active component's frame: a `world` net is taken into it as any new feature's geometry is, a
/// `component` net is already there); the feature's own evaluation is the one sheet made, and
/// the reply reads back what was built.
fn from_net(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.from_net";
    let net = given_net(p.get("net")).map_err(|why| bad(cmd, why.to_string()))?;
    let data = NetData {
        degree: NetCounts { u: net.degree.u, v: net.degree.v },
        knots: net.knots.clone().map(|[u, v]| NetKnots { u, v }),
        control_points: net.control_points.iter().map(|row| row.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect()).collect(),
        weights: net.weights.clone(),
    };
    let kind = FeatureKind::SurfaceFromNet { net: Arc::new(data) };
    let mut out = match net.frame {
        NetFrame::World => add_feature(s, p, kind)?,
        NetFrame::Component => add_feature_local(s, p, kind)?,
    };
    let id = out.get("feature").and_then(Value::as_u64);
    let sheet = id
        .and_then(|id| s.model.result(id).and_then(|res| res.state.net_sheet_report(id)).cloned())
        .ok_or_else(|| bad(cmd, "the sheet made no report"))?;
    let name = out
        .get("created_bodies")
        .and_then(Value::as_array)
        .and_then(|b| b.first())
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| bad(cmd, "the sheet made no body"))?;
    let after = s.model.state();
    let made = after.body(&name).ok_or_else(|| bad(cmd, format!("no body `{name}` after the sheet")))?;
    let face_name = solidcraft_doc::naming::face_names(made).first().filter(|n| !n.is_empty()).cloned();
    let creases = sheet
        .creases
        .iter()
        .map(|c| NetCreaseReply { direction: if c.direction == 0 { "u" } else { "v" }.to_owned(), value: c.value, multiplicity: c.multiplicity })
        .collect::<Vec<_>>();
    let json = |v: serde_json::Result<Value>| v.map_err(|e| EngineError::Other(e.to_string()));
    let area = super::measure_exact::face_area(&made.body, 0);
    if let Some(o) = out.as_object_mut() {
        o.insert("body".into(), Value::String(name.clone()));
        o.insert("face_name".into(), json(serde_json::to_value(face_name))?);
        let surface = if sheet.rational { NetSurface::RationalSpline } else { NetSurface::Spline };
        o.insert("surface".into(), json(serde_json::to_value(surface))?);
        o.insert("degree".into(), json(serde_json::to_value(Uv::from(sheet.degree)))?);
        o.insert("count".into(), json(serde_json::to_value(Uv::from(sheet.count)))?);
        o.insert("knots".into(), json(serde_json::to_value(Uv::from(sheet.knots.clone())))?);
        o.insert("clamped_input".into(), json(serde_json::to_value(Uv::from(sheet.clamped_input)))?);
        o.insert("closed".into(), json(serde_json::to_value(Uv::from(sheet.closed)))?);
        o.insert("poles".into(), json(serde_json::to_value(sheet.poles.iter().map(|side| side.code()).collect::<Vec<_>>()))?);
        o.insert("creases".into(), json(serde_json::to_value(creases))?);
        o.insert("kink_findings".into(), Value::from(sheet.kink_findings));
        o.insert("faces".into(), Value::from(1u64));
        o.insert("edges".into(), Value::from(sheet.edges));
        o.insert("vertices".into(), Value::from(sheet.vertices));
        o.insert("area_mm2".into(), json(serde_json::to_value(area))?);
        o.insert("frame".into(), json(serde_json::to_value(net.frame))?);
        // What the net's description of its face says to tell the user, after the call's own.
        if !net.warnings.is_empty() {
            let list = o.entry("param_warnings").or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = list {
                list.extend(net.warnings.iter().cloned().map(Value::String));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "net_edits_tests.rs"]
mod tests;
