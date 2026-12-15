//! Construction axes and points, construction planes a sketch projects, revolve, coil, pattern and
//! joint axes on a construction axis, and frame trim members are saved as feature ids, not names
//! (#28953), like every other feature reference since #1134. A name is not a stable reference:
//! another feature can take it after a delete, and a component can hold a feature of the same
//! name as another component's. A design saved before opens with each name resolved once, the way
//! the rebuild resolved it: a construction feature by its exact name, the first in the timeline
//! that is not suppressed (a joint's axis: in the joint side's component), and a frame trim member
//! as `Document::find_feature` finds it. Only the features, the assembly and the canvases hold
//! such references; the rest of the design, metadata included, is left as it was saved. A name
//! that finds nothing gets an id no feature has, and `deleted_feature_names` keeps the name, so the feature that used it
//! fails as before, with an error that names it. The last release cannot read the ids: it warns
//! about the newer format number and drops what it cannot read.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::{DocError, Result};

/// Maximum JSON recursion depth.
const MAX_DEPTH: usize = 128;

/// The feature types a construction reference names.
const CONSTRUCTION: [&str; 3] = ["construction_axis", "construction_point", "construction_plane"];

struct Index {
    ids: HashSet<u64>,
    /// The first construction feature of each exact name, in timeline order: the first not
    /// suppressed, which the rebuild evaluated, else the first.
    construction: HashMap<String, u64>,
    /// The same, among the construction features of one component.
    construction_in: HashMap<(u64, String), u64>,
    /// Each occurrence's component.
    occurrence_component: HashMap<u64, u64>,
    /// The first feature of each name, any letter case.
    by_ascii_lower: HashMap<String, u64>,
    /// Ids given to names that found nothing, with the next one to give.
    dangling: HashMap<String, u64>,
    next_id: u64,
}

impl Index {
    fn build(features: &[Value], occurrences: &[Value], next_id: u64) -> Self {
        let mut index = Index {
            ids: HashSet::with_capacity(features.len()),
            construction: HashMap::new(),
            construction_in: HashMap::new(),
            occurrence_component: occurrences
                .iter()
                .filter_map(|o| Some((o.get("id")?.as_u64()?, o.get("component").and_then(Value::as_u64).unwrap_or(0))))
                .collect(),
            by_ascii_lower: HashMap::with_capacity(features.len()),
            dangling: HashMap::new(),
            next_id,
        };
        for f in features {
            let Some(o) = f.as_object() else { continue };
            let (Some(id), Some(name)) = (o.get("id").and_then(Value::as_u64), o.get("name").and_then(Value::as_str)) else { continue };
            index.ids.insert(id);
            index.next_id = index.next_id.max(id.saturating_add(1));
            index.by_ascii_lower.entry(name.to_ascii_lowercase()).or_insert(id);
        }
        // Those the rebuild evaluated first, then the suppressed ones where no other has the name.
        for suppressed in [false, true] {
            for o in features.iter().filter_map(Value::as_object) {
                let (Some(id), Some(name)) = (o.get("id").and_then(Value::as_u64), o.get("name").and_then(Value::as_str)) else { continue };
                if !o.get("type").and_then(Value::as_str).is_some_and(|t| CONSTRUCTION.contains(&t))
                    || o.get("suppressed").and_then(Value::as_bool).unwrap_or(false) != suppressed
                {
                    continue;
                }
                let component = o.get("component").and_then(Value::as_u64).unwrap_or(0);
                index.construction.entry(name.to_string()).or_insert(id);
                index.construction_in.entry((component, name.to_string())).or_insert(id);
            }
        }
        index
    }

    /// The component a joint side's geometry belongs to: its part's occurrence's, the root's for
    /// occurrence 0. `None` for an occurrence the design does not have.
    fn side_component(&self, o: &Map<String, Value>) -> Option<u64> {
        let occurrence = o.get("occurrence")?.as_u64()?;
        let part = o.get("inside").and_then(Value::as_array).and_then(|a| a.last()).and_then(Value::as_u64).unwrap_or(occurrence);
        if part == 0 { Some(0) } else { self.occurrence_component.get(&part).copied() }
    }

