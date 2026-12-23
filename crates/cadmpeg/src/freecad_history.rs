//! A FreeCAD file's design history (sketches, features, parameters, placements) read from
//! cadmpeg's decoded model in its wire form, for `crates/io` to rebuild as SolidCraft features.

use std::collections::HashMap;

use cad_values::Vec3;
use cadmpeg_core::decode::{DecodeDepth, WorkBudget};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, finite_or_refusal, model_curve_point_by_id};
use cadmpeg_ir::index::ModelIndex;
use serde_json::Value;

use crate::{DesignHistory as Arenas, Mat4};

/// The codecs a FreeCAD or Rhino file is read with (cadmpeg codec ids).
const ACCEPTED: [&str; 2] = ["fcstd", "rhino"];

/// Curve evaluation steps spent placing fillet and chamfer edges, at most.
const EDGE_WORK: usize = 1 << 22;

/// The FreeCAD file `name`'s design history, decoded at full depth as a file of at most
/// `max_bytes` is, with a point on each edge its features' picks resolve to: an edge of the
/// model, or of the stored state a pick is anchored in (the shape a fillet or chamfer rounds).
pub(crate) fn read(name: &str, bytes: &[u8], max_bytes: u64) -> Result<Arenas, String> {
    let (ir, mut arenas) = read_design(name, bytes, max_bytes)?;
    arenas.stored = stored_shapes(&ir, &arenas);
    let work = WorkBudget::new(EDGE_WORK);
    let mut ids = Vec::new();
    for feature in &arenas.features {
        resolved_edges(feature, &mut |id| {
            if !ids.iter().any(|known| known == id) {
                ids.push(id.to_string());
            }
        });
    }
    if ids.is_empty() {
        return Ok(arenas);
    }
    place_edges(&ir, &work, &mut ids, &mut arenas.edge_points);
    // The rest are records of stored states, each rebuilt only while an edge is still missing.
    let limits = cadmpeg_core::decode::ResourceLimits::default();
    for evaluation in &ir.design.evaluations {
        if ids.is_empty() {
            break;
        }
        if !matches!(evaluation.of, cadmpeg_ir::design::refs::Evaluated::State(_)) {
            continue;
        }
        let Ok(state) = ir.resolved_evaluation_state(&evaluation.id, &limits) else { continue };
        let records = state.records();
        if !records.edges.iter().any(|e| ids.iter().any(|id| id == e.id.as_str())) {
            continue;
        }
        let mut stored = ir.clone();
        stored.geometry = records.clone();
        place_edges(&stored, &work, &mut ids, &mut arenas.edge_points);
    }
    Ok(arenas)
}

/// The shape the file stores for each feature that takes another object's shape into its
/// PartDesign body (an `extract` in a body: a BaseFeature), by feature id: the state the file
/// keeps after the feature, read into B-rep records as the file's bodies are. A feature with no
/// stored state has none.
fn stored_shapes(ir: &CadIr, arenas: &Arenas) -> HashMap<String, solidcraft_kernel::ImportRecords> {
    let copies: std::collections::HashSet<&str> = arenas
        .features
        .iter()
        .filter(|f| f.pointer("/definition/operation/kind").and_then(Value::as_str) == Some("extract"))
        .filter_map(|f| f.get("id").and_then(Value::as_str))
        .filter(|id| arenas.bodies.contains_key(*id))
        .collect();
    let mut shapes = HashMap::new();
    if copies.is_empty() {
        return shapes;
    }
    let limits = cadmpeg_core::decode::ResourceLimits::default();
    for evaluation in &ir.design.evaluations {
        let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of else { continue };
        let id = feature.as_str();
        if !copies.contains(id) || shapes.contains_key(id) {
            continue;
        }
        let Ok(state) = ir.resolved_evaluation_state(&evaluation.id, &limits) else { continue };
        // The state's bodies alone, with none of the file's product structure or meshes.
        let mut stored = CadIr::empty();
        stored.tolerances = ir.tolerances;
        stored.geometry = state.records().clone();
        let product = id.rsplit_once('#').map_or(id, |(_, n)| n);
        let (records, _, _) = crate::records::traced_records_with(&stored, product, "FreeCAD", false, false, None);
        shapes.insert(id.to_string(), records);
    }
    shapes
}

/// Puts a point on each edge of `ids` that `ir`'s geometry holds into `points`, and takes it
/// out of `ids`.
fn place_edges(ir: &CadIr, work: &WorkBudget, ids: &mut Vec<String>, points: &mut HashMap<String, Vec3>) {
    let edges: std::collections::HashSet<&str> = ir.geometry.edges.iter().map(|e| e.id.as_str()).collect();
    if !ids.iter().any(|id| edges.contains(id.as_str())) {
        return;
    }
    let index = ModelIndex::build(ir);
    ids.retain(|id| {
        if !edges.contains(id.as_str()) {
            return true;
        }
        if let Some(p) = edge_point(ir, &index, work, id) {
            points.insert(id.clone(), p);
        }
        false
    });
}

/// Every edge a pick in `value` resolves to (a pick's `resolved` entities), in document order.
fn resolved_edges(value: &Value, found: &mut dyn FnMut(&str)) {
    match value {
        Value::Object(o) => {
            if let Some(Value::Array(resolved)) = o.get("resolved") {
                for entity in resolved {
                    if entity.get("kind").and_then(Value::as_str) == Some("edge")
                        && let Some(id) = entity.get("value").and_then(Value::as_str)
                    {
                        found(id);
                    }
                }
            }
            o.values().for_each(|v| resolved_edges(v, found));
        }
        Value::Array(a) => a.iter().for_each(|v| resolved_edges(v, found)),
        _ => {}
    }
}

