//! Amalgamate. An Amalgam Tag labels bodies of a design Remove, Add or New, which makes
//! the design a tool that other designs place: where it is placed, the Remove bodies are cut
//! first, then the Add bodies are joined, and the New bodies come in as a part of their own.

use super::{CommandSpec, not_in_sketch};
use crate::params::bad;
use crate::schema::amalgam::{AmalgamTagParams, AmalgamateParams};
use crate::schema::features::FeatureResult;
use crate::schema::{Contract, StringList, TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::amalgam::{AmalgamSeed, AmalgamTool, check_placement};
use solidcraft_doc::{AlignFrame, BodyName, FeatureKind};

const TAG_CONTRACT: TypedContract<AmalgamTagParams> = TypedContract::new();
const PLACE_CONTRACT: TypedContract<AmalgamateParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("solid.amalgam_tag", "Amalgam Tag", crate::checked!("solid.amalgam_tag", amalgam_tag))
        .icon("amalgam_tag")
        .contract(&TAG_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .enabled(not_in_sketch)
        .params("remove?: body | [body]; add?: body | [body]; new?: body | [body] (at least one body in all, each in one list only); seat?: the tool's origin, a frame as solid.align's from_frame takes one ({sketch, point|curve}, or a joint origin as joint.create takes one: {face | circle | edge | point: [x, y, z]}), on this design (default: the design's origin): makes this design a tool that other designs place with Amalgamate. Where it is placed, the seat goes onto the place (its z on the place's z), the remove bodies are cut from the bodies named for them, then the add bodies are joined into the bodies named for those, and the new bodies come in as a part of their own. Remove and add bodies must be closed solids; no mesh bodies. Changes no geometry. The tag's name is the feature's `name`; a design may hold several tags, each a tool of its own."),
    CommandSpec::new("solid.amalgamate", "Amalgamate", crate::checked!("solid.amalgamate", amalgamate))
        .icon("amalgamate")
        .contract(&PLACE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .enabled(not_in_sketch)
        .params("path: the tool design (.sc); configuration?: its row, by name or id (null or left out: its saved state); parameters?: {name: expression | number} values on top of that row, checked by the tool design's rules and saved with this feature; tag?: the Amalgam Tag to place, by name (default: the last one there); seeds: [place] (1 to 256 sketch points {sketch, point}, circle centres {sketch, curve} or {circle: [x, y, z]}, or saved joint origins by name or id; an inline between-faces joint origin {faces: [pick, pick]} is also allowed; direct face centres, non-circular edges and bare points are refused); turns?: 0-3 quarter turns about each seed's z; flip?: bool (each copy turned over); remove_from?: [body] (required when the tool has Remove bodies, refused when it has none); add_to?: [body] (the same for Add bodies): places the tool, read from the file now and kept in this design, at every seed, its seat on the seed. At every seed the tool's Remove bodies are cut from remove_from first; only then are its Add bodies joined into add_to. Each copy's faces are named after its seed, so removing a seed renames nothing at the others. Not yet: a tool with New bodies."),
];

fn amalgam_tag(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.amalgam_tag";
    // The contract's own message, whatever the parameter check is set to: it names the key.
    if let Some(first) = TAG_CONTRACT.check(p).first() {
        return Err(bad(cmd, first.message.clone()));
    }
    let args: AmalgamTagParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let (remove, add, new) = (names(args.remove), names(args.add), names(args.new));
    if remove.is_empty() && add.is_empty() && new.is_empty() {
        return Err(bad(cmd, "tag at least one body: give `remove`, `add` or `new`"));
    }
    let seat = match args.seat {
        None => None,
        Some(v) => {
            let (frame, _) = super::features_more::frame_param(s, &v, cmd, "seat", false)?;
            seat_on_component(s, &frame, s.active_component, cmd)?;
            frame.placement(&s.doc, &s.model.state()).map_err(|e| bad(cmd, format!("`seat`: {e}")))?;
            Some(frame)
        }
    };
    solidcraft_doc::amalgam::check_tag(&s.doc, &s.model.state(), &remove, &add, &new, seat.as_ref()).map_err(|e| bad(cmd, e.to_string()))?;
    super::features::add_feature(s, p, FeatureKind::AmalgamTag { remove, add, new, seat })
}

/// Refuses a seat that lies on another component than the tag's own, `component`.
pub(super) fn seat_on_component(s: &Session, seat: &AlignFrame, component: u64, cmd: &str) -> Result<()> {
    let on = match seat {
        AlignFrame::Origin { origin } => super::joints::component_of(s, origin.occurrence),
        AlignFrame::SketchPoint { sketch, .. } | AlignFrame::SketchCurve { sketch, .. } => s.doc.feature(sketch.0).map_or(0, |f| f.component),
    };
    if on != component {
        return Err(bad(cmd, "not supported yet: a `seat` on another component than the tag's"));
    }
    Ok(())
}

fn names(list: Option<StringList>) -> Vec<BodyName> {
    list.map(|l| l.0.into_iter().map(BodyName).collect()).unwrap_or_default()
}

fn amalgamate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.amalgamate";
    if let Some(first) = PLACE_CONTRACT.check(p).first() {
        return Err(bad(cmd, first.message.clone()));
    }
    let args: AmalgamateParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let given = args.path.as_deref().ok_or_else(|| bad(cmd, "`path` is required"))?;
    let (remove_from, add_to) = (names(args.remove_from), names(args.add_to));
    let st = s.model.state();
    // Refuse unsupported targets before even opening and rebuilding the source tool.
    // Rebuild also checks resolved targets, including names an earlier Combine absorbed.
    for targets in [&remove_from, &add_to] {
        let all = targets.len() == 1 && targets.first().is_some_and(|name| name.0 == "*");
        for body in st.bodies.iter().filter(|body| (all && !body.envelope) || targets.iter().any(|name| name.0 == body.name)) {
            solidcraft_doc::amalgam::check_target(body).map_err(|e| bad(cmd, e.to_string()))?;
        }
    }
    let tool = read_tool(s, p, given, args.tag.as_deref(), None, cmd)?;
    // The seeds, each found on this design now and named by what it is found by.
    let mut seeds = Vec::with_capacity(args.seeds.len());
    let mut keys: Vec<String> = Vec::with_capacity(args.seeds.len());
    for (i, v) in args.seeds.iter().enumerate() {
        let at = format!("seeds[{i}]");
        let seed = if let Some(named) = s.doc.assembly.origins.iter().find(|o| v.as_u64() == Some(o.id) || v.as_str() == Some(o.name.as_str())) {
            AmalgamSeed::SavedOrigin { origin: named.id, name: String::new() }
        } else if v.is_u64() || v.is_string() {
            return Err(bad(cmd, format!("`{at}`: no joint origin {v}; pick a sketch point, a circle centre or a saved joint origin")));
        } else {
            let (frame, _) = super::features_more::frame_param(s, v, cmd, &at, true)?;
            AmalgamSeed::Frame { frame, name: String::new() }
        };
        let key = seed.key().map_err(|e| bad(cmd, format!("`{at}`: {e}")))?;
        if keys.contains(&key) {
            return Err(bad(cmd, format!("`{at}` is at the same place as an earlier seed")));
        }
        seed.placement(&s.doc, &st).map_err(|e| bad(cmd, format!("`{at}`: {e}")))?;
        keys.push(key);
        seeds.push(seed);
    }
    let turns = args.turns.unwrap_or(0);
    check_placement(&tool, seeds.len(), turns, &remove_from, &add_to).map_err(|e| bad(cmd, e.to_string()))?;
    let kind = FeatureKind::Amalgamate { tool: Box::new(tool), seeds, turns, flip: args.flip.unwrap_or(false), remove_from, add_to };
    super::features::add_feature(s, p, kind)
}

/// The tool the tag `tag` (default: the last one) labels in the design at `given`, as the
/// design's configuration row in `p` builds it: the tagged bodies at the end of its timeline,
/// moved so the tag's seat is the origin, as B-rep records, with the design's names for their
/// faces. `placed`: the only revision of the design it may be read from.
fn read_tool(s: &Session, p: &Value, given: &str, tag: Option<&str>, placed: Option<&str>, cmd: &str) -> Result<AmalgamTool> {
    let (part, source) = super::component_link::open_amalgam_tool(s, p, given, placed, cmd)?;
    let shown = given;
    let tags: Vec<&solidcraft_doc::Feature> = part
        .doc
        .features
        .iter()
        .filter(|f| !f.suppressed && matches!(f.kind, FeatureKind::AmalgamTag { .. }) && part.model.result(f.id).is_some_and(|r| !r.skipped))
        .collect();
    let feature = match tag {
        Some(name) => tags.iter().rev().find(|f| f.name == name).copied().ok_or_else(|| {
            let known: Vec<String> = tags.iter().map(|f| format!("`{}`", f.name)).collect();
            bad(
                cmd,
                format!("{shown} has no Amalgam Tag named `{name}` (it has {})", if known.is_empty() { "none".into() } else { known.join(", ") }),
            )
        })?,
        None => tags.last().copied().ok_or_else(|| bad(cmd, format!("{shown} has no Amalgam Tag: tag the tool's bodies there first")))?,
    };
    let FeatureKind::AmalgamTag { remove, add, new, seat } = &feature.kind else {
        return Err(bad(cmd, "the tag is not an Amalgam Tag"));
    };
    if !new.is_empty() {
        return Err(bad(
            cmd,
            format!("not supported yet: `{}` has New bodies, which come in as a part of their own in a later change", feature.name),
        ));
    }
    let st = part.model.state();
    let seat_frame = match seat {
        Some(seat) => {
            let local = seat.placement(&part.doc, &st).map_err(|e| bad(cmd, format!("{shown}: the tag's seat: {e}")))?;
            solidcraft_doc::mat_mul(&part.doc.component_transform(feature.component), &local)
        }
        None => solidcraft_doc::IDENTITY,
    };
    let into_seat = solidcraft_doc::mat_inverse(&seat_frame).ok_or_else(|| bad(cmd, format!("{shown}: the tag's seat is not a frame")))?;
    solidcraft_doc::amalgam::check_tag(&part.doc, &st, remove, add, new, seat.as_ref()).map_err(|e| bad(cmd, format!("{shown}: {e}")))?;
    let (mut bodies, mut roles, mut faces) = (Vec::new(), Vec::new(), Vec::new());
    for (name, role) in solidcraft_doc::amalgam::roles(remove, add, new) {
        let b = st.body(name).ok_or_else(|| bad(cmd, format!("{shown}: the tagged body `{name}` is not there at the end of the tool design")))?;
        let body_frame = part.doc.body_frame_at(b, &[]).map_err(|e| bad(cmd, format!("{shown}: `{name}`: {e}")))?;
        let moved = solidcraft_kernel::transform_matrix(&b.body, solidcraft_doc::mat_mul(&into_seat, &body_frame))
            .map_err(|e| bad(cmd, format!("{shown}: `{name}`: {e}")))?;
        let brep = solidcraft_kernel::brep_record(&moved).map_err(|e| bad(cmd, format!("{shown}: `{name}`: {e}")))?;
        let count = brep.faces.len();
        let mut carried: Vec<String> = solidcraft_doc::naming::face_names(b).iter().cloned().collect();
        carried.resize(count, String::new());
        faces.push(carried);
        roles.push(role);
        bodies.push(solidcraft_kernel::RecordBody {
            name: name.to_string(),
            path: Vec::new(),
            instance: None,
            color: None,
            paint: None,
            hidden: false,
            placement: None,
            face_origin: (0..count as u64).collect(),
            brep: Some(brep),
            sheet: false,
            copy_of: None,
            mesh: None,
            unchecked_faces: Vec::new(),
        });
    }
    let tree = vec![solidcraft_kernel::StepNode {
        name: feature.name.clone(),
        occurrence: None,
        metadata: Default::default(),
        transform: solidcraft_doc::IDENTITY,
        bodies: (0..bodies.len()).collect(),
        items: Vec::new(),
        left_out: Vec::new(),
        children: Vec::new(),
    }];
    let mut records = solidcraft_kernel::ImportRecords::new(bodies, tree, Vec::new(), "SolidCraft".into());
    records.native = true;
    Ok(AmalgamTool { source, tag: feature.name.clone(), records: records.into(), roles, faces })
}

/// Parameter edits re-read the source atomically, and only the revision that was placed: another
/// one, or another design at the same path, is refused. An ordinary rebuild never reads it.
pub(super) fn edit_parameters(s: &Session, feature: &solidcraft_doc::Feature, set: &mut Value, cmd: &str) -> Result<bool> {
    let FeatureKind::Amalgamate { tool, .. } = &feature.kind else { return Ok(false) };
    let Some(fields) = set.as_object_mut() else { return Ok(false) };
    // A stored field may be spelled with dots at any level: the two that end in the whole map.
    for (outer, inner) in [("tool.source", "parameters"), ("tool", "source.parameters")] {
        let Some(map) = fields.get_mut(outer).and_then(Value::as_object_mut).filter(|map| map.len() == 1) else { continue };
        let Some(value) = map.remove(inner) else { continue };
        fields.remove(outer);
        if fields.insert("tool.source.parameters".into(), value).is_some() {
            return Err(bad(cmd, "give tool parameters once"));
        }
    }
    let mut supplied = fields.remove("parameters");
    if let Some(value) = fields.remove("tool.source.parameters") {
        if supplied.is_some() {
            return Err(bad(cmd, "give tool parameters once"));
        }
        supplied = Some(value);
    }
    if let Some(value) = fields.get("tool").and_then(|t| t.get("source")).and_then(|t| t.get("parameters")) {
        if supplied.is_some() {
            return Err(bad(cmd, "give tool parameters once"));
        }
        supplied = Some(value.clone());
    }
    let individual: Vec<String> = fields.keys().filter(|k| k.starts_with("tool.source.parameters.")).cloned().collect();
    if !individual.is_empty() {
        if supplied.is_some() {
            return Err(bad(cmd, "give a parameter map or individual parameters, not both"));
        }
        let mut values = serde_json::to_value(&tool.source.parameters).map_err(|e| bad(cmd, e.to_string()))?;
        for key in individual {
            if let Some(value) = fields.remove(&key) {
                let name = key.trim_start_matches("tool.source.parameters.");
                if let Some(map) = values.as_object_mut() {
                    map.insert(name.into(), value);
                }
            }
        }
        supplied = Some(values);
    }
    let Some(values) = supplied else { return Ok(false) };
    // A parameter edit never changes the source path, row, tag or embedded records by hand.
    if fields.contains_key("tool") {
        let expected = serde_json::to_value(tool).map_err(|e| bad(cmd, e.to_string()))?;
        let mut given = fields.get("tool").cloned().unwrap_or(Value::Null);
        if let Some(source) = given.get_mut("source").and_then(Value::as_object_mut) {
            source.remove("parameters");
        }
        let mut kept = expected;
        if let Some(source) = kept.get_mut("source").and_then(Value::as_object_mut) {
            source.remove("parameters");
        }
        // `timeline.edit` also accepts the partial nested source object.
        if given != kept && given != serde_json::json!({"source": {}}) {
            return Err(bad(cmd, "a tool parameter edit keeps its source and tag"));
        }
    }
    if fields.keys().any(|k| k.starts_with("tool.")) {
        return Err(bad(cmd, "a tool parameter edit keeps its source and tag"));
    }
    let mut params = serde_json::json!({"configuration": tool.source.configuration, "parameters": values});
    if tool.source.configuration.is_some() {
        params["configuration_identity"] = serde_json::json!(tool.source.configuration_identity);
    }
    let file = super::design_link::resolve(s.path.as_deref(), &tool.source.path);
    let next = read_tool(s, &params, &file.to_string_lossy(), Some(&tool.tag), Some(&tool.source.revision), cmd)?;
    fields.insert("tool".into(), serde_json::to_value(next).map_err(|e| bad(cmd, e.to_string()))?);
    Ok(true)
}

#[cfg(test)]
#[path = "amalgam_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
