//! A FreeCAD file's design history (sketches, features, parameters, placements) read from
//! cadmpeg's decoded model in its wire form, for `crates/io` to rebuild as SolidCraft features.

use std::collections::{HashMap, HashSet};

use cad_values::Vec3;
use cadmpeg_core::decode::{DecodeDepth, WorkBudget};
use cadmpeg_ir::NativeRecord;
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
        arenas.stored = crate::StoredShapes(Some(std::sync::Arc::new(Decoded(ir))));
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
    arenas.stored = crate::StoredShapes(Some(std::sync::Arc::new(Decoded(ir))));
    Ok(arenas)
}

/// A decoded FreeCAD file, kept for the shapes it stores for the states of its design
/// ([`crate::StoredShapes`]).
pub(crate) struct Decoded(CadIr);

/// Whether `at` is the position after feature `id`.
fn after(at: &Position, id: &str) -> bool {
    matches!(at, Position::After(Member::Feature(feature)) if feature.as_str() == id)
}

impl Decoded {
    /// The shape the file keeps for the state after feature `id`, read into B-rep records as the
    /// file's bodies are: a state the design stores (FreeCAD keeps the shape after each member of
    /// a PartDesign body that builds its solid), else a current state of the model at that
    /// position (the shape after a body's Tip is the body's own; an object outside a body has
    /// its own). `None` when the file keeps no state there; an error, the reason, when a body of
    /// the state was not read: the bodies that were read are not the shape.
    pub(crate) fn state_after(&self, id: &str) -> Option<Result<solidcraft_kernel::ImportRecords, String>> {
        let ir = &self.0;
        let limits = cadmpeg_core::decode::ResourceLimits::default();
        let stored = ir
            .design
            .evaluations
            .iter()
            .filter(|e| matches!(&e.of, Evaluated::State(at) if after(at, id)))
            .find_map(|e| ir.resolved_evaluation_state(&e.id, &limits).ok());
        let state = match stored {
            Some(state) => state,
            None => {
                let (scope, current) = ir.design.scopes.iter().find_map(|s| s.current.iter().find(|c| after(&c.at, id)).map(|c| (s, c)))?;
                ir.resolved_current_state(&scope.definition, &current.at).ok()?
            }
        };
        // The state's bodies alone, with none of the file's product structure or meshes.
        let mut shape = CadIr::empty();
        shape.tolerances = ir.tolerances;
        shape.geometry = state.records().clone();
        let product = id.rsplit_once('#').map_or(id, |(_, n)| n);
        let (records, _, refused) = crate::records::traced_records_with(&shape, product, "FreeCAD", false, false, None);
        Some(match refused.into_iter().next() {
            Some(lost) => Err(lost.reason),
            None => Ok(records),
        })
    }

    /// Whether the model's current state after feature `id` holds bodies and the file hides every
    /// one: the shape of an object the user hid in FreeCAD.
    pub(crate) fn hidden_after(&self, id: &str) -> bool {
        let ir = &self.0;
        let Some(current) = ir.design.scopes.iter().find_map(|s| s.current.iter().find(|c| after(&c.at, id))) else { return false };
        !current.bodies.is_empty() && current.bodies.iter().all(|body| ir.geometry.bodies.iter().any(|b| b.id == *body && b.visible == Some(false)))
    }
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
/// container lists, in the arena's order, except that a feature comes after those it is made from;
/// and each feature's PartDesign body, its name and its object name.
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
    let listed: Vec<&Value> = order.iter().filter_map(|id| features.get(id).copied()).chain(rest).collect();
    // A body's step is also made from the body's step before it, which its definition does not
    // name: a pocket cuts what the pad before it made.
    let mut last: HashMap<&str, &str> = HashMap::new();
    let mut previous: HashMap<&str, &str> = HashMap::new();
    for id in &order {
        if let Some((_, body)) = bodies.get(*id)
            && let Some(before) = last.insert(body, id)
        {
            previous.insert(id, before);
        }
    }
    (after_inputs(&listed, &previous).into_iter().cloned().collect(), bodies)
}