    /// A name that found nothing: one id no feature has per name, its name kept for errors.
    fn dangling(&mut self, name: &str) -> u64 {
        if let Some(id) = self.dangling.get(name) {
            return *id;
        }
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        self.dangling.insert(name.to_string(), id);
        id
    }

    /// A construction axis, point or plane by its exact name, as the rebuild found it: in
    /// `component` when one is given (a joint side's).
    fn construction(&mut self, name: &str, component: Option<u64>) -> u64 {
        let found = match component {
            Some(c) => self.construction_in.get(&(c, name.to_string())),
            None => self.construction.get(name),
        };
        match found {
            Some(id) => *id,
            None => self.dangling(name),
        }
    }

    /// `Document::find_feature`: an id written as a number, then a name in any letter case.
    fn find_feature(&mut self, name: &str) -> u64 {
        if let Ok(id) = name.parse::<u64>()
            && self.ids.contains(&id)
        {
            return id;
        }
        match self.by_ascii_lower.get(&name.to_ascii_lowercase()) {
            Some(id) => *id,
            None => self.dangling(name),
        }
    }
}

fn depth_error() -> DocError {
    DocError::Invalid("damaged design: nested too deeply".into())
}

fn is_origin_axis(name: &str) -> bool {
    matches!(name.to_ascii_uppercase().as_str(), "X" | "Y" | "Z")
}

/// An object's `name`, when it is a string.
fn name_of(o: &Map<String, Value>) -> Option<String> {
    text(o, "name")
}

/// An object's `key`, when it is a string.
fn text(o: &Map<String, Value>, key: &str) -> Option<String> {
    o.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Replace `o`'s `name` with `feature`, the id.
fn to_id(o: &mut Map<String, Value>, id: u64) {
    o.remove("name");
    o.insert("feature".into(), Value::from(id));
}

/// A sketch link's source (`LinkSource`): a construction point, axis or plane by name becomes
/// one by id. Origin axes and planes and a component origin's datum keys stay names.
fn link_source(v: &mut Value, index: &mut Index, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(depth_error());
    }
    let Value::Object(o) = v else { return Ok(()) };
    let kind = o.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    match (kind.as_str(), name_of(o)) {
        ("construction_point", Some(name)) => to_id(o, index.construction(&name, None)),
        ("axis", Some(name)) if !is_origin_axis(&name) && crate::construct::DatumRef::parse_key(&name).is_none() => {
            let id = index.construction(&name, None);
            to_id(o, id);
            o.insert("type".into(), Value::from("construction_axis"));
        }
        // The rebuild found a projected plane as `find_feature` does (#1134).
        ("plane", Some(name)) if cad_values::Plane::named(&name).is_none() && crate::construct::DatumRef::parse_key(&name).is_none() => {
            let id = index.find_feature(&name);
            to_id(o, id);
            o.insert("type".into(), Value::from("construction_plane"));
        }
        _ => {
            for key in ["a", "b", "from"] {
                if let Some(x) = o.get_mut(key) {
                    link_source(x, index, depth + 1)?;
                }
            }
        }
    }
    Ok(())
}

