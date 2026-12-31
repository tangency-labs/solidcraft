//! Kept measurements (`measurement.*`, #39287): a distance, a diameter and so on that the design
//! remembers and measures again. The design keeps what is measured, never the number.
//!
//! A kept measurement finds its faces, edges and bodies as a review markup does, through the same
//! code ([`super::markups::stand`]): by the lasting name, then the point picked, with exact
//! geometry. It looks in the bodies as their own components have them, so a moved component keeps
//! its measurements, and then takes the placement it was picked in, so two placements of one
//! component stay two things. The numbers are `inspect.measure`'s. Nothing is measured until
//! `measurement.list` asks, so the measurements cost an edit nothing, and it measures again only
//! what changed or moved ([`MeasuredCache`]).
//!
//! A kept measurement is a read-only parameter too (#14145). As one it is measured by the same
//! code ([`gauge`]), in the model just after one step of the timeline, and only when an expression
//! uses it. That step is the earliest from which the number stays as it is ([`step_of`]), so
//! everything after it can use the number.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Value, json};
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::measurements::{Gauged, KeptMeasurement, MAX_MEASUREMENT_NAME_CHARS, MAX_MEASUREMENTS, MeasuredItem};
use solidcraft_doc::{Document, IDENTITY, Mat, ModelBody, ModelState};
use solidcraft_geom::Vec3Geom;
use solidcraft_io::markups::{Anchor, MAX_COORD};
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::markups::{self, Found, Words};
use super::measure_sel::{OnMesh, measure_items};
use super::measured_body::Timeline;
use crate::params::bad;
use crate::schema::inspect::MeasuredItems;
use crate::schema::measurements::{
    MeasurementAddParams, MeasurementDeleteParams, MeasurementDeleted, MeasurementEditParams, MeasurementItem, MeasurementItemKind, MeasurementList,
    MeasurementListParams, MeasurementParameter, MeasurementPick, MeasurementRow, MeasurementState as State, MeasurementValue as Measure,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const ADD: TypedContract<MeasurementAddParams> = TypedContract::new();
const LIST: TypedContract<MeasurementListParams> = TypedContract::new();
const EDIT: TypedContract<MeasurementEditParams> = TypedContract::new();
const DELETE: TypedContract<MeasurementDeleteParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("measurement.add", "Keep Measurement", crate::checked!("measurement.add", add))
        .icon("measure")
        .contract(&ADD)
        .output(output_schema_for::<MeasurementRow>)
        .params("name?; value: distance|center_distance|max_distance|angle (of two items) or diameter|radius|length|area|volume|angle (of one); items: one or two of {type: face|edge|body, body, at?: [x,y,z] on the face or edge, index?} → the measurement, as measurement.list gives it"),
    CommandSpec::new("measurement.list", "List Kept Measurements", crate::checked!("measurement.list", list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<MeasurementList>)
        .noundo()
        .read_only()
        .params("→ measurements: [{id, name, value, state: ok|not_now|lost|unchecked, mm? or deg? or mm2? or mm3?, exact?, from?, to?, why?, items: [{type, body, index?, at?, name?, occurrence?, state}]}], measured in the design as it is shown now"),
    CommandSpec::new("measurement.edit", "Edit Kept Measurement", crate::checked!("measurement.edit", edit))
        .icon("edit")
        .contract(&EDIT)
        .output(output_schema_for::<MeasurementRow>)
        .params("measurement: id; name?: the new name; items?: what to measure from now on, as in measurement.add → the measurement, as measurement.list gives it"),
    CommandSpec::new("measurement.delete", "Delete Kept Measurement", crate::checked!("measurement.delete", delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<MeasurementDeleted>)
        .doc_only()
        .params("measurement: id → deleted: id"),
];

/// How what a measurement measures is looked for, and how a reason speaks of it.
const MEASURED: Words = Words { renamed: false, on_it: "", done: "measured", gone: "no longer exists" };

/// The model as every measurement of one call reads it.
struct Scene {
    /// Each body as its own component has it.
    own: Arc<ModelState>,
    /// Each placement of each body, where the design shows it.
    world: Arc<ModelState>,
    placed: Vec<Placed>,
    /// The placements of each body, by its own name.
    of_body: HashMap<String, Vec<usize>>,
    /// What became of each body since the feature that made it.
    timeline: Timeline,
    /// The model after one step of the timeline, where a parameter is measured: bodies are as
    /// their components have them, and no placement of them is picked.
    step: bool,
}

/// One placement of a body.
struct Placed {
    /// What the body is called in the world.
    world: String,
    body: String,
    component: u64,
    path: Vec<u64>,
    /// The body's own coordinates to the world's.
    frame: Mat,
}

impl Scene {
    fn new(s: &Session) -> Result<Scene> {
        let own = s.model.state();
        let world = s.world_state()?;
        let placed: Vec<Placed> = s
            .shown_document()
            .body_frames_with_source(&own)
            .into_iter()
            .map(|(world, body, component, path, frame)| Placed { world, body, component, path, frame })
            .collect();
        Ok(Scene { of_body: by_body(&placed), own, world, placed, timeline: Timeline::of(s), step: false })
    }

    /// The model after the last of `steps`.
    fn after(doc: &Document, steps: &[(u64, Arc<ModelState>)]) -> Option<Scene> {
        let own = steps.last()?.1.clone();
        let components = doc.model_body_components(&own);
        let placed: Vec<Placed> = own
            .bodies
            .iter()
            .zip(components)
            .map(|(b, component)| Placed {
                world: b.name.clone(),
                body: b.definition_name().to_string(),
                component,
                path: Vec::new(),
                frame: IDENTITY,
            })
            .collect();
        let timeline = Timeline::through(doc, steps.iter().map(|(id, state)| (*id, state)));
        Some(Scene { of_body: by_body(&placed), world: own.clone(), own, placed, timeline, step: true })
    }

    /// The placement of `body` that `item` was picked in, or where that stands now.
    fn placement(&self, doc: &Document, item: &MeasuredItem, body: &str) -> std::result::Result<&Placed, (State, String)> {
        let all = || self.of_body.get(body).into_iter().flatten().filter_map(|i| self.placed.get(*i));
        if self.step {
            return all().next().ok_or_else(|| (State::Unchecked, format!("`{}` could not be found", item.body)));
        }
        if let Some(found) = all().find(|p| p.path == item.path) {
            return Ok(found);
        }
        // The body is in another component now, or back in the one it came from (a step that moves
        // it, suppressed or not): the placement that shares most of the way from the top, when only
        // one does and the rest of the way there was the only one. A component put into another
        // one takes its measurements along when that is done (`occurrence.reparent`).
        let moved = |p: &&Placed| p.component != item.component;
        let shared = |p: &Placed| p.path.iter().zip(&item.path).take_while(|(a, b)| a == b).count();
        let most = all().filter(moved).map(shared).max();
        let mut there = all().filter(|p| moved(p) && Some(shared(p)) == most);
        if let (Some(found), None) = (there.next(), there.next())
            && item.path.get(shared(found)..).is_some_and(|rest| the_only_way(doc, rest))
        {
            return Ok(found);
        }
        // Never another placement than the one picked: that would be another number.
        let what = if item.placed.is_empty() { format!("the component with `{body}`") } else { format!("the component `{}`", item.placed) };
        if !item.path.is_empty() {
            let occurrence = Anchor::Occurrence { path: item.path.clone(), name: item.placed.clone(), at: None };
            if let Found::Gone { why, .. } = markups::stand(doc, &self.own, &occurrence, &MEASURED).0 {
                return Err((State::Lost, why));
            }
        }
        let component = item.path.last().map_or(Some(0), |id| doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.component));
        if component != Some(item.component) {
            return Err((State::Lost, format!("{what} was replaced by another one")));
        }
        if all().any(|p| moved(&p)) {
            return Err((
                State::Lost,
                format!("the body `{body}` was moved to another component, and which placement of it was measured can't be told"),
            ));
        }
        Err((State::NotNow, format!("{what} is not placed now: the feature that places it, or the active configuration, leaves it out")))
    }
}

/// The placements `placed` has of each body, by its own name.
fn by_body(placed: &[Placed]) -> HashMap<String, Vec<usize>> {
    let mut of_body: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, p) in placed.iter().enumerate() {
        of_body.entry(p.body.clone()).or_default().push(i);
    }
    of_body
}