/// `steps`, each moved after the steps it is made from (those its definition names, and the one
/// `previous` gives for it) where it is listed before them: the file lists the steps outside every body and group by name (#45429). Steps made from each other in a
/// circle are each listed once, and the rebuild says of one of them that its input is not rebuilt.
fn after_inputs<'a>(steps: &[&'a Value], previous: &HashMap<&str, &str>) -> Vec<&'a Value> {
    // What a definition names a step by: its id, and for a sketch the sketch's id too.
    let mut named: HashMap<&str, usize> = HashMap::new();
    for (i, step) in steps.iter().enumerate() {
        let sketch = step
            .pointer("/definition/operation")
            .filter(|op| op.get("kind").and_then(Value::as_str) == Some("sketch"))
            .and_then(|op| op.get("value"));
        for id in [step.get("id"), sketch].into_iter().flatten().filter_map(Value::as_str) {
            named.insert(id, i);
        }
    }
    let mut order = Vec::with_capacity(steps.len());
    let mut seen = vec![false; steps.len()];
    // A stack and not recursion, as a file can hold a long chain of steps. A step is met twice:
    // to push what it is made from, then, those placed, to be placed.
    let mut stack: Vec<(usize, bool)> = (0..steps.len()).rev().map(|i| (i, false)).collect();
    while let Some((i, placing)) = stack.pop() {
        let Some(step) = steps.get(i) else { continue };
        if placing {
            order.push(*step);
            continue;
        }
        match seen.get_mut(i) {
            Some(seen) if !*seen => *seen = true,
            _ => continue,
        }
        stack.push((i, true));
        let before = step.get("id").and_then(Value::as_str).and_then(|id| previous.get(id));
        let mut inputs: Vec<usize> = before.and_then(|id| named.get(id)).copied().into_iter().collect();
        let mut values: Vec<&Value> = step.get("definition").into_iter().collect();
        while let Some(value) = values.pop() {
            match value {
                Value::String(s) => inputs.extend(named.get(s.as_str()).copied()),
                Value::Array(a) => values.extend(a),
                Value::Object(o) => values.extend(o.values()),
                _ => {}
            }
        }
        inputs.sort_unstable_by(|a, b| b.cmp(a));
        stack.extend(inputs.into_iter().map(|i| (i, false)));
    }
    order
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
        .filter_map(|r| Some((r.id().to_string(), r.field("type_name")?.as_str()?.to_string())))
        .collect();
    let types =
        features.iter().filter_map(|f| Some((f.get("id")?.as_str()?.to_string(), objects.get(f.get("native_ref")?.as_str()?)?.clone()))).collect();
    let hidden_sketches = hidden_sketches(ir, &features);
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
        drawings_note: None,
        hidden_sketches,
        stored: crate::StoredShapes::default(),
    })
}

/// Whether `property`, of an object or of its view, says that the object is hidden.
fn says_hidden(property: &NativeRecord) -> bool {
    let is = |field: &str, text: &str| property.field(field).is_some_and(|v| v == text);
    is("name", "Visibility")
        && is("type_name", "App::PropertyBool")
        && property.field("values").is_some_and(|values| {
            let value = values.pointer("/0/attributes/value").and_then(Value::as_str);
            values.pointer("/0/tag").is_some_and(|tag| tag == "Bool") && value.is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("false"))
        })
}

