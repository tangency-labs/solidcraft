//! A FreeCAD file's design history (sketches, features, parameters, placements) read from
//! cadmpeg's decoded model in its wire form, for `crates/io` to rebuild as SolidCraft features.

use std::collections::HashMap;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, finite_or_refusal, model_curve_point_by_id};
use cadmpeg_ir::index::ModelIndex;
use serde_json::Value;
use solidcraft_kernel::api::record::Vec3;

use crate::{DesignHistory as Arenas, Mat4};

/// The codecs a FreeCAD or Rhino file is read with (cadmpeg codec ids).
const ACCEPTED: [&str; 2] = ["fcstd", "rhino"];

/// Curve evaluation steps spent placing fillet and chamfer edges, at most.
const EDGE_WORK: usize = 1 << 22;

/// The FreeCAD file `name`'s design history, decoded at full depth as a file of at most
/// `max_bytes` is, with a point on each model edge its features name.
pub(crate) fn read(name: &str, bytes: &[u8], max_bytes: u64) -> Result<Arenas, String> {
    let (ir, mut arenas) = read_design(name, bytes, max_bytes)?;
    let index = std::cell::OnceCell::new();
    let work = WorkBudget::new(EDGE_WORK);
    let edges: std::collections::HashSet<&str> = ir.model.edges.iter().map(|e| e.id.as_str()).collect();
    let mut ids = Vec::new();
    for feature in &arenas.features {
        strings(feature, &mut |id| {
            if edges.contains(id) {
                ids.push(id.to_string());
            }
        });
    }
    for id in ids {
        if arenas.edge_points.contains_key(&id) {
            continue;
        }
        if let Some(p) = edge_point(&ir, index.get_or_init(|| ModelIndex::build(&ir)), &work, &id) {
            arenas.edge_points.insert(id, p);
        }
    }
    Ok(arenas)
}

/// Every string in `value`, in document order.
fn strings(value: &Value, found: &mut dyn FnMut(&str)) {
    match value {
        Value::String(s) => found(s),
        Value::Array(a) => a.iter().for_each(|v| strings(v, found)),
        Value::Object(o) => o.values().for_each(|v| strings(v, found)),
        _ => {}
    }
}

fn arenas_of(model: &cadmpeg_ir::document::Model) -> Result<Arenas, String> {
    let wire = |e: serde_json::Error| format!("could not read the design history: {e}");
    let list = |v: Value| match v {
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    let by_id = |v: Vec<Value>| v.into_iter().filter_map(|x| Some((x.get("id")?.as_str()?.to_string(), x))).collect::<HashMap<_, _>>();
    Ok(Arenas {
        features: list(serde_json::to_value(&model.features).map_err(wire)?),
        sketches: by_id(list(serde_json::to_value(&model.sketches).map_err(wire)?)),
        entities: list(serde_json::to_value(&model.sketch_entities).map_err(wire)?),
        constraints: list(serde_json::to_value(&model.sketch_constraints).map_err(wire)?),
        parameters: by_id(list(serde_json::to_value(&model.parameters).map_err(wire)?)),
        placements: HashMap::new(),
        pattern_axes: HashMap::new(),
        edge_points: HashMap::new(),
        faces: model.faces.len(),
    })
}

/// A FreeCAD file (`name`) decoded at full depth, with its design arenas and placements.
fn read_design(name: &str, bytes: &[u8], max_bytes: u64) -> Result<(CadIr, Arenas), String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (format, decoded) = crate::decode::decode(name, &ext, bytes, &ACCEPTED, max_bytes).map_err(|e| e.to_string())?;
    if format != "fcstd" {
        return Err(format!("{format} files carry no feature history to rebuild"));
    }
    let (ir, _, _) = decoded.into_parts();
    let mut arenas = arenas_of(&ir.model)?;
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
    let edge = ir.model.edges.iter().find(|e| e.id.as_str() == id)?;
    let curve = edge.carrier.curve()?;
    let [a, b] = edge.param_range()?.get();
    let t = 0.5 * (a + b);
    let p = finite_or_refusal(EvaluationAdmission::Standard.within_work_slice(work, |adm| model_curve_point_by_id(adm, index, curve, t))).ok()??;
    Some(Vec3::new(p.x, p.y, p.z))
}
