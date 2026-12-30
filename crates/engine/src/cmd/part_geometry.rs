//! A design open for viewing (#36919): `doc.open` with `for_viewing` leaves each body's exact
//! geometry in the bytes its file stores it in, and shows the design from them. Whatever needs a
//! body's exact geometry (a measurement, a section, a joint, a feature) loads that body's, so no
//! result differs from a design opened in full. These commands say what is loaded, load parts
//! ahead of an edit, and go back to viewing.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::{Model, ModelBody};

use super::component::reply;
use crate::cmd::CommandSpec;
use crate::params::bad;
use crate::schema::part_geometry::{
    ComponentGeometry, GeometryCounts, GeometryParams, GeometryResult, LoadGeometryParams, LoadGeometryResult, ReleaseGeometryParams,
    ReleaseGeometryResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[cfg(test)]
#[path = "part_geometry_tests.rs"]
mod tests;

const GEOMETRY_CONTRACT: TypedContract<GeometryParams> = TypedContract::new();
const LOAD_CONTRACT: TypedContract<LoadGeometryParams> = TypedContract::new();
const RELEASE_CONTRACT: TypedContract<ReleaseGeometryParams> = TypedContract::new();

const LOAD: &str = "document.load_geometry";
pub(crate) const RELEASE: &str = "document.release_geometry";

pub(super) static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("document.geometry", "Loaded Geometry", crate::checked!("document.geometry", geometry))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&GEOMETRY_CONTRACT)
        .output(output_schema_for::<GeometryResult>)
        .params(
            "components?: bool (also each component with bodies of its own: id, name, bodies, loaded) → viewing (some shape is shown without its exact \
             geometry in memory), bodies, shapes, shapes_loaded, earlier_shapes, earlier_shapes_loaded, stored_bytes. Loads nothing",
        ),
    CommandSpec::new(LOAD, "Load for Editing", crate::checked!("document.load_geometry", load))
        .icon("open")
        .noundo()
        .contract(&LOAD_CONTRACT)
        .output(output_schema_for::<LoadGeometryResult>)
        .params(
            "components: [id|name] (0 is the design itself) with nested?: bool (default true: also what is placed inside them), or bodies: [name], or all: true \
             → newly_loaded (shapes), loaded and dependencies (body names; dependencies are read by a feature that makes one asked for), and the counts of \
             document.geometry. For a design opened with doc.open's for_viewing; whatever needs a body's exact geometry also loads it by itself",
        ),
    CommandSpec::new(RELEASE, "Back to Viewing", crate::checked!("document.release_geometry", release))
        .icon("view")
        .noundo()
        .contract(&RELEASE_CONTRACT)
        .output(output_schema_for::<ReleaseGeometryResult>)
        .params(
            "Lets go of the exact geometry in memory: each body keeps it stored and is shown from that. Unsaved changes, the selection, the section and \
             undo stay → recomputed, and the counts of document.geometry",
        ),
];

fn counts(model: &Model) -> GeometryCounts {
    let state = model.state();
    // A body without stored geometry has its own in memory; its shape is named by its keys.
    let shape = |b: &ModelBody| match b.body.stored_geometry() {
        Some(stored) => (stored.id, stored.loaded, stored.stored_bytes),
        None => (b.body.solid_id(), true, 0),
    };
    let shown: BTreeMap<usize, (bool, usize)> = state.bodies.iter().map(shape).map(|(id, loaded, bytes)| (id, (loaded, bytes))).collect();
    let earlier: BTreeMap<usize, (bool, usize)> = model
        .results
        .iter()
        .flat_map(|r| &r.state.bodies)
        .map(shape)
        .filter(|(id, ..)| !shown.contains_key(id))
        .map(|(id, loaded, bytes)| (id, (loaded, bytes)))
        .collect();
    let loaded = |shapes: &BTreeMap<usize, (bool, usize)>| shapes.values().filter(|(loaded, _)| *loaded).count();
    let shapes_loaded = loaded(&shown);
    GeometryCounts {
        viewing: shapes_loaded < shown.len(),
        bodies: state.bodies.len(),
        shapes: shown.len(),
        shapes_loaded,
        earlier_shapes: earlier.len(),
        earlier_shapes_loaded: loaded(&earlier),
        stored_bytes: shown.values().chain(earlier.values()).filter(|(loaded, _)| !loaded).map(|(_, bytes)| bytes).sum(),
    }
}

fn is_loaded(b: &ModelBody) -> bool {
    b.body.stored_geometry().is_none_or(|stored| stored.loaded)
}

fn geometry(s: &mut Session, p: &Value) -> Result<Value> {
    let components = crate::params::bool_(p, "components").unwrap_or(false).then(|| {
        let mut of: BTreeMap<u64, (usize, usize)> = BTreeMap::new();
        for b in &s.model.state().bodies {
            let (bodies, loaded) = of.entry(b.component).or_default();
            *bodies += 1;
            *loaded += usize::from(is_loaded(b));
        }
        of.into_iter()
            .map(|(id, (bodies, loaded))| {
                let name = s.doc.components.iter().find(|c| c.id == id).map_or_else(|| s.doc.name.clone(), |c| c.name.clone());
                ComponentGeometry { id, name, bodies, loaded }
            })
            .collect()
    });
    reply(GeometryResult { counts: counts(&s.model), components, param_warnings: Vec::new() })
}