/// Whether each of the occurrences `ids` is there and is the only placement of its component in
/// its parent: what was in it was in no other one.
fn the_only_way(doc: &Document, ids: &[u64]) -> bool {
    let placed: Vec<_> = if ids.is_empty() { Vec::new() } else { doc.active_occurrences().map(|o| (o.id, (o.parent, o.component))).collect() };
    ids.iter().all(|id| {
        let of = placed.iter().find(|(o, _)| o == id).map(|(_, of)| of);
        of.is_some_and(|of| placed.iter().filter(|(_, other)| other == of).count() == 1)
    })
}

/// What an item measures, found in the model as it is now.
struct Spot<'a> {
    /// The body in its own component, and the face or edge of it.
    body: &'a ModelBody,
    index: Option<usize>,
    /// The point picked, or the nearest one now, in the body's own coordinates.
    at: Option<[f64; 3]>,
    placed: &'a Placed,
}

/// Find `item` in the model as it is now, or say why it can't be.
fn find<'a>(doc: &Document, scene: &'a Scene, item: &MeasuredItem) -> std::result::Result<Spot<'a>, (State, String)> {
    let body = scene.timeline.now(&item.body, item.maker);
    let anchor =
        anchor(item, &body.name, body.maker).ok_or_else(|| (State::Unchecked, format!("what was picked on `{}` can't be read", item.body)))?;
    if item.gone {
        return Err((State::Lost, format!("the body `{}` {}", item.body, MEASURED.gone)));
    }
    let has = |b: &ModelBody| match item.kind.as_str() {
        "face" => !markups::faces_named(b, &item.name).is_empty(),
        "edge" => markups::edge_face_names(b).iter().any(|n| markups::same_edge_faces(n, &item.name)),
        _ => false,
    };
    let put = |b: &ModelBody, at: Vec3| {
        let frame = if body.is(b) { body.frame } else { scene.timeline.onto(&item.body, item.maker, b, &has) };
        solidcraft_doc::apply_point(&frame, at)
    };
    let (found, on) = markups::stand_on(doc, &scene.own, &anchor, &MEASURED, &put);
    let at = match found {
        Found::Hidden { why, .. } => return Err((State::NotNow, why)),
        Found::Gone { why, .. } => return Err((State::Lost, why)),
        Found::Unchecked { why } => return Err((State::Unchecked, why)),
        Found::Anchored { at } => at,
        Found::Moved { at, .. } => Some(at),
    };
    let (body, index) = on.ok_or_else(|| (State::Unchecked, format!("`{}` could not be found", item.body)))?;
    let placed = scene.placement(doc, item, body.definition_name())?;
    Ok(Spot { body, index, at, placed })
}

/// Where one item stands now.
struct Stand {
    row: MeasurementItem,
    /// The item as `inspect.measure` takes it, or why it can't be measured.
    pick: std::result::Result<Value, String>,
}

fn stand(doc: &Document, scene: &Scene, item: &MeasuredItem) -> Stand {
    let name = Some(item.name.clone()).filter(|n| !n.is_empty());
    let row = |body: &str, path: &[u64], state: State| MeasurementItem {
        kind: item.kind.clone(),
        body: body.to_string(),
        index: None,
        at: None,
        name,
        occurrence: Some(path.to_vec()).filter(|p| !p.is_empty()),
        state,
    };
    match find(doc, scene, item) {
        Err((state, why)) => Stand { row: row(&item.body, &item.path, state), pick: Err(why) },
        Ok(Spot { index, at, placed, .. }) => Stand {
            row: MeasurementItem {
                index,
                at: at.map(|p| markups::point(solidcraft_doc::apply_point(&placed.frame, Vec3::from(p)))),
                ..row(&placed.world, &placed.path, State::Ok)
            },
            pick: Ok(match index {
                Some(index) => json!({"type": item.kind, "body": placed.world, "index": index}),
                None => json!({"type": "body", "name": placed.world}),
            }),
        },
    }
}