/// The design's features in history order: each design scope's containers in order, a
/// container's members in its order (a nested container in its place), then the features no
/// container lists, in the arena's order; and each feature's PartDesign body, its name and its
/// object name.
fn in_history_order(design: &[Value], containers: &[Value], scopes: &[Value]) -> (Vec<Value>, HashMap<String, (String, String)>) {
    let short = |id: &str| id.rsplit_once('#').map_or(id, |(_, n)| n).to_string();
    let by_id: HashMap<&str, &Value> = containers.iter().filter_map(|c| Some((c.pointer("/value/id")?.as_str()?, c))).collect();
    let features: HashMap<&str, &Value> = design.iter().filter_map(|f| Some((f.get("id")?.as_str()?, f))).collect();
    let mut order: Vec<&str> = Vec::new();
    let mut bodies = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut placed: std::collections::HashSet<&str> = std::collections::HashSet::new();
    // The walk: each container's members in order, a nested container walked where it stands
    // in the list (a sketch in a folder before the pad that uses it comes first), each container
    // at most once. A frame is a container, the body it is in, and the next member to visit.
    let roots: Vec<&str> =
        scopes.iter().flat_map(|s| s.get("roots").and_then(Value::as_array).into_iter().flatten()).filter_map(Value::as_str).collect();
    let mut stack: Vec<(&str, Option<(String, String)>, usize)> = roots.into_iter().rev().map(|r| (r, None, 0)).collect();
    while let Some((id, inherited, at)) = stack.pop() {
        if at == 0 && !seen.insert(id) {
            continue;
        }
        let Some(c) = by_id.get(id) else { continue };
        let value = c.get("value").unwrap_or(&Value::Null);
        let body = if value.get("kind").and_then(Value::as_str) == Some("body") {
            let name = value.get("name").and_then(Value::as_str).map_or_else(|| short(id), str::to_string);
            Some((name, short(id)))
        } else {
            inherited.clone()
        };
        let members = value.get("members").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let Some(member) = members.get(at) else { continue };
        // Come back for the next member once this one is done.
        stack.push((id, inherited, at + 1));
        let Some(m) = member.get("value").and_then(Value::as_str) else { continue };
        match member.get("kind").and_then(Value::as_str) {
            Some("feature") if features.contains_key(m) && placed.insert(m) => {
                order.push(m);
                if let Some(b) = &body {
                    bodies.insert(m.to_string(), b.clone());
                }
            }
            Some("container") => stack.push((m, body, 0)),
            _ => {}
        }
    }
    let rest = design.iter().filter(|f| f.get("id").and_then(Value::as_str).is_none_or(|id| !placed.contains(id)));
    let ordered = order.iter().filter_map(|id| features.get(id).map(|f| (*f).clone())).chain(rest.cloned()).collect();
    (ordered, bodies)
}

fn arenas_of(ir: &CadIr) -> Result<Arenas, String> {
    let design = &ir.design;
    let wire = |e: serde_json::Error| format!("could not read the design history: {e}");
    let list = |v: Value| match v {
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    let by_id = |v: Vec<Value>| v.into_iter().filter_map(|x| Some((x.get("id")?.as_str()?.to_string(), x))).collect::<HashMap<_, _>>();
    let features = list(serde_json::to_value(&design.features).map_err(wire)?);
    let containers = list(serde_json::to_value(&design.containers).map_err(wire)?);
    let scopes = list(serde_json::to_value(&design.scopes).map_err(wire)?);
    let (features, bodies) = in_history_order(&features, &containers, &scopes);
    // Each feature's FreeCAD type, from the object it projects.
    let objects: HashMap<String, String> = ir
        .native
        .namespace("fcstd")
        .and_then(|n| n.arenas().get("objects"))
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r.field("id")?.as_str()?.to_string(), r.field("type_name")?.as_str()?.to_string())))
        .collect();
    let types =
        features.iter().filter_map(|f| Some((f.get("id")?.as_str()?.to_string(), objects.get(f.get("native_ref")?.as_str()?)?.clone()))).collect();
    Ok(Arenas {
        features,
        bodies,
        types,
        sketches: by_id(list(serde_json::to_value(&design.sketches).map_err(wire)?)),
        entities: list(serde_json::to_value(&design.sketch_entities).map_err(wire)?),
        constraints: list(serde_json::to_value(&design.sketch_constraints).map_err(wire)?),
        parameters: by_id(list(serde_json::to_value(&design.parameters).map_err(wire)?)),
        placements: HashMap::new(),
        pattern_axes: HashMap::new(),
        edge_points: HashMap::new(),
        faces: ir.geometry.faces.len(),
        stored: HashMap::new(),
    })
}

/// A FreeCAD file (`name`) decoded at full depth, with its design arenas and placements.
fn read_design(name: &str, bytes: &[u8], max_bytes: u64) -> Result<(CadIr, Arenas), String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (format, decoded) =
        crate::decode::decode_with_fcstd_depth(name, &ext, bytes, &ACCEPTED, max_bytes, DecodeDepth::Design).map_err(|e| e.to_string())?;
    if format != "fcstd" {
        return Err(format!("{format} files carry no feature history to rebuild"));
    }
    let (ir, _, _) = decoded.into_parts();
    let mut arenas = arenas_of(&ir)?;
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
