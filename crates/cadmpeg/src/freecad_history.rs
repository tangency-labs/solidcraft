//! A FreeCAD file's design history (sketches, features, parameters, placements) read from
//! cadmpeg's decoded model in its wire form, for `crates/io` to rebuild as SolidCraft features.

use std::collections::HashMap;

use cad_values::Vec3;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, finite_or_refusal, model_curve_point_by_id};
use cadmpeg_ir::index::ModelIndex;

use crate::{DesignHistory as Arenas, Mat4};

/// The codecs a FreeCAD or Rhino file is read with (cadmpeg codec ids).
const ACCEPTED: [&str; 2] = ["fcstd", "rhino"];

/// Features read at most.
const MAX_FEATURES: usize = 2000;

/// Curve evaluation steps spent placing fillet and chamfer edges, at most.
const EDGE_WORK: usize = 1 << 22;

/// The FreeCAD file `name`'s design history, decoded at full depth as a file of at most
/// `max_bytes` is.
pub(crate) fn read(name: &str, bytes: &[u8], max_bytes: u64) -> Result<Arenas, String> {
    let (_, arenas) = read_design(name, bytes, max_bytes)?;
    Ok(arenas)
}

/// A point on model edge `id` of `ir`'s current model: its carrier at the middle of its range.
pub(crate) fn edge_point_of(ir: &CadIr, id: &str) -> Option<Vec3> {
    let index = ModelIndex::build(ir);
    edge_point(ir, &index, &WorkBudget::new(EDGE_WORK), id)
}

/// A FreeCAD file (`name`) decoded at full depth, with its design arenas and placements.
fn read_design(name: &str, bytes: &[u8], max_bytes: u64) -> Result<(CadIr, Arenas), String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (format, decoded) = crate::decode::decode(name, &ext, bytes, &ACCEPTED, max_bytes).map_err(|e| e.to_string())?;
    if format != "fcstd" {
        return Err(format!("{format} files carry no feature history to rebuild"));
    }
    let (ir, _, _) = decoded.into_parts();
    let (features, sketches) = crate::design_history::read(&ir);
    if features.len() > MAX_FEATURES {
        return Err(format!("{} features (at most {MAX_FEATURES} are read)", features.len()));
    }
    let mut arenas = Arenas { features, sketches, placements: HashMap::new(), pattern_axes: HashMap::new(), faces: ir.geometry.faces.len() };
    // Each object's placement, from cadmpeg's record of FreeCAD's attachments.
    for r in ir.native.namespace("fcstd").and_then(|n| n.arenas().get("attachments")).into_iter().flatten() {
        let object = r.field("object").and_then(|o| o.as_str().and_then(|o| o.rsplit_once('#')).map(|(_, n)| n.to_string()));
        let placement = r.field("placement").and_then(|m| serde_json::from_value::<Mat4>(m).ok());
        if let (Some(object), Some(m)) = (object, placement)
            && m.iter().flatten().all(|v| v.is_finite())
        {
            arenas.placements.insert(object, m);
        }
    }
    // The origin axes patterns name: an `App::Line` runs along its placement's first column.
    let native = ir.native.namespace("fcstd").map(|n| n.arenas());
    let object_name = |v: &serde_json::Value| v.as_str().and_then(|o| o.rsplit_once('#')).map(|(_, n)| n.to_string());
    let lines: std::collections::HashSet<String> = native
        .and_then(|a| a.get("objects"))
        .into_iter()
        .flatten()
        .filter(|r| r.field("type_name").is_some_and(|t| t == "App::Line"))
        .filter_map(|r| r.field("name").and_then(|n| n.as_str().map(str::to_string)))
        .collect();
    for r in native.and_then(|a| a.get("properties")).into_iter().flatten() {
        if !r.field("name").is_some_and(|n| n == "Direction" || n == "Axis") {
            continue;
        }
        let (Some(owner), Some(links)) = (r.field("owner").as_ref().and_then(object_name), r.field("links")) else { continue };
        let Some([link]) = links.as_array().map(Vec::as_slice) else { continue };
        let whole = link.get("subelements").and_then(|s| s.as_array()).is_none_or(|s| s.iter().all(|e| e.as_str().is_none_or(str::is_empty)));
        let Some(line) = link.get("object").and_then(object_name).filter(|l| whole && lines.contains(l)) else { continue };
        if let Some(m) = arenas.placements.get(&line) {
            let at = Vec3::new(m[0][3], m[1][3], m[2][3]);
            let along = Vec3::new(m[0][0], m[1][0], m[2][0]);
            arenas.pattern_axes.insert(owner, (at, along));
        }
    }
    Ok((ir, arenas))
}

/// A point on model edge `id`: its carrier at the middle of its range.
fn edge_point(ir: &CadIr, index: &ModelIndex<'_>, work: &WorkBudget, id: &str) -> Option<Vec3> {
    let edge = ir.geometry.edges.iter().find(|e| e.id.as_str() == id)?;
    let curve = edge.carrier.curve()?;
    let [a, b] = edge.param_range()?.get();
    let t = 0.5 * (a + b);
    let p = finite_or_refusal(EvaluationAdmission::Standard.within_work_slice(work, |adm| model_curve_point_by_id(adm, index, curve, t))).ok()??;
    Some(Vec3::new(p.x, p.y, p.z))
}