/// Where an item stood before a command gave its body to another component, or made the body
/// otherwise: afterwards the design can't say.
pub(super) struct Stood {
    /// The body, by its name in its own component.
    pub(super) body: String,
    /// The face or edge, as the body calls it (empty for a body), an edge's index on the body, and
    /// the point picked on it.
    pub(super) name: String,
    pub(super) edge: Option<usize>,
    pub(super) at: Option<Vec3>,
    pub(super) path: Vec<u64>,
    /// The body as the design showed it there, and its own coordinates to the world's.
    pub(super) shown: ModelBody,
    pub(super) frame: Mat,
}

/// Where each item of the kept measurements stands, in their order (`None`: it does not now).
pub(super) fn standing(s: &Session) -> Vec<Option<Stood>> {
    if s.doc.measurements.is_empty() {
        return Vec::new();
    }
    let Ok(scene) = Scene::new(s) else { return Vec::new() };
    let stood = |item: &MeasuredItem| {
        let spot = find(&s.doc, &scene, item).ok()?;
        let names = match item.kind.as_str() {
            "face" => solidcraft_doc::naming::face_names(spot.body).to_vec(),
            "edge" => markups::edge_face_names(spot.body),
            _ => Vec::new(),
        };
        Some(Stood {
            body: spot.body.name.clone(),
            name: spot.index.and_then(|i| names.get(i).cloned()).unwrap_or_default(),
            edge: spot.index.filter(|_| item.kind == "edge"),
            at: spot.at.map(Vec3::from),
            path: spot.placed.path.clone(),
            shown: scene.world.body(&spot.placed.world)?.clone(),
            frame: spot.placed.frame,
        })
    };
    s.doc.measurements.iter().flat_map(|m| &m.items).map(stood).collect()
}

/// Let `change` say of each item of the kept measurements that `stood` somewhere before a command
/// what it is on after it.
pub(super) fn follow(s: &mut Session, stood: &[Option<Stood>], mut change: impl FnMut(&mut MeasuredItem, &Stood)) {
    if stood.iter().all(Option::is_none) {
        return;
    }
    let mut measurements = s.doc.measurements.clone();
    for (item, was) in measurements.iter_mut().flat_map(|m| m.items.iter_mut()).zip(stood) {
        let Some(was) = was else { continue };
        let path = item.path.clone();
        change(item, was);
        if item.path != path {
            item.placed = placed_name(s, &item.path);
        }
    }
    if measurements != s.doc.measurements {
        s.doc_mut().measurements = measurements;
        follow_steps(s);
    }
}

/// A command that made what is measured with another step (a link in place of a part's history)
/// took the step a parameter was measured after: it is measured after the new one. Not where that
/// comes after a step that uses it, which then says what is missing.
fn follow_steps(s: &mut Session) {
    let current = s.model.results.len() == s.doc.features.len() && s.model.results.iter().zip(s.doc.features.iter()).all(|(r, f)| r.id == f.id);
    if !current {
        return;
    }
    let mut steps = Steps::default();
    let kept = s.doc.measurements.iter().filter(|m| m.param.is_some());
    let lost: Vec<ObjectId> = kept.filter(|m| steps.measure(s, m).is_err()).map(|m| m.id).collect();
    for id in lost {
        let Some(after) = s.doc.measurements.iter().find(|m| m.id == id).and_then(|m| step_of(s, m).ok()) else { continue };
        let mut next = (*s.doc).clone();
        if let Some(m) = next.measurements.iter_mut().find(|m| m.id == id) {
            m.after = Some(after);
        }
        if next.check_driven_timeline().is_ok() {
            *s.doc_mut() = next;
        }
    }
}

/// The name of the placement at `path` (empty: the design's root).
fn placed_name(s: &Session, path: &[u64]) -> String {
    path.last().and_then(|id| s.doc.occurrences.iter().find(|o| o.id == *id)).map(|o| o.name.clone()).unwrap_or_default()
}

/// `item` as a review markup's anchor on `body`, which `maker` made: its body now, with the point
/// where that was first (`None`: a kind this version does not know, or a point it can't use).
fn anchor(item: &MeasuredItem, body: &str, maker: u64) -> Option<Anchor> {
    let at = item.at.filter(|p| p.iter().all(|c| c.is_finite() && c.abs() <= MAX_COORD));
    let (body, config) = (body.to_string(), item.config.clone());
    match item.kind.as_str() {
        "face" => Some(Anchor::Face { body, maker, face: item.name.clone(), at: at?, config }),
        "edge" => Some(Anchor::Edge { body, maker, edge: item.name.clone(), at: at?, config }),
        "body" => Some(Anchor::Body { body, maker, at: None, config }),
        _ => None,
    }
}

/// `kept` measured now.
fn row(s: &Session, scene: &Scene, kept: &KeptMeasurement) -> Result<MeasurementRow> {
    let items: Vec<Stand> = kept.items.iter().take(3).map(|i| stand(&s.doc, scene, i)).collect();
    let mut row = MeasurementRow {
        id: kept.id,
        name: kept.name.clone(),
        value: kept.value.clone(),
        state: State::Ok,
        mm: None,
        deg: None,
        mm2: None,
        mm3: None,
        exact: None,
        from: None,
        to: None,
        why: None,
        parameter: None,
        items: Vec::new(),
    };
    if let Some((state, why)) = missing(&items) {
        (row.state, row.why) = (state, Some(why));
    } else {
        match measure_changed(Some(s), &s.measured_cache, scene, kept, &items) {
            Ok(number) => {
                let into = match number.measure {
                    Measure::Angle => &mut row.deg,
                    Measure::Area => &mut row.mm2,
                    Measure::Volume => &mut row.mm3,
                    _ => &mut row.mm,
                };
                *into = Some(number.value);
                row.exact = Some(number.exact);
                (row.from, row.to) = number.ends.unzip();
            }
            Err(EngineError::Cancelled(what)) => return Err(EngineError::Cancelled(what)),
            Err(e) => (row.state, row.why) = (State::Unchecked, Some(plain(&e))),
        }
    }
    row.items = items.into_iter().map(|i| i.row).collect();
    Ok(row)
}