/// Every reference in `v`. `trim` says `v` is inside a frame trim feature, whose members are
/// `{feature, line}` objects naming a Frame Member.
/// `component` is the component of the joint side `v` is in, if it is in one.
fn rewrite(v: &mut Value, index: &mut Index, trim: bool, component: Option<u64>, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(depth_error());
    }
    match v {
        Value::Object(o) => {
            let kind = o.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
            // A joint side: the rebuild found its construction axis in the side's component.
            let component = if o.contains_key("snap") && o.contains_key("occurrence") { index.side_component(o) } else { component };
            // A construction axis or point picked to build from (`GeoRef`), a revolve's or coil's
            // construction axis (`AxisRef`), a joint's (`AxisTarget`).
            if matches!(kind.as_str(), "axis" | "construct_point" | "construction")
                && let Some(name) = name_of(o)
            {
                let id = index.construction(&name, component);
                to_id(o, id);
                return Ok(());
            }
            // A joint on a construction axis named in the shorthand (`Snap::Axis`).
            if let Some(name) = text(o, "axis").filter(|n| kind == "axis" && !is_origin_axis(n)) {
                let id = index.construction(&name, component);
                o.insert("axis".into(), serde_json::json!({"type": "construction", "feature": id}));
            }
            // A circular pattern's construction axis.
            if let Some(name) = text(o, "axis_feature") {
                let id = index.construction(&name, component);
                o.insert("axis_feature".into(), Value::from(id));
            }
            // A frame trim member.
            if let Some(name) = text(o, "feature").filter(|_| trim && o.len() == 2 && o.get("line").is_some_and(Value::is_string)) {
                let id = index.find_feature(&name);
                o.insert("feature".into(), Value::from(id));
                return Ok(());
            }
            for (key, x) in o.iter_mut() {
                if key == "source" && x.get("type").is_some() {
                    link_source(x, index, depth + 1)?;
                } else if key != "metadata" {
                    // Metadata is kept exactly as saved, whatever it holds.
                    rewrite(x, index, trim, component, depth + 1)?;
                }
            }
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                rewrite(x, index, trim, component, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn step(v: &mut Value) -> Result<()> {
    let features = v.get("features").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    if features.len() > crate::document::MAX_FEATURES {
        return Err(DocError::Invalid("document too large".into()));
    }
    let next_id = v.get("next_id").and_then(Value::as_u64).unwrap_or(1);
    let occurrences = v.get("occurrences").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let mut index = Index::build(features, occurrences, next_id);
    if let Some(Value::Array(features)) = v.get_mut("features") {
        for f in features.iter_mut() {
            let trim = f.get("type").and_then(Value::as_str) == Some("frame_trim");
            // The feature's own `type` and `name` are not a reference: only what it holds.
            if let Value::Object(o) = f {
                for (key, x) in o.iter_mut() {
                    if !matches!(key.as_str(), "type" | "name" | "id" | "metadata") {
                        rewrite(x, &mut index, trim, None, 0)?;
                    }
                }
            }
        }
    }
    // References outside the features: the assembly's joints, contacts, motion studies and
    // mirrors, and a canvas's plane. Nothing else a design saves holds one: named selections,
    // links, metadata and the rest are kept exactly as saved, though a pick there can look like
    // a reference.
    for key in ["assembly", "canvases"] {
        if let Some(x) = v.get_mut(key) {
            rewrite(x, &mut index, false, None, 0)?;
        }
    }
    if !index.dangling.is_empty()
        && let Some(o) = v.as_object_mut()
    {
        let names = o.entry("deleted_feature_names").or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(names) = names {
            for (name, id) in &index.dangling {
                names.insert(id.to_string(), Value::from(name.clone()));
            }
        }
        o.insert("next_id".into(), Value::from(index.next_id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::step;
    use serde_json::{Value, json};

    fn design(features: Vec<Value>) -> Value {
        json!({"next_id": 9, "features": features})
    }

    fn base() -> Vec<Value> {
        vec![
            json!({"id": 1, "name": "Spine", "type": "construction_axis"}),
            json!({"id": 2, "name": "Pin", "type": "construction_point"}),
            json!({"id": 3, "name": "Shelf", "type": "construction_plane"}),
            json!({"id": 4, "name": "Rail", "type": "frame_member"}),
        ]
    }

    fn migrated(mut v: Value) -> Value {
        step(&mut v).unwrap();
        v
    }

    #[test]
    fn construction_references_become_the_ids_the_rebuild_found() {
        let mut f = base();
        f.push(json!({"id": 5, "name": "Fence", "type": "construction_plane",
            "def": {"line": {"type": "axis", "name": "Spine"}, "point": {"type": "construct_point", "name": "Pin"}}}));
        f.push(json!({"id": 6, "name": "Turn", "type": "revolve", "axis": {"type": "construction", "name": "Spine"}}));
        f.push(json!({"id": 7, "name": "Ring", "type": "pattern", "pattern": {"type": "circular", "axis_feature": "Spine"}}));
        f.push(json!({"id": 8, "name": "Cut", "type": "frame_trim", "members": [{"feature": "rail", "line": "c1"}]}));
        let out = migrated(design(f));
        assert_eq!(out["features"][4]["def"]["line"], json!({"type": "axis", "feature": 1}));
        assert_eq!(out["features"][4]["def"]["point"], json!({"type": "construct_point", "feature": 2}));
        assert_eq!(out["features"][5]["axis"], json!({"type": "construction", "feature": 1}));
        assert_eq!(out["features"][6]["pattern"]["axis_feature"], json!(1));
        assert_eq!(out["features"][7]["members"][0], json!({"feature": 4, "line": "c1"}));
        // Every name found its feature: nothing was given a new id.
        assert!(out.get("deleted_feature_names").is_none());
        assert_eq!(out["next_id"], json!(9));
    }

    #[test]
    fn sketch_links_name_construction_features_by_id_and_origins_by_name() {
        let mut f = base();
        f.push(json!({"id": 5, "name": "Trace", "type": "sketch", "sketch": {"links": [
            {"source": {"type": "axis", "name": "Spine"}},
            {"source": {"type": "axis", "name": "X"}},
            {"source": {"type": "construction_point", "name": "Pin"}},
            {"source": {"type": "plane", "name": "shelf"}},
            {"source": {"type": "plane", "name": "XY"}},
        ]}}));
        let out = migrated(design(f));
        let links = &out["features"][4]["sketch"]["links"];
        assert_eq!(links[0]["source"], json!({"type": "construction_axis", "feature": 1}));
        assert_eq!(links[1]["source"], json!({"type": "axis", "name": "X"}));
        assert_eq!(links[2]["source"], json!({"type": "construction_point", "feature": 2}));
        assert_eq!(links[3]["source"], json!({"type": "construction_plane", "feature": 3}));
        assert_eq!(links[4]["source"], json!({"type": "plane", "name": "XY"}));
    }

    #[test]
    fn a_joint_names_its_construction_axis_by_id() {
        let mut d = design(base());
        d["assembly"] = json!({"joints": [{"a": {"snap": {"type": "axis", "axis": "Spine"}}, "b": {"snap": {"type": "axis", "axis": "z"}}}]});
        let out = migrated(d);
        assert_eq!(out["assembly"]["joints"][0]["a"]["snap"]["axis"], json!({"type": "construction", "feature": 1}));
        assert_eq!(out["assembly"]["joints"][0]["b"]["snap"]["axis"], json!("z"));
    }

    #[test]
    fn a_suppressed_construction_does_not_take_a_name_the_rebuild_found_elsewhere() {
        let mut f = vec![
            json!({"id": 1, "name": "Spine", "type": "construction_axis", "suppressed": true}),
            json!({"id": 2, "name": "Spine", "type": "construction_axis"}),
            json!({"id": 3, "name": "Pin", "type": "construction_point", "suppressed": true}),
        ];
        f.push(json!({"id": 4, "name": "Turn", "type": "revolve", "axis": {"type": "construction", "name": "Spine"}}));
        f.push(json!({"id": 5, "name": "Brace", "type": "construction_axis", "def": {"a": {"type": "construct_point", "name": "Pin"}}}));
        let out = migrated(design(f));
        // The rebuild skipped the suppressed axis and read the next; a name only a suppressed
        // feature holds stays with it.
        assert_eq!(out["features"][3]["axis"], json!({"type": "construction", "feature": 2}));
        assert_eq!(out["features"][4]["def"]["a"], json!({"type": "construct_point", "feature": 3}));
    }

    #[test]
    fn a_joint_side_finds_its_axis_in_its_own_component() {
        let f = vec![
            json!({"id": 1, "name": "Spine", "type": "construction_axis", "component": 1}),
            json!({"id": 2, "name": "Spine", "type": "construction_axis", "component": 2}),
        ];
        let mut d = design(f);
        d["occurrences"] = json!([{"id": 10, "component": 1}, {"id": 20, "component": 2}, {"id": 30, "component": 3}]);
        d["assembly"] = json!({"joints": [{
            "a": {"occurrence": 20, "snap": {"type": "axis", "axis": "Spine"}},
            "b": {"occurrence": 10, "snap": {"type": "axis", "axis": {"type": "construction", "name": "Spine"}}},
            "c": {"occurrence": 30, "inside": [20], "snap": {"type": "axis", "axis": "Spine"}}
        }]});
        let out = migrated(d);
        let joint = &out["assembly"]["joints"][0];
        assert_eq!(joint["a"]["snap"]["axis"], json!({"type": "construction", "feature": 2}));
        assert_eq!(joint["b"]["snap"]["axis"], json!({"type": "construction", "feature": 1}));
        // On a part inside a sub-assembly, the part's own component.
        assert_eq!(joint["c"]["snap"]["axis"], json!({"type": "construction", "feature": 2}));
    }

    #[test]
    fn data_that_holds_no_reference_is_kept_as_saved() {
        let mut f = base();
        let tool = json!({"com.example.tool": {"type": "axis", "name": "Spine"}});
        f[0]["metadata"] = tool.clone();
        let mut d = design(f);
        d["metadata"] = tool.clone();
        d["components"] = json!([{"id": 1, "metadata": tool}]);
        // A named selection's axis pick and a link's saved options look like references.
        let picks = json!([{"name": "Picks", "items": [{"type": "axis", "name": "X"}, {"type": "axis", "name": "Spine"}]}]);
        d["named_selections"] = picks.clone();
        let link = json!({"7": {"path": "part.solidcraft", "feature": 4, "inherited_metadata": tool, "importer": {"options": tool}}});
        d["links"] = link.clone();
        // A canvas's plane does hold one.
        d["canvases"] = json!([{"plane": {"type": "through_point", "base": {"type": "origin", "name": "XY"},
            "point": {"type": "construct_point", "name": "Pin"}}}]);
        let out = migrated(d);
        assert_eq!(out["metadata"], tool);
        assert_eq!(out["features"][0]["metadata"], tool);
        assert_eq!(out["components"][0]["metadata"], tool);
        assert_eq!(out["named_selections"], picks);
        assert_eq!(out["links"], link);
        assert_eq!(out["canvases"][0]["plane"]["point"], json!({"type": "construct_point", "feature": 2}));
    }

    #[test]
    fn a_name_that_finds_nothing_gets_a_new_id_and_keeps_its_name() {
        let mut f = base();
        f.push(json!({"id": 5, "name": "Brace", "type": "construction_axis", "def": {"a": {"type": "construct_point", "name": "Gone"}}}));
        f.push(json!({"id": 6, "name": "Turn", "type": "revolve", "axis": {"type": "construction", "name": "Gone"}}));
        let out = migrated(design(f));
        // One new id per missing name, past every id the design has given.
        assert_eq!(out["features"][4]["def"]["a"], json!({"type": "construct_point", "feature": 9}));
        assert_eq!(out["features"][5]["axis"], json!({"type": "construction", "feature": 9}));
        assert_eq!(out["deleted_feature_names"], json!({"9": "Gone"}));
        assert_eq!(out["next_id"], json!(10));
    }

    #[test]
    fn a_feature_s_own_name_is_not_a_reference() {
        let out = migrated(design(base()));
        assert_eq!(out["features"], json!(base()));
    }
}