/// The components of `p`, with what is placed inside them unless `nested` is false.
fn components(s: &Session, p: &Value, asked: &[Value]) -> Result<BTreeSet<u64>> {
    let mut found = BTreeSet::new();
    for v in asked {
        let key = v.as_str().map(str::to_owned).or_else(|| v.as_u64().map(|n| n.to_string()));
        let key = key.ok_or_else(|| bad(LOAD, "`components` must be component ids or names"))?;
        let id = s.doc.resolve_component(&key).map_err(|e| bad(LOAD, e.to_string()))?;
        found.insert(id.ok_or_else(|| bad(LOAD, format!("no component `{key}`")))?);
    }
    if crate::params::bool_(p, "nested").unwrap_or(true) {
        let mut open: Vec<u64> = found.iter().copied().collect();
        while let Some(parent) = open.pop() {
            for o in s.doc.active_occurrences().filter(|o| o.parent == parent) {
                if found.insert(o.component) {
                    open.push(o.component);
                }
            }
        }
    }
    Ok(found)
}

/// The names of the bodies `p` asks for, in the design's order.
fn asked(s: &Session, p: &Value) -> Result<Vec<String>> {
    let state = s.model.state();
    let list = |key: &str| p.get(key).and_then(Value::as_array);
    let all = crate::params::bool_(p, "all").unwrap_or(false);
    if usize::from(all) + usize::from(list("components").is_some()) + usize::from(list("bodies").is_some()) != 1 {
        return Err(bad(LOAD, "give one of `components`, `bodies` and `all: true`"));
    }
    if all {
        return Ok(state.bodies.iter().map(|b| b.name.clone()).collect());
    }
    if let Some(bodies) = list("bodies") {
        let names: BTreeSet<&str> = bodies.iter().filter_map(Value::as_str).collect();
        if let Some(missing) = names.iter().find(|n| !state.bodies.iter().any(|b| b.name == **n)) {
            return Err(bad(LOAD, format!("no body `{missing}`")));
        }
        return Ok(state.bodies.iter().filter(|b| names.contains(b.name.as_str())).map(|b| b.name.clone()).collect());
    }
    let components = components(s, p, list("components").map_or(&[], Vec::as_slice))?;
    Ok(state.bodies.iter().filter(|b| components.contains(&b.component)).map(|b| b.name.clone()).collect())
}

/// The other bodies read by the features that made or changed the bodies `asked`: what evaluating
/// an edit of them reads.
fn dependencies(s: &Session, asked: &BTreeSet<&str>) -> BTreeSet<String> {
    let mut read = BTreeSet::new();
    let mut before: BTreeMap<String, solidcraft_kernel::Body> = BTreeMap::new();
    for result in &s.model.results {
        let mut works = false;
        for b in result.state.bodies.iter().filter(|b| asked.contains(b.name.as_str())) {
            if before.get(&b.name).is_none_or(|was| !was.same(&b.body)) {
                works = true;
                before.insert(b.name.clone(), b.body.clone());
            }
        }
        let Some(feature) = s.doc.feature(result.id).filter(|_| works) else { continue };
        read.extend(feature.kind.input_bodies());
        let named: BTreeSet<u64> = feature.kind.referenced_features().into_iter().collect();
        read.extend(result.state.bodies.iter().filter(|b| b.feature != result.id && named.contains(&b.feature)).map(|b| b.name.clone()));
    }
    read.retain(|name| !asked.contains(name.as_str()));
    read
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    s.refresh();
    let loaded = asked(s, p)?;
    let names: BTreeSet<&str> = loaded.iter().map(String::as_str).collect();
    let read = dependencies(s, &names);
    let before = counts(&s.model).shapes_loaded;
    let state = s.model.state();
    let mut found = Vec::new();
    for b in &state.bodies {
        let dependency = read.contains(&b.name);
        if dependency || names.contains(b.name.as_str()) {
            b.body.load_geometry().map_err(|e| EngineError::Other(format!("{}: {e}", b.name)))?;
        }
        if dependency {
            found.push(b.name.clone());
        }
    }
    let counts = counts(&s.model);
    let newly_loaded = counts.shapes_loaded.saturating_sub(before);
    reply(LoadGeometryResult { newly_loaded, loaded, dependencies: found, counts, param_warnings: Vec::new() })
}

fn release(s: &mut Session, _p: &Value) -> Result<Value> {
    s.refresh();
    let refused = |why: &str| EngineError::Other(format!("the design stays loaded: {why}"));
    let Some(saved) = s.model.saved_if_checked(&s.doc) else {
        return Err(refused(s.model.cache_skip_reason(&s.doc).unwrap_or("its features have errors")));
    };
    let stored = solidcraft_io::with_stored_geometry(saved).map_err(|e| refused(&e.to_string()))?;
    let model = Model::adopt(&s.doc, &stored).map_err(|e| refused(&e.to_string()))?;
    let recomputed = model.last_recomputed;
    s.forget_step_evaluations();
    s.model = model;
    reply(ReleaseGeometryResult { recomputed, counts: counts(&s.model), param_warnings: Vec::new() })
}