/// Why one of `items` was not found. What is lost stays lost, so it is said before what may come
/// back.
fn missing(items: &[Stand]) -> Option<(State, String)> {
    let first = |state: State| items.iter().filter(|i| i.row.state == state).find_map(|i| i.pick.as_ref().err());
    [State::Lost, State::NotNow, State::Unchecked].into_iter().find_map(|state| first(state).map(|why| (state, why.clone())))
}

/// An error's own words, without the command it came from.
fn plain(e: &EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg.clone(),
        e => e.to_string(),
    }
}

/// Most numbers a [`MeasuredCache`] holds; it starts over when full.
const MAX_CACHED: usize = 4 * MAX_MEASUREMENTS;

/// Exact numbers measured before, by what was measured and its bodies' geometry where they stood
/// ([`ModelBody::geometry_key`]): the same body at the same place gives the same number.
#[derive(Default)]
pub(crate) struct MeasuredCache(HashMap<MeasuredKey, Number>);

impl MeasuredCache {
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(PartialEq, Eq, Hash)]
struct MeasuredKey {
    value: String,
    /// Each item's kind, point picked (its bits), the index of the face or edge that is now, and its
    /// body's geometry key.
    items: Vec<(String, Option<[u64; 3]>, Option<u64>, u64)>,
}

