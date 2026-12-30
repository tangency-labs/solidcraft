//! Remove Region: takes a feature, such as lettering or a boss, out of a mesh body in a copy
//! beside it. A box round the feature says what goes; the opening is closed flat.

use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::mesh_region::{Plan, plan, sides, tool_to_mesh};
use solidcraft_doc::{FeatureKind, Mat};
use solidcraft_kernel::Body;

use super::{
    features::{add_feature, built_length, check_expr},
    mesh::target,
    mesh_fill::{closed_holes, mesh_named},
};
use crate::{
    Result, Session,
    params::{bad, expr},
};

const CMD: &str = "mesh.remove_region";

/// A mesh body and the region another body takes up, as Remove Region reads them.
#[derive(Clone, Debug)]
pub struct MeshRegion {
    /// The mesh, in its own coordinates.
    pub mesh: Body,
    /// Where it stands in the design.
    pub frame: Mat,
    /// The region's sides in the mesh's coordinates.
    sides: Vec<cad_geom::mesh_region::Side>,
}

impl MeshRegion {
    /// What taking the region out does, its openings closed where they are flat within
    /// `tolerance` mm.
    ///
    /// # Errors
    /// Nothing or all of the mesh in the region, or an opening that can't be closed flat.
    pub fn plan(&self, tolerance: f64) -> Result<Plan> {
        Ok(plan(&self.mesh, &self.sides, tolerance)?)
    }
}

/// The mesh body `body` and the region the solid `inside` takes up.
///
/// # Errors
/// No such bodies, a mesh the active component can't add to, or a solid that is no box or other
/// convex solid with flat faces.
pub fn mesh_region(s: &Session, body: &str, inside: &str) -> Result<MeshRegion> {
    read(s, body, inside).map(|(region, ..)| region)
}

/// Also the names of the two bodies in the design, and the mesh's component.
fn read(s: &Session, body: &str, inside: &str) -> Result<(MeshRegion, String, String, u64)> {
    let (mesh, body, owner, frame) = mesh_named(s, body, CMD)?;
    let missing = || bad(CMD, format!("no body `{inside}`"));
    let name = s.own_body_name(inside).ok_or_else(missing)?;
    if name == body {
        return Err(bad(CMD, "inside must be another body than the mesh"));
    }
    let state = s.model.state();
    let (Some(tool), Some(source)) = (state.body(&name), state.body(&body)) else { return Err(missing()) };
    let sides = sides(&tool.body, &tool_to_mesh(&s.doc, tool, source)?)?;
    Ok((MeshRegion { mesh, frame, sides }, body, name, owner))
}

pub(super) fn remove_region(s: &mut Session, p: &Value) -> Result<Value> {
    let given = target(s, p, CMD)?;
    let inside = p.get("inside").and_then(Value::as_str).map(str::trim).filter(|name| !name.is_empty());
    let inside = inside.ok_or_else(|| bad(CMD, "inside must name the body that takes up the region, such as a box"))?;
    let (region, body, inside, owner) = read(s, &given, inside)?;
    let tolerance = expr(p, "tolerance").unwrap_or_else(|| "0.1 mm".into());
    check_expr(s, &tolerance, Kind::Length, CMD, "tolerance")?;
    // The step edits the component definition, independent of its occurrence placement.
    let active_component = std::mem::replace(&mut s.active_component, owner);
    let active_occurrence_path = s.active_occurrence_path.take();
    let made = add_feature(s, p, FeatureKind::MeshRemoveRegion { body: body.into(), inside: inside.into(), tolerance: tolerance.clone() });
    s.active_component = active_component;
    s.active_occurrence_path = active_occurrence_path;
    let mut result = made?;
    let name = result["created_bodies"].as_array().and_then(|names| names.first()).and_then(Value::as_str).unwrap_or_default().to_owned();
    // What the feature did is worked out once more for the reply: the design keeps no report.
    let plan = region.plan(built_length(s, &tolerance)?)?;
    result["triangles_removed"] = plan.removed.into();
    result["filled"] = json!(closed_holes(&region.frame, &plan.filled));
    result["filled_count"] = plan.filled.len().into();
    result["estimated_area_mm2"] = plan.area().into();
    result["closed"] = s.model.state().body(&name).is_some_and(|b| b.body.is_closed_mesh()).into();
    result["body"] = name.into();
    Ok(result)
}
