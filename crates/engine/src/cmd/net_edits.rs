//! Control-net edits: Rebuild Surface (`surface.rebuild`), the B-spline faces of one body refitted
//! to a degree and a number of spans along u and v (`kernel::nets::edit_nets`). The body keeps its
//! name, its faces, edges and their names; the edit is one feature and one undo step.
//!
//! The handler runs the kernel's edit once on the body before the feature, so a refusal leaves the
//! design as it was and says why (the kernel's message and its stable code), and the reply carries
//! each face's net before and after with the kernel's certified bound. The feature then makes the
//! same edit as the design rebuilds.

use serde_json::Value;
use solidcraft_doc::{BodyName, FacePick, FeatureKind, NetContinuity, NetCounts};
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::features::{add_feature, built_length, in_design_units};
use crate::kernel::nets::{Continuity, EditLimits, FaceEdit, NetEdit, NetShape};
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
    .icon("spline_cv")
    .contract(&REBUILD_CONTRACT)
    .output(output_schema_for::<RebuildResult>)
    .params(
        "faces: [[x,y,z] a point on a face | {\"name\": face name from model.faces}] (1…10000, all on one body); \
         body?: name (narrows the picks to its faces); degree: {u, v} (1…16 each); spans: {u, v} (at least 1 each, \
         spans plus degree at most 4096 each way); tolerance: mm or a length expression (0 < t <= 100; \
         inspect.control_net_check's presets: print 0.2, machine 0.05); continuity?: keep (default: an edge that was \
         tangent or curvature continuous stays so) | g0 (position only); name?. Refits each picked B-spline face to \
         the degree and spans asked for, keeping its edges and trim, and refuses unless the kernel's certified bound \
         of how far the face moved is within the tolerance (code past_tolerance), a neighbour that is not rebuilt \
         cannot keep the edge (held_edge), the face is trimmed, rational or no spline (trimmed, rational, \
         not_spline). → the feature's result, plus body, tolerance_mm, faces [{face, face_name, before {degree {u,v}, \
         count {u,v}}, after {…}, bound_mm, area_mm2_before, area_mm2_after}] and edges [{edge, kind: \
         free|seam|inner|followed|held, moved_at_most_mm}]",
    )];

/// A net's degree and count for the reply.
fn net(shape: NetShape) -> RebuiltNet {
    RebuiltNet { degree: Uv::from(shape.degree), count: Uv::from(shape.count) }
}

/// The body and the face at `at` among `bodies`, within each body's pick tolerance.
fn face_near<'a>(bodies: impl Iterator<Item = &'a solidcraft_doc::ModelBody>, at: Vec3) -> Option<&'a solidcraft_doc::ModelBody> {
    bodies
        .filter_map(|b| {
            let (d, _) = solidcraft_doc::appearance::nearest_face(b, at)?;
            (d <= solidcraft_doc::appearance::pick_tolerance(b)).then_some((d, b))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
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
    // The faces, found where the caller sees them; all on one body.
    let world = s.world_state()?;
    if let Some(name) = body
        && world.body(name).is_none()
    {
        return Err(bad(cmd, super::no_body(name, world.bodies.iter().map(|b| b.name.as_str()))));
    }
    let mut owner: Option<(String, String)> = None;
    let mut picks: Vec<Vec3> = Vec::with_capacity(faces.len());
    for face in &faces {
        let (b, at) = match face {
            RebuildFace::Point(at) => {
                let b = face_near(world.bodies.iter().filter(|b| body.is_none_or(|n| b.name == n)), *at)
                    .ok_or_else(|| bad(cmd, format!("no face at [{}, {}, {}]", at.x, at.y, at.z)))?;
                (b, *at)
            }
            RebuildFace::Name(name) => {
                let hit = solidcraft_doc::naming::locate_one(&world, body, name).map_err(|why| bad(cmd, why))?;
                let b = world.bodies.get(hit.body).ok_or_else(|| bad(cmd, format!("no face is named `{name}`")))?;
                let at = solidcraft_doc::naming::named_face_point(&world, Some(b.name.as_str()), name).map_err(|why| bad(cmd, why))?;
                (b, at)
            }
        };
        match &owner {
            Some((shown, _)) if *shown != b.name => {
                return Err(bad(cmd, format!("all the faces must be on one body: `{shown}` and `{}`; rebuild each body on its own", b.name)));
            }
            Some(_) => {}
            None => owner = Some((b.name.clone(), b.definition_name().to_owned())),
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
    let model = s.model.state();
    let mb = model.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}`")))?.clone();
    let mut indices: Vec<usize> = Vec::with_capacity(local.len());
    for pick in local {
        let index = solidcraft_doc::appearance::face_index_at(&mb, pick.0)
            .ok_or_else(|| bad(cmd, format!("no face of `{model_name}` at [{}, {}, {}]", pick.0.x, pick.0.y, pick.0.z)))?;
        if !indices.contains(&index) {
            indices.push(index);
        }
    }
    let edits: Vec<FaceEdit> = indices
        .iter()
        .map(|&face| FaceEdit {
            face,
            edit: NetEdit::Rebuild { degree: [degree.u as usize, degree.v as usize], spans: [spans.u as usize, spans.v as usize] },
        })
        .collect();
    let limits = EditLimits {
        tolerance: tolerance_mm,
        continuity: match continuity {
            RebuildContinuity::Keep => Continuity::Keep,
            RebuildContinuity::G0 => Continuity::G0,
        },
    };
    let (rebuilt, report) = crate::kernel::nets::edit_nets(&mb.body, &edits, &limits).map_err(|why| bad(cmd, format!("{why} ({})", why.code())))?;
    let mut out = add_feature(s, p, kind)?;
    let after = s.model.state();
    let names = after.body(&model_name).map(solidcraft_doc::naming::face_names).unwrap_or_default();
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
            area_mm2_after: super::measure_exact::face_area(&rebuilt, e.face),
        })
        .collect::<Vec<_>>();
    let edges = report
        .edges
        .iter()
        .map(|e| RebuiltEdge { edge: e.edge, kind: e.kind.code().to_owned(), moved_at_most_mm: e.moved_at_most })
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