/// Whether an object of FreeCAD type `kind` is built from the sketches its `property` names, as a
/// pad is from its profile. A sketch that another object is attached to, measured from, offset from
/// or copied by is not used up by it, nor is one that some other type of object names.
fn builds_from(kind: &str, property: &str) -> bool {
    match kind {
        "PartDesign::Pad"
        | "PartDesign::Pocket"
        | "PartDesign::Revolution"
        | "PartDesign::Groove"
        | "PartDesign::Hole"
        | "PartDesign::AdditiveHelix"
        | "PartDesign::SubtractiveHelix" => property == "Profile",
        "PartDesign::AdditiveLoft" | "PartDesign::SubtractiveLoft" => matches!(property, "Profile" | "Sections"),
        "PartDesign::AdditivePipe" | "PartDesign::SubtractivePipe" => {
            matches!(property, "Profile" | "Sections" | "Spine" | "Path" | "AuxiliarySpine")
        }
        "Part::Extrusion" => property == "Base",
        "Part::Revolution" => property == "Source",
        "Part::Loft" => property == "Sections",
        "Part::Sweep" => matches!(property, "Sections" | "Spine" | "Path"),
        "Part::Cut" | "Part::Fuse" | "Part::Common" => matches!(property, "Base" | "Tool"),
        "Part::MultiFuse" | "Part::MultiCommon" => property == "Shapes",
        "Part::Compound" | "Part::Compound2" => property == "Links",
        _ => false,
    }
}

/// Whether hiding an object of FreeCAD type `kind` hides what its `property` lists. Hiding a plain
/// folder does not.
fn hides_what_it_holds(kind: &str, property: &str) -> bool {
    match kind {
        "PartDesign::Body" => matches!(property, "Group" | "Model"),
        "App::Part" | "Assembly::AssemblyObject" | "Assembly::AssemblyLink" => property == "Group",
        _ => false,
    }
}