/// What `kept` found at `items` is remembered by (`None`: it is measured each time). A volume is,
/// since a sheet's perforations are taken off it and are no part of its body.
fn measured_key(scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> Option<MeasuredKey> {
    let perforated = || scene.own.surface_sheets.iter().any(|sheet| !sheet.perforations.is_empty());
    if kept.value == "volume" && (!scene.step || perforated()) {
        return None;
    }
    let of = |(item, found): (&MeasuredItem, &Stand)| {
        let geometry = scene.world.body(&found.row.body)?.geometry_key()?;
        let index = found.pick.as_ref().ok()?.get("index").and_then(Value::as_u64);
        Some((item.kind.clone(), item.at.map(|p| p.map(f64::to_bits)), index, geometry))
    };
    Some(MeasuredKey { value: kept.value.clone(), items: kept.items.iter().zip(items).map(of).collect::<Option<_>>()? })
}

/// Measure `kept`, all of whose `items` were found, unless nothing it measures has changed or
/// moved since it was measured last. A number read off the display mesh is never remembered: the
/// mesh is not the body's geometry.
fn measure_changed(s: Option<&Session>, cache: &Mutex<MeasuredCache>, scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> Result<Number> {
    let key = measured_key(scene, kept, items);
    if let Some(key) = &key
        && let Ok(cache) = cache.lock()
        && let Some(number) = cache.0.get(key)
    {
        return Ok(*number);
    }
    let number = measure(s, scene, &kept.value, items.iter().filter_map(|i| i.pick.clone().ok()).collect())?;
    if let Some(key) = key.filter(|_| number.exact)
        && let Ok(mut cache) = cache.lock()
    {
        if cache.0.len() >= MAX_CACHED {
            cache.0.clear();
        }
        cache.0.insert(key, number);
    }
    Ok(number)
}

#[cfg(test)]
thread_local! {
    /// How many numbers this thread measured: those the cache gave are not among them.
    pub(super) static TIMES_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A number measured, whether it was read off the exact shape, and for a distance its two ends.
#[derive(Clone, Copy)]
struct Number {
    measure: Measure,
    value: f64,
    exact: bool,
    ends: Option<([f64; 3], [f64; 3])>,
}

/// Measure `value` of `picks` with `inspect.measure`.
fn measure(s: Option<&Session>, scene: &Scene, value: &str, picks: Vec<Value>) -> Result<Number> {
    let cmd = "measurement.list";
    let measure: Measure =
        serde_json::from_value(Value::from(value)).map_err(|_| bad(cmd, format!("this version can't measure `{value}`: update SolidCraft")))?;
    #[cfg(test)]
    TIMES_MEASURED.with(|c| c.set(c.get() + 1));
    let (out, on_mesh) = measure_items(s, &scene.world, &Value::Array(picks), false)?;
    let found = figure(measure, &out, on_mesh).filter(|n| n.value.is_finite());
    found.ok_or_else(|| {
        let of = match measure {
            Measure::Distance | Measure::MaxDistance => "two different items",
            Measure::CenterDistance => "two items, one of them round",
            Measure::Angle => "two flat faces or straight edges, or one arc",
            Measure::Diameter | Measure::Radius => "one round face, circle or arc",
            Measure::Length => "one edge",
            Measure::Area => "one face",
            Measure::Volume => "one closed body",
        };
        bad(cmd, format!("`{value}` is measured of {of}"))
    })
}

/// The number `measure` names in what `inspect.measure` answered.
fn figure(measure: Measure, out: &MeasuredItems, on_mesh: OnMesh) -> Option<Number> {
    let one = |key: &str| match out.items.as_slice() {
        [item] => item.get(key).and_then(Value::as_f64),
        _ => None,
    };
    let single = |v: &Option<Value>| v.as_ref().filter(|_| out.items.len() == 1).and_then(Value::as_f64);
    let (value, drawn, ends) = match measure {
        Measure::Distance => (out.distance_mm, on_mesh.distance, out.from.zip(out.to)),
        Measure::CenterDistance => (out.center_distance, on_mesh.center_distance, out.center_from.zip(out.center_to)),
        Measure::MaxDistance => (out.max, on_mesh.max, out.max_from.zip(out.max_to)),
        Measure::Angle => (out.angle_deg.as_ref().and_then(Value::as_f64), on_mesh.angle, None),
        Measure::Diameter => (single(&out.diameter), on_mesh.round, None),
        Measure::Radius => (single(&out.radius), on_mesh.round, None),
        Measure::Length => (one("length_mm"), on_mesh.length, None),
        Measure::Area => (one("area_mm2"), on_mesh.area, None),
        Measure::Volume => (one("volume_mm3"), on_mesh.volume, None),
    };
    let ends = ends.filter(|(a, b)| a.iter().chain(b).all(|c| c.is_finite()));
    Some(Number { measure, value: value?, exact: !drawn, ends })
}

/// The numbers parameters were measured at, of every design: evaluating has no session to keep them.
static AT_STEPS: LazyLock<Mutex<MeasuredCache>> = LazyLock::new(Default::default);

/// Let the evaluation measure what a design keeps ([`solidcraft_doc::measurements::set_gauge`]).
pub(crate) fn install() {
    solidcraft_doc::measurements::set_gauge(gauge);
}

/// Each of `kept` measured in the model after the last of `steps`: its parameter's value.
fn gauge(doc: &Document, kept: &[&KeptMeasurement], steps: &[(u64, Arc<ModelState>)]) -> Vec<Gauged> {
    let Some(scene) = Scene::after(doc, steps) else {
        return kept.iter().map(|_| Err("there is no body at the step it is measured after".into())).collect();
    };
    kept.iter().map(|m| gauge_one(doc, &AT_STEPS, &scene, m)).collect()
}

fn gauge_one(doc: &Document, cache: &Mutex<MeasuredCache>, scene: &Scene, kept: &KeptMeasurement) -> Gauged {
    if let Some(why) = no_parameter(kept) {
        return Err(why.into());
    }
    let mut components = Vec::new();
    let items: Vec<Stand> = kept
        .items
        .iter()
        .take(3)
        .map(|item| {
            let stand = stand(doc, scene, item);
            components.extend(scene.placed.iter().find(|p| stand.pick.is_ok() && p.world == stand.row.body).map(|p| p.component));
            stand
        })
        .collect();
    if let Some((_, why)) = missing(&items) {
        return Err(why);
    }
    if components.windows(2).any(|w| w.first() != w.last()) {
        return Err("its two bodies are in different components there, and components are placed after every step".into());
    }
    let number = measure_changed(None, cache, scene, kept, &items).map_err(|e| plain(&e))?;
    if !number.exact {
        return Err(NOT_EXACT.into());
    }
    Ok(if number.measure == Measure::Angle { number.value.to_radians() } else { number.value })
}

const NOT_EXACT: &str = "it can only be read off the display mesh, which is about right but not exact";

/// Why `kept` can never be a parameter, whatever the model (`None`: it can).
fn no_parameter(kept: &KeptMeasurement) -> Option<&'static str> {
    if kept.kind().is_none() {
        return Some("this version can't measure it: update SolidCraft");
    }
    let between = kept.items.windows(2).any(|w| w.first().map(|i| &i.path) != w.last().map(|i| &i.path));
    between.then_some("it is between two placed components, and components are placed after every step of the timeline")
}

/// The step `kept` is measured after as a parameter: the earliest one from which it is there and
/// gives the number it gives at the end. Or why it can't be a parameter.
fn step_of(s: &Session, kept: &KeptMeasurement) -> std::result::Result<u64, String> {
    /// Most steps the number is worked out at on the way back.
    const TRIES: usize = 64;
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let results = s.model.results.iter().take(marker).filter(|r| !r.skipped);
    let steps: Vec<(u64, Arc<ModelState>)> = results.map(|r| (r.id, r.state.clone())).collect();
    let at = |n: usize| {
        let scene = Scene::after(&s.doc, steps.get(..n)?)?;
        let bodies: Vec<String> = kept.items.iter().map(|i| stand(&s.doc, &scene, i).row.body).collect();
        gauge_one(&s.doc, &s.measured_cache, &scene, kept).ok().map(|v| (v, bodies))
    };
    let last = steps.len();
    let scene = Scene::after(&s.doc, &steps).ok_or("the design has no body yet")?;
    let end = gauge_one(&s.doc, &s.measured_cache, &scene, kept)?;
    drop(scene);
    let geometry = |n: usize, bodies: &[String]| -> Option<Vec<(u64, u64)>> {
        let state = &steps.get(n.checked_sub(1)?)?.1;
        bodies.iter().map(|b| state.body(b).and_then(|b| Some((b.feature, b.geometry_key()?)))).collect()
    };
    let (mut found, mut bodies) = (last, at(last).map(|(_, b)| b).unwrap_or_default());
    let mut n = last;
    for _ in 0..TRIES {
        // Back over the steps that left its bodies alone, to the last one that did not.
        let now = geometry(n, &bodies);
        while n > 1 && now.is_some() && geometry(n - 1, &bodies) == now {
            n -= 1;
        }
        // (`n` itself is looked at again: a body can be the same and its faces named otherwise)
        match at(n).filter(|(v, _)| (v - end).abs() <= 1e-9 * end.abs().max(1.0)) {
            Some((_, b)) => (found, bodies) = (n, b),
            None => break,
        }
        if n <= 1 {
            break;
        }
        n -= 1;
    }
    let step = found.checked_sub(1).and_then(|i| steps.get(i)).map(|(id, _)| *id);
    step.ok_or_else(|| "the design has no step yet".into())
}

/// The models after the steps the measurements of one call are measured after, by feature id.
#[derive(Default)]
struct Steps(HashMap<u64, std::result::Result<Scene, String>>);

impl Steps {
    /// What `kept` is as a parameter.
    fn measure(&mut self, s: &Session, kept: &KeptMeasurement) -> Gauged {
        let problem = s.doc.measured_place(kept).and_then(|d| d.problem);
        let step = match (problem, kept.after) {
            (Some(why), _) => return Err(why),
            (None, None) => return Err("it is no parameter".into()),
            (None, Some(step)) => step,
        };
        let scene = self.0.entry(step).or_insert_with(|| {
            let steps = s.model.steps_to(&s.doc, kept)?;
            Scene::after(&s.doc, &steps).ok_or_else(|| "there is no body there".into())
        });
        gauge_one(&s.doc, &s.measured_cache, scene.as_ref().map_err(|e| e.clone())?, kept)
    }
}

/// What the row of `kept` says of its parameter: its name and what it is there, or why it is none.
fn parameter(s: &Session, steps: &mut Steps, kept: &KeptMeasurement, exact: Option<bool>) -> MeasurementParameter {
    let mut out = MeasurementParameter { name: kept.param.clone(), after: None, feature: None, value: None, why: None };
    if kept.param.is_none() {
        let why = no_parameter(kept).or((exact == Some(false)).then_some(NOT_EXACT));
        out.why = Some(why.unwrap_or("rename it or pick what it measures again to use it in expressions").into());
        return out;
    }
    out.feature = kept.after;
    out.after = kept.after.and_then(|id| s.doc.feature(id)).map(|f| f.name.clone());
    match steps.measure(s, kept) {
        Ok(v) => out.value = Some(if kept.value == "angle" { v.to_degrees() } else { v }),
        Err(why) => out.why = Some(why),
    }
    out
}

/// `live`, with the kept measurements that nothing uses yet: a list of the parameters shows what
/// they are too.
pub(super) fn with_measured_values(
    s: &Session,
    mut live: std::collections::BTreeMap<String, solidcraft_doc::expr::Value>,
) -> std::collections::BTreeMap<String, solidcraft_doc::expr::Value> {
    let mut steps = Steps::default();
    for d in s.doc.measured_params().into_iter().filter(|d| d.value.is_none() && d.problem.is_none()) {
        let Some(kept) = s.doc.measured_param(&d.name) else { continue };
        if let Ok(v) = steps.measure(s, kept) {
            live.insert(d.name, solidcraft_doc::expr::Value::of_kind(d.kind, v));
        }
    }
    live
}

/// Before a command runs: measure the kept measurements its parameters name and that nothing used
/// so far, so its expressions can read them.
pub(crate) fn ready(s: &mut Session, params: &Value) {
    fn names(v: &Value, name: &str) -> bool {
        match v {
            Value::String(text) => text.contains(name),
            Value::Array(all) => all.iter().any(|v| names(v, name)),
            Value::Object(all) => all.iter().any(|(k, v)| k == name || names(v, name)),
            _ => false,
        }
    }
    if s.doc.measurements.iter().any(|m| m.param.is_some()) {
        let doc = s.doc.clone();
        s.model.measure_wanted(&doc, &|name| names(params, name));
    }
}

/// What `picks` name in the design, as it is kept.
fn capture(s: &Session, scene: &Scene, picks: &[MeasurementPick], cmd: &str) -> Result<Vec<MeasuredItem>> {
    if picks.is_empty() || picks.len() > 2 {
        return Err(bad(cmd, "`items` must hold one or two things to measure"));
    }
    picks.iter().map(|p| capture_one(s, scene, p, cmd)).collect()
}

fn capture_one(s: &Session, scene: &Scene, pick: &MeasurementPick, cmd: &str) -> Result<MeasuredItem> {
    let no_body = || bad(cmd, format!("no body `{}`", pick.body));
    let shown = scene.world.body(&pick.body).ok_or_else(no_body)?;
    let placed = scene.placed.iter().find(|p| p.world == pick.body).ok_or_else(no_body)?;
    let own = scene.own.body(&placed.body).ok_or_else(no_body)?;
    let mut item = MeasuredItem {
        body: placed.body.clone(),
        maker: own.feature,
        config: s.doc.configs.active.clone(),
        component: placed.component,
        path: placed.path.clone(),
        placed: placed_name(s, &placed.path),
        ..MeasuredItem::default()
    };
    let at = pick.at.as_ref().map(|p| p.0);
    let (what, names, on) = match pick.kind {
        MeasurementItemKind::Body => {
            item.kind = "body".into();
            return Ok(item);
        }
        _ if shown.body.is_mesh() => {
            return Err(bad(cmd, format!("`{}` is a mesh body, whose faces and edges have no lasting names: measure the whole body", pick.body)));
        }
        MeasurementItemKind::Face => ("face", solidcraft_doc::naming::face_names(own).to_vec(), face_picked(scene, shown, pick.index, at)),
        MeasurementItemKind::Edge => ("edge", markups::edge_face_names(own), edge_picked(shown, pick.index, at)),
    };
    if at.is_none() && pick.index.is_none() {
        return Err(bad(cmd, format!("say which {what} of `{}`: `at`, a point on it, or its `index`", pick.body)));
    }
    let (index, on) = on.ok_or_else(|| {
        let by = if at.is_some() { " at that point" } else { " with that index" };
        bad(cmd, format!("no {what} of `{}`{by}", pick.body))
    })?;
    let name = names.get(index).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, format!("this {what} of `{}` has no lasting name", pick.body)))?;
    // Of several with this name only the point tells which it is: one well inside it, then, not one
    // picked where it meets the next.
    let inside = if what == "face" {
        let several = markups::faces_named(own, name).len() > 1;
        several.then(|| shown.body.point_inside_face(index).ok()).flatten().filter(|p| p.is_finite())
    } else {
        let several = names.iter().filter(|n| markups::same_edge_faces(n, name)).count() > 1;
        several.then(|| solidcraft_kernel::edge_middle(&shown.body, index).ok().flatten()).flatten()
    };
    let on = inside.unwrap_or(on);
    let back = solidcraft_kernel::affine::inverse(&placed.frame).map_err(|e| bad(cmd, e.to_string()))?;
    item.kind = what.into();
    item.name = name.clone();
    let at = scene.timeline.made_at(&own.name, own.feature, solidcraft_doc::apply_point(&back, on));
    item.at = Some(markups::point(at.ok_or_else(|| bad(cmd, format!("the point on `{}` can't be kept", pick.body)))?));
    Ok(item)
}

