//! Control-net edits: Rebuild Surface (`surface.rebuild`), the B-spline faces of one body refitted
//! to a degree and a number of spans along u and v (`kernel::nets::edit_nets`). The body keeps its
//! name, its faces, edges and their names; the edit is one feature and one undo step.
//!
//! The feature's own evaluation is the one edit: a refusal is the feature's error, which leaves the
//! design as it was and says why (the kernel's message and its stable code), and the reply carries
//! each face's net before and after with the kernel's certified bound, read back from the
//! evaluated state.
//!
//! Picks go into the frame of the body under them as every face command's do (`frames`'s table:
//! Offset Faces, Split Face, Delete Face), so a face of a moved component is found whichever
//! component is active. Which body a point picks is decided where the bodies are shown, among the
//! shown ones, as Control Net Analysis decides it.

use serde_json::Value;
use solidcraft_doc::{BodyName, FacePick, FeatureKind, NetContinuity, NetCounts};
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::features::{add_feature, built_length, in_design_units};
use crate::kernel::nets::NetShape;
use crate::params::{bad, expr, expr_problem};
use crate::schema::control_net::{Uv, body_name};
use crate::schema::net_edits::{
    BODY, CONTINUITY, DEGREE, FACES, MAX_DEGREE, MAX_POINTS, RebuildContinuity, RebuildFace, RebuildParams, RebuildResult, RebuiltEdge, RebuiltFace,
    RebuiltNet, SPANS, TOLERANCE, counts_fit, net_continuity, net_counts, rebuild_faces, tolerance_in_range,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const REBUILD_CONTRACT: TypedContract<RebuildParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("surface.rebuild", "Rebuild Surface", crate::checked!("surface.rebuild", rebuild))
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
         count {u,v}}, after {…}, bound_mm, area_mm2_before, area_mm2_after}] and edges [{edge, kind: \
         free|seam|inner|followed|held, moved_at_most_mm, angle_after_deg (largest normal angle after across its two \
         uses, a closed face's seam included; null for a free edge)}]",
    ))];

/// A net's degree and count for the reply.
fn net(shape: NetShape) -> RebuiltNet {
    RebuiltNet { degree: Uv::from(shape.degree), count: Uv::from(shape.count) }
}

/// The body with a face at `at` among `bodies`, decided on their exact faces, never their
/// display meshes: a body with a face that holds the point (at the body's tolerance,
/// [`solidcraft_doc::appearance::faces_within`]) first, the nearest by mesh among several such;
/// else the body whose exact faces come nearest it within its pick tolerance. A point on a
/// curved face lies off that face's display triangles, so another body's mesh can be nearer it.
/// The meshes only narrow the bodies looked at, to those within twice their pick tolerance (more
/// than any mesh lies off its faces).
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
    // The faces, all on one body. The body is the shown one nearest where the point was picked,
    // so a hidden body never takes the pick, and the point is read in that body's frame: `frames`
    // took it into the frame of the body under it, which can be a hidden one in another frame. A
    // name is looked up in the model, where `model.faces` lists it.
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
                let picked = crate::frames::picked_world(*at, nth);
                let seen = picked.unwrap_or(*at);
                let b = face_near(world.bodies.iter().filter(|b| scoped(b) && s.body_visible(&b.name)), seen)
                    .ok_or_else(|| bad(cmd, format!("no face of a shown body at [{}, {}, {}]", seen.x, seen.y, seen.z)))?;
                let own = match picked {
                    Some(seen) => crate::frames::in_body_frame(s, &b.name, seen).unwrap_or(*at),
                    None => *at,
                };
                (b.name.clone(), b.definition_name().to_owned(), own)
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
                return Err(bad(cmd, format!("all the faces must be on one body: `{first}` and `{shown}`; rebuild each body on its own")));
            }
            Some(_) => {}
            None => owner = Some((shown, model_name)),
        }
        picks.push(at);
    }
    let Some((_, model_name)) = owner else { return Err(bad(cmd, FACES)) };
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
    let mut out = add_feature(s, p, kind)?;
    let id = out.get("feature").and_then(Value::as_u64);
    let report = id
        .and_then(|id| s.model.result(id).and_then(|res| res.state.net_edit_report(id)).cloned())
        .ok_or_else(|| bad(cmd, "the rebuild made no report"))?;
    let after = s.model.state();
    let rebuilt = after.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}` after the rebuild")))?;
    let names = solidcraft_doc::naming::face_names(rebuilt);
    let faces = report
        .faces
        .iter()
        .map(|e| RebuiltFace {
            face: e.face,
            face_name: names.get(e.face).filter(|n| !n.is_empty()).cloned(),
            before: net(e.before),
            after: net(e.after),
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

#[cfg(test)]
#[path = "net_edits_tests.rs"]
mod tests;