/// The sketches among `features` that FreeCAD does not show ([`Arenas::hidden_sketches`]).
fn hidden_sketches(ir: &CadIr, features: &[Value]) -> HashSet<String> {
    let Some(native) = ir.native.namespace("fcstd").map(|n| n.arenas()) else { return HashSet::new() };
    let records = |arena: &str| native.get(arena).into_iter().flatten();
    let text = |r: &NativeRecord, field: &str| r.field(field).and_then(|v| v.as_str().map(str::to_string));
    // The object each view shows; none in a file saved without a window.
    let views: HashMap<String, String> = records("gui_view_providers").filter_map(|r| Some((r.id().to_string(), text(r, "object")?))).collect();
    let window = !views.is_empty();
    let stated = records(if window { "gui_properties" } else { "properties" }).filter(|p| says_hidden(p)).filter_map(|p| text(p, "owner"));
    let mut hidden: HashSet<String> = if window { stated.filter_map(|view| views.get(&view).cloned()).collect() } else { stated.collect() };
    if hidden.is_empty() {
        return HashSet::new();
    }
    let kinds: HashMap<String, String> = records("objects").filter_map(|r| Some((r.id().to_string(), text(r, "type_name")?))).collect();
    // What each object holds (with a window) or is built from (without one).
    let mut named: HashMap<String, Vec<String>> = HashMap::new();
    for property in records("properties") {
        let (Some(name), Some(owner)) = (text(property, "name"), text(property, "owner")) else { continue };
        let kind = kinds.get(&owner).map_or("", String::as_str);
        let follows = if window { hides_what_it_holds(kind, &name) } else { builds_from(kind, &name) };
        if !follows {
            continue;
        }
        let links = property.field("links").and_then(|l| l.as_array().cloned()).unwrap_or_default();
        // Not an object of another file.
        let here = links.iter().filter(|l| l.get("document").is_none_or(Value::is_null));
        named.entry(owner).or_default().extend(here.filter_map(|l| l.get("object")?.as_str().map(str::to_string)));
    }
    if window {
        // What a hidden object holds is out of sight too, and what that holds; each is followed once.
        let mut next: Vec<String> = hidden.iter().cloned().collect();
        while let Some(object) = next.pop() {
            for held in named.remove(&object).into_iter().flatten() {
                if hidden.insert(held.clone()) {
                    next.push(held);
                }
            }
        }
    } else {
        let used: HashSet<&String> = named.values().flatten().collect();
        hidden.retain(|object| used.contains(object));
    }
    let sketches = features.iter().filter(|f| f.pointer("/definition/operation/kind").is_some_and(|kind| kind == "sketch"));
    sketches
        .filter(|f| f.get("native_ref").and_then(Value::as_str).is_some_and(|object| hidden.contains(object)))
        .filter_map(|f| f.get("id").and_then(Value::as_str).map(str::to_string))
        .collect()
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
    arenas.drawings_note = crate::decode::drawings_note(name, &ir);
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

#[cfg(test)]
mod tests {
    use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
    use cadmpeg_ir::topology::Region;

    use super::*;

    const BASED_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/based.FCStd");

    /// #45429: the steps outside every body come by name from the file, so an extrusion can be
    /// listed before its sketch. Each step is made after what it is made from, and steps made from
    /// each other in a circle are each listed once.
    #[test]
    fn a_step_outside_a_body_comes_after_what_it_is_made_from() {
        let step = |id: &str, kind: &str, value: Value| serde_json::json!({"id": id, "definition": {"operation": {"kind": kind, "value": value}}});
        let extrude = |id: &str, sketch: &str| {
            step(id, "extrude", serde_json::json!({"profile": {"picks": {"value": [{"target": {"kind": "sketch", "value": sketch}}]}}}))
        };
        let on = |id: &str, input: &str| {
            step(id, "pattern", serde_json::json!({"seeds": {"picks": {"value": [{"target": {"kind": "feature", "value": input}}]}}}))
        };
        let ids = |design: &[Value]| -> Vec<String> {
            in_history_order(design, &[], &[]).0.iter().filter_map(|f| f.get("id")?.as_str().map(str::to_string)).collect()
        };
        let design = [on("array", "extrude"), extrude("extrude", "s#1"), step("free", "datum", Value::Null), step("sketch", "sketch", "s#1".into())];
        assert_eq!(ids(&design), ["sketch", "extrude", "array", "free"]);
        assert_eq!(ids(&[on("a", "b"), on("b", "a")]), ["b", "a"]);
        // An earlier body's copy of a later body's pocket: the pad the pocket cuts stays first.
        let body = |id: &str, members: &[&str]| {
            let members: Vec<Value> = members.iter().map(|m| serde_json::json!({"kind": "feature", "value": m})).collect();
            serde_json::json!({"value": {"id": id, "kind": "body", "members": members}})
        };
        let design = [on("copy", "pocket"), step("pad", "datum", Value::Null), step("pocket", "datum", Value::Null)];
        let containers = [body("a", &["copy"]), body("b", &["pad", "pocket"])];
        let (ordered, _) = in_history_order(&design, &containers, &[serde_json::json!({"roots": ["a", "b"]})]);
        let ordered: Vec<&str> = ordered.iter().filter_map(|f| f.get("id")?.as_str()).collect();
        assert_eq!(ordered, ["pad", "pocket", "copy"]);
    }

    /// A stored state with a body whose B-rep is not read is an error with the reason: the body
    /// that was read is not given as the whole shape, which a base feature would then be built
    /// from.
    #[test]
    fn a_stored_state_with_a_body_not_read_is_an_error() {
        let (mut ir, _) = read_design("based.FCStd", BASED_FCSTD, u64::MAX).unwrap();
        let id = "fcstd:design:feature#BaseFeature001";
        let whole = Decoded(ir.clone()).state_after(id).unwrap().unwrap();
        assert_eq!(whole.bodies.len(), 1);
        // A second body in that state, on a region the model does not have: not read.
        let mut lost = ir.geometry.bodies[0].clone();
        lost.id = BodyId::try_from("test:lost:body#0".to_string()).unwrap();
        ir.geometry.regions.push(Region::new(
            RegionId::try_from("test:lost:region#0".to_string()).unwrap(),
            lost.id.clone(),
            vec![ShellId::try_from("test:lost:shell#0".to_string()).unwrap()],
        ));
        let state = ir.design.scopes.iter_mut().flat_map(|s| &mut s.current).find(|c| after(&c.at, id)).unwrap();
        state.bodies.push(lost.id.clone());
        ir.geometry.bodies.push(lost);
        let partial = Decoded(ir).state_after(id).unwrap();
        assert!(partial.as_ref().is_err_and(|why| !why.is_empty()), "{:?}", partial.map(|r| r.bodies.len()));
    }
}