/// The face picked on `shown` and the point of it picked, by its exact surface.
fn face_picked(scene: &Scene, shown: &ModelBody, index: Option<usize>, at: Option<Vec3>) -> Option<(usize, Vec3)> {
    match (index, at) {
        (Some(i), _) if i >= shown.body.face_count() => None,
        (Some(i), Some(at)) => Some((i, shown.body.point_lies_on_face(i, at, markups::reach(shown)).ok()??)),
        (Some(i), None) => Some((i, markups::point_on(shown, i)?)),
        (None, at) => markups::face_at(&scene.world, Some(shown), at?).map(|(_, i, on)| (i, on)),
    }
}

/// The edge picked on `shown` and the point of it picked, by its exact curve.
fn edge_picked(shown: &ModelBody, index: Option<usize>, at: Option<Vec3>) -> Option<(usize, Vec3)> {
    let body = &shown.body;
    let edges = body.topology().edge_count();
    let nearest = |i: usize, p: Vec3| solidcraft_kernel::edge_closest_point(body, i, p).ok().flatten();
    let near = |i: usize, p: Vec3| nearest(i, p).filter(|q| q.dist(p) <= markups::reach(shown)).map(|q| (i, q));
    match (index, at) {
        (Some(i), _) if i >= edges => None,
        (Some(i), Some(at)) => near(i, at),
        (Some(i), None) => Some((i, nearest(i, body.exact_bounds().ok()?.center())?)),
        (None, at) => {
            let at = at?;
            (0..edges).filter_map(|i| near(i, at)).min_by(|a, b| a.1.dist(at).total_cmp(&b.1.dist(at)))
        }
    }
}

