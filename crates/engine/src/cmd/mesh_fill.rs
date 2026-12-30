//! Fill Holes: closes flat holes of a mesh body in a copy beside it.

use cad_geom::mesh_holes::{FlatFill, Hole};
use serde_json::{Value, json};
use solidcraft_doc::expr::{Expr, Kind};
use solidcraft_doc::mesh_fill::{MAX_EDGES, Outcome, Plan, Wanted, plan, why_open};
use solidcraft_doc::{FeatureKind, Mat, apply_point, mat_inverse};
use solidcraft_kernel::Body;

use super::{
    features::{add_feature, built_length, check_expr},
    mesh::{kind_of, target},
};
use crate::schema::mesh::{MeshHoleFilled, MeshHoleLeft};
use crate::{
    Result, Session,
    params::{bad, req_expr},
};

/// The most holes a reply lists of each kind; the counts are of all.
const LISTED: usize = 200;

/// A hole closed in a mesh that stands at `frame`, as a reply gives it.
fn closed_hole(frame: &Mat, hole: &Hole, fill: &FlatFill) -> MeshHoleFilled {
    MeshHoleFilled {
        at: apply_point(frame, hole.center).into(),
        edges: hole.edges,
        triangles: fill.facets.len(),
        area_mm2: fill.area,
        rim_off_plane_mm: fill.off,
    }
}

/// The holes `filled` in a mesh that stands at `frame`, as many as a reply lists.
pub(super) fn closed_holes(frame: &Mat, filled: &[(Hole, FlatFill)]) -> Vec<MeshHoleFilled> {
    filled.iter().take(LISTED).map(|(hole, fill)| closed_hole(frame, hole, fill)).collect()
}

/// The mesh body named `given`, its name in the design and where it stands, when the active
/// component may add to it.
pub(super) fn mesh_named(s: &Session, given: &str, cmd: &str) -> Result<(Body, String, u64, Mat)> {
    let name = s.own_body_name(given).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    let state = s.model.state();
    let source = state.body(&name).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    if !source.body.is_mesh() {
        return Err(bad(cmd, format!("`{given}` is {}, not a mesh body", kind_of(source))));
    }
    let owner = s.doc.model_body_component(source);
    if !s.doc.component_within(owner, s.active_component) {
        let name = s.doc.components.iter().find(|c| c.id == owner).map(|c| c.name.as_str()).unwrap_or(s.doc.name.as_str());
        return Err(bad(cmd, format!("activate component '{name}' first")));
    }
    Ok((source.body.clone(), name, owner, s.doc.body_frame_at(source, &[])?))
}

/// The mesh whose holes the window lists, and where it stands in the design.
///
/// # Errors
/// No such mesh body, or one the active component can't add to.
pub fn mesh_to_fill(s: &Session, body: &str) -> Result<(Body, Mat)> {
    mesh_named(s, body, "mesh.fill_holes").map(|(mesh, _, _, frame)| (mesh, placed_as(s, body).unwrap_or(frame)))
}

/// Where the placed copy of a body that is named `given` stands. A component can be in the design
/// several times.
fn placed_as(s: &Session, given: &str) -> Option<Mat> {
    s.body_frames().iter().find(|(world, ..)| world == given).map(|(_, _, frame)| *frame)
}

/// The tolerance asked for, 0.1 mm when none is.
pub(super) fn tolerance(p: &Value, cmd: &str) -> Result<Expr> {
    if p.get("tolerance").is_none_or(Value::is_null) { Ok("0.1 mm".into()) } else { req_expr(cmd, p, "tolerance") }
}

pub(super) fn fill_holes(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mesh.fill_holes";
    let given = target(s, p, cmd)?;
    let (mesh, body, owner, frame) = mesh_named(s, &given, cmd)?;
    let frame = placed_as(s, &given).unwrap_or(frame);
    let holes = named(p, &frame).map_err(|why| bad(cmd, why))?;
    let tolerance = tolerance(p, cmd)?;
    check_expr(s, &tolerance, Kind::Length, cmd, "tolerance")?;
    let max_edges = match p.get("max_edges").filter(|v| !v.is_null()) {
        None => MAX_EDGES,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n >= 3)
            .ok_or_else(|| bad(cmd, "max_edges must be a whole number of at least 3"))?,
    };
    // The fill edits the component definition, independent of its occurrence placement.
    let active_component = std::mem::replace(&mut s.active_component, owner);
    let active_occurrence_path = s.active_occurrence_path.take();
    let made = add_feature(s, p, FeatureKind::MeshFillHoles { body: body.into(), holes: holes.clone(), tolerance: tolerance.clone(), max_edges });
    s.active_component = active_component;
    s.active_occurrence_path = active_occurrence_path;
    let mut result = made?;
    let name = result["created_bodies"].as_array().and_then(|names| names.first()).and_then(Value::as_str).unwrap_or_default().to_owned();
    // What the feature closed is worked out once more for the reply: the design keeps no report.
    let tolerance = built_length(s, &tolerance)?;
    let plan = plan(&mesh, &Wanted { holes: holes.as_deref(), tolerance, max_edges })?;
    // A session may keep a step that failed: then nothing is closed.
    report(&mut result, &plan, &frame, tolerance, !name.is_empty());
    result["closed"] = s.model.state().body(&name).is_some_and(|b| b.body.is_closed_mesh()).into();
    result["body"] = name.into();
    Ok(result)
}

/// The points of `holes` in the mesh's own coordinates, `frame` being where the mesh stands.
fn named(p: &Value, frame: &Mat) -> std::result::Result<Option<Vec<[f64; 3]>>, String> {
    let Some(holes) = p.get("holes").filter(|v| !v.is_null()) else { return Ok(None) };
    let holes = holes.as_array().filter(|list| !list.is_empty()).ok_or("holes must list at least one hole")?;
    let inverse = mat_inverse(frame).ok_or("the placement of the mesh body is singular")?;
    let point = |hole: &Value| {
        let at: [f64; 3] = serde_json::from_value(hole.get("at")?.clone()).ok()?;
        at.iter().all(|x| x.is_finite()).then(|| apply_point(&inverse, at.into()).into())
    };
    holes
        .iter()
        .map(|hole| point(hole).ok_or_else(|| "each of holes must have a point `at`: [x, y, z] in mm".to_owned()))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map(Some)
}

fn report(result: &mut Value, plan: &Plan, frame: &Mat, tolerance: f64, made: bool) {
    let (mut filled, mut left) = (Vec::new(), Vec::new());
    let (mut filled_count, mut left_count) = (0usize, 0usize);
    for (hole, outcome) in &plan.holes {
        match (outcome, why_open(outcome, tolerance)) {
            (Outcome::Filled(fill), _) if made => {
                filled_count += 1;
                if filled.len() < LISTED {
                    filled.push(closed_hole(frame, hole, fill));
                }
            }
            (_, why) => {
                left_count += 1;
                if left.len() < LISTED {
                    left.push(MeshHoleLeft {
                        at: apply_point(frame, hole.center).into(),
                        edges: hole.edges,
                        reason: why.unwrap_or_else(|| "was not closed: the step failed".into()),
                    });
                }
            }
        }
    }
    result["filled"] = json!(filled);
    result["filled_count"] = filled_count.into();
    result["left_open"] = json!(left);
    result["left_open_count"] = left_count.into();
}