/// Why a picked item can't be kept: the design has no lasting way back to it yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotKept {
    /// A corner, a snap point or a point of a point cloud.
    Point,
    /// A sketch's curve, point or region.
    Sketch,
    /// A plane, an axis or a construction point, and whatever else is no face, edge or body.
    Construction,
    /// A face or an edge of a mesh body.
    Mesh,
    /// The cut face of a section, or an edge or a corner of one, which go with the section.
    CutFace,
}

impl Session {
    /// Why `measurement.add` can't keep the picked `sel` (`None`: it can).
    pub fn measurement_refusal(&self, sel: &Sel) -> Option<NotKept> {
        match sel {
            Sel::Body { .. } => None,
            Sel::Face { body, .. } | Sel::Edge { body, .. } => {
                let mesh = self.world_state().is_ok_and(|st| st.body(body).is_some_and(|b| b.body.is_mesh()));
                mesh.then_some(NotKept::Mesh)
            }
            Sel::CutFace { .. } | Sel::CutEdge { .. } | Sel::CutVertex { .. } => Some(NotKept::CutFace),
            Sel::Vertex { .. } | Sel::PointCloudPoint { .. } => Some(NotKept::Point),
            Sel::SketchCurve { .. }
            | Sel::SketchPoint { .. }
            | Sel::PlacedSketchPoint { .. }
            | Sel::SketchMidpoint { .. }
            | Sel::ExternalSketchCurve { .. }
            | Sel::ExternalSketchPoint { .. }
            | Sel::SketchConstraint { .. }
            | Sel::Profile { .. } => Some(NotKept::Sketch),
            Sel::Plane { .. }
            | Sel::ConstructionPoint { .. }
            | Sel::Axis { .. }
            | Sel::JointOrigin { .. }
            | Sel::Occurrence { .. }
            | Sel::Feature { .. }
            | Sel::Drawing { .. } => Some(NotKept::Construction),
        }
    }

    /// The picked `sel` as an item of `measurement.add`: the face or edge measured, and the point
    /// picked when it lies on it (a click on one half of a wall can stand for the other half).
    pub fn measurement_item(&self, sel: &Sel) -> std::result::Result<Value, NotKept> {
        if let Some(why) = self.measurement_refusal(sel) {
            return Err(why);
        }
        let (face, body, index, point) = match sel {
            Sel::Face { body, index, point } => (true, body, *index, *point),
            Sel::Edge { body, index, point } => (false, body, *index, *point),
            Sel::Body { name } => return Ok(json!({"type": "body", "body": name})),
            _ => return Err(NotKept::Construction),
        };
        let mut item = json!({"type": if face { "face" } else { "edge" }, "body": body, "index": index});
        let on = self.world_state().ok().and_then(|st| {
            let shown = st.body(body)?;
            if face {
                shown.body.point_lies_on_face(index, point, markups::reach(shown)).ok().flatten()
            } else {
                edge_picked(shown, Some(index), Some(point)).map(|(_, on)| on)
            }
        });
        if let Some(on) = on {
            item["at"] = json!(markups::point(on));
        }
        Ok(item)
    }
}

/// Read a call's parameters, already checked against their contract.
fn read<T: serde::de::DeserializeOwned>(p: &Value, cmd: &str) -> Result<T> {
    serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))
}

/// The answer `row` as JSON.
fn reply<T: serde::Serialize>(row: T, cmd: &str) -> Result<Value> {
    serde_json::to_value(row).map_err(|e| bad(cmd, e.to_string()))
}

fn checked_name(name: &str, cmd: &str) -> Result<String> {
    let name = name.trim();
    if !KeptMeasurement::name_is_valid(name) {
        return Err(bad(cmd, format!("`name` must be 1 to {MAX_MEASUREMENT_NAME_CHARS} characters on one line")));
    }
    Ok(name.to_string())
}

/// What `measure` is called and the first number no measurement has with it: `Distance 1`.
fn free_name(s: &Session, measure: Measure) -> String {
    let base = match measure {
        Measure::Distance => "Distance",
        Measure::CenterDistance => "Centre distance",
        Measure::MaxDistance => "Farthest distance",
        Measure::Angle => "Angle",
        Measure::Diameter => "Diameter",
        Measure::Radius => "Radius",
        Measure::Length => "Length",
        Measure::Area => "Area",
        Measure::Volume => "Volume",
    };
    let taken: std::collections::HashSet<&str> = s.doc.measurements.iter().map(|m| m.name.as_str()).collect();
    (1..=taken.len() + 1).map(|n| format!("{base} {n}")).find(|n| !taken.contains(n.as_str())).unwrap_or_else(|| base.to_string())
}

/// `kept` measured now, refused when it gives no number.
fn measured(s: &Session, scene: &Scene, kept: &KeptMeasurement, cmd: &str) -> Result<MeasurementRow> {
    let row = row(s, scene, kept)?;
    match row.state {
        State::Ok => Ok(row),
        _ => Err(bad(cmd, row.why.unwrap_or_else(|| "this can't be measured".into()))),
    }
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "measurement.add";
    let given: MeasurementAddParams = read(p, CMD)?;
    if s.doc.measurements.len() >= MAX_MEASUREMENTS {
        return Err(bad(CMD, format!("a design keeps at most {MAX_MEASUREMENTS} measurements")));
    }
    let name = match &given.name {
        Some(name) => checked_name(name, CMD)?,
        None => free_name(s, given.value),
    };
    let scene = Scene::new(s)?;
    let items = capture(s, &scene, &given.items, CMD)?;
    let value = serde_json::to_value(given.value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let mut kept = KeptMeasurement { id: ObjectId::numbered(0), name, value, items, param: None, after: None };
    let mut row = measured(s, &scene, &kept, CMD)?;
    // What can't be a parameter is kept all the same: the row says why.
    if let Ok(after) = step_of(s, &kept) {
        (kept.param, kept.after) = (Some(s.doc.measured_param_name(&kept.name, None)), Some(after));
    }
    let d = s.doc_mut();
    kept.id = d.new_object_id()?;
    row.id = kept.id;
    d.measurements.push(kept.clone());
    row.parameter = Some(parameter(s, &mut Steps::default(), &kept, row.exact));
    reply(row, CMD)
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    const CMD: &str = "measurement.list";
    if s.doc.measurements.is_empty() {
        return reply(MeasurementList { measurements: Vec::new() }, CMD);
    }
    let scene = Scene::new(s)?;
    // A file written by hand can hold more than a design keeps: the rest is left in the file.
    let mut measurements = Vec::new();
    let mut steps = Steps::default();
    for kept in s.doc.measurements.iter().take(MAX_MEASUREMENTS) {
        // The Measure window lists them beside its thread and stops when the design changes.
        if solidcraft_doc::progress::cancelled() {
            return Err(EngineError::Cancelled(CMD.into()));
        }
        let mut row = row(s, &scene, kept)?;
        row.parameter = Some(parameter(s, &mut steps, kept, row.exact));
        measurements.push(row);
    }
    reply(MeasurementList { measurements }, CMD)
}

/// Where the measurement `id` is in the design's list.
fn index_of(s: &Session, id: u64, cmd: &str) -> Result<usize> {
    let id = ObjectId::numbered(id);
    s.doc.measurements.iter().position(|m| m.id == id).ok_or_else(|| bad(cmd, format!("no measurement {id}")))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "measurement.edit";
    let given: MeasurementEditParams = read(p, CMD)?;
    let i = index_of(s, given.measurement, CMD)?;
    if given.name.is_none() && given.items.is_none() {
        return Err(bad(CMD, "give its new `name`, or the `items` to measure from now on"));
    }
    let mut kept = s.doc.measurements.get(i).cloned().ok_or_else(|| bad(CMD, "no such measurement"))?;
    if let Some(name) = &given.name {
        kept.name = checked_name(name, CMD)?;
    }
    let scene = Scene::new(s)?;
    let mut row = match &given.items {
        Some(items) => {
            kept.items = capture(s, &scene, items, CMD)?;
            measured(s, &scene, &kept, CMD)?
        }
        // A lost one can be renamed.
        None => row(s, &scene, &kept)?,
    };
    drop(scene);
    let old = kept.param.clone();
    // Measured where it was before, if what was picked now is there: what uses it stays after it.
    let stays = old.is_some() && (given.items.is_none() || Steps::default().measure(s, &kept).is_ok());
    if !stays {
        match step_of(s, &kept) {
            Ok(after) => kept.after = Some(after),
            Err(why) => {
                if let Some(old) = &old {
                    refuse_used(s, old, &format!("measure this instead: {why}"), CMD)?;
                }
                (kept.param, kept.after) = (None, None);
            }
        }
    }
    let mut next = (*s.doc).clone();
    if kept.after.is_some() {
        let name = if given.name.is_some() || old.is_none() {
            next.measured_param_name(&kept.name, old.as_deref())
        } else {
            old.clone().unwrap_or_default()
        };
        // Every expression that uses it follows its new name.
        if let Some(old) = old.as_deref().filter(|old| *old != name) {
            next.rename_param(old, &name)?;
        }
        kept.param = Some(name);
    }
    if let Some(slot) = next.measurements.get_mut(i) {
        *slot = kept.clone();
    }
    if given.items.is_some() {
        next.check_driven_timeline()?;
    }
    *s.doc_mut() = next;
    row.parameter = Some(parameter(s, &mut Steps::default(), &kept, row.exact));
    reply(row, CMD)
}

/// Refuse to `what` the measurement whose parameter is `name` while something uses it.
fn refuse_used(s: &Session, name: &str, what: &str, cmd: &str) -> Result<()> {
    let users = s.doc.param_users(name);
    if users.is_empty() {
        return Ok(());
    }
    let list = users.iter().map(|u| u.describe()).collect::<Vec<_>>().join(", ");
    // A feature's input is a parameter of its own (`d6`), which tells nobody which feature it is.
    let ids = s.doc.features_using_param(name);
    let features: Vec<String> = ids.iter().filter_map(|id| s.doc.feature(*id)).map(|f| format!("`{}`", f.name)).collect();
    let of = if features.is_empty() { String::new() } else { format!(" (in {})", features.join(", ")) };
    Err(bad(cmd, format!("`{name}` is used by {list}{of}, so it can't {what}")))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "measurement.delete";
    let given: MeasurementDeleteParams = read(p, CMD)?;
    let i = index_of(s, given.measurement, CMD)?;
    if let Some(name) = s.doc.measurements.get(i).and_then(|m| m.param.clone()) {
        refuse_used(s, &name, "be deleted", CMD)?;
    }
    let gone = s.doc_mut().measurements.remove(i);
    reply(MeasurementDeleted { deleted: gone.id }, CMD)
}
