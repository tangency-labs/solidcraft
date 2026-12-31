//! Kept measurements (`measurement.*`, #39287): a distance, a diameter and so on that the design
//! remembers and measures again. The design keeps what is measured, never the number.
//!
//! A kept measurement finds its faces, edges and bodies as a review markup does, through the same
//! code ([`super::markups::stand`]): by the lasting name, then the point picked, with exact
//! geometry. It looks in the bodies as their own components have them, so a moved component keeps
//! its measurements, and then takes the placement it was picked in, so two placements of one
//! component stay two things. The numbers are `inspect.measure`'s. Adding or editing a measurement
//! reads its row. Other design edits leave the work to `measurement.list` ([`MeasuredCache`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::measurements::{KeptMeasurement, MAX_MEASUREMENT_NAME_CHARS, MAX_MEASUREMENTS, MeasuredItem};
use solidcraft_doc::{Mat, ModelBody, ModelState};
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
    MeasurementAddParams, MeasurementCallout, MeasurementCalloutParams, MeasurementDeleteParams, MeasurementDeleted, MeasurementEditParams,
    MeasurementItem, MeasurementItemKind, MeasurementList, MeasurementListParams, MeasurementPick, MeasurementRow, MeasurementState as State,
    MeasurementValue as Measure,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const ADD: TypedContract<MeasurementAddParams> = TypedContract::new();
const LIST: TypedContract<MeasurementListParams> = TypedContract::new();
const EDIT: TypedContract<MeasurementEditParams> = TypedContract::new();
const CALLOUT: TypedContract<MeasurementCalloutParams> = TypedContract::new();
const DELETE: TypedContract<MeasurementDeleteParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("measurement.add", "Keep Measurement", crate::checked!("measurement.add", add))
        .icon("measure")
        .contract(&ADD)
        .output(output_schema_for::<MeasurementRow>)
        .params("name?; value: distance|center_distance|max_distance|angle (of two items) or diameter|radius|length|area|volume|angle (of one); items: one or two of {type: face|edge|body, body, at?: [x,y,z] on the face or edge, index?}; show_callout?: bool (show it in the view, and the Measurements folder with it; default false) → the measurement, as measurement.list gives it"),
    CommandSpec::new("measurement.list", "List Kept Measurements", crate::checked!("measurement.list", list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<MeasurementList>)
        .noundo()
        .read_only()
        .params("→ measurements: [{id, name, value, state: ok|not_now|lost|unchecked, show_callout?, callout_position?, mm? or deg? or mm2? or mm3?, exact?, from?, to?, why?, items: [{type, body, index?, at?, name?, occurrence?, state}]}], measured in the design as it is shown now"),
    CommandSpec::new("measurement.edit", "Edit Kept Measurement", crate::checked!("measurement.edit", edit))
        .icon("edit")
        .contract(&EDIT)
        .output(output_schema_for::<MeasurementRow>)
        .params("measurement: id; name?: the new name; items?: what to measure from now on, as in measurement.add → the measurement, as measurement.list gives it"),
    CommandSpec::new("measurement.callout", "Set Measurement Callout", crate::checked!("measurement.callout", callout))
        .icon("measure")
        .contract(&CALLOUT)
        .output(output_schema_for::<MeasurementCallout>)
        .doc_only()
        .params("measurement: id; visible: bool; position?: [x,y] in view fractions (0 to 1) → measurement, visible, position?"),
    CommandSpec::new("measurement.delete", "Delete Kept Measurement", crate::checked!("measurement.delete", delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<MeasurementDeleted>)
        .doc_only()
        .params("measurement: id → deleted: id"),
];

/// The Browser's Measurements folder (`Visibility::hidden_folders`): hidden, it keeps every callout
/// out of the view and changes none of them.
pub const MEASUREMENTS_FOLDER: &str = "c0/measurements";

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
        let mut of_body: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, p) in placed.iter().enumerate() {
            of_body.entry(p.body.clone()).or_default().push(i);
        }
        Ok(Scene { own, world, placed, of_body, timeline: Timeline::of(s) })
    }

    /// The placement of `body` that `item` was picked in, or where that stands now.
    fn placement(&self, s: &Session, item: &MeasuredItem, body: &str) -> std::result::Result<&Placed, (State, String)> {
        let all = || self.of_body.get(body).into_iter().flatten().filter_map(|i| self.placed.get(*i));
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
            && item.path.get(shared(found)..).is_some_and(|rest| the_only_way(s, rest))
            && !self.timeline.transferred_from(s, item.component, &item.body, item.maker)
        {
            return Ok(found);
        }
        // Never another placement than the one picked: that would be another number.
        let what = if item.placed.is_empty() { format!("the component with `{body}`") } else { format!("the component `{}`", item.placed) };
        if !item.path.is_empty() {
            let occurrence = Anchor::Occurrence { path: item.path.clone(), name: item.placed.clone(), at: None };
            if let Found::Gone { why, .. } = markups::stand(s, &self.own, &occurrence, &MEASURED).0 {
                return Err((State::Lost, why));
            }
        }
        let component = item.path.last().map_or(Some(0), |id| s.doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.component));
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

/// Whether each of the occurrences `ids` is there and is the only placement of its component in
/// its parent: what was in it was in no other one.
fn the_only_way(s: &Session, ids: &[u64]) -> bool {
    let placed: Vec<_> = if ids.is_empty() { Vec::new() } else { s.doc.active_occurrences().map(|o| (o.id, (o.parent, o.component))).collect() };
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
fn find<'a>(s: &Session, scene: &'a Scene, item: &MeasuredItem) -> std::result::Result<Spot<'a>, (State, String)> {
    if item.deferred.is_some() && s.doc.links.get(&item.component).is_some_and(|link| link.feature == item.maker) {
        return Err((State::NotNow, format!("the body `{}` is not available in the linked design now", item.body)));
    }
    if item.deferred.is_some() {
        return Err((State::Lost, format!("the link that supplied `{}` no longer exists", item.body)));
    }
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
    let (found, on) = markups::stand_on(s, &scene.own, &anchor, &MEASURED, &put);
    let at = match found {
        Found::Hidden { why, .. } => return Err((State::NotNow, why)),
        Found::Gone { why, .. } => return Err((State::Lost, why)),
        Found::Unchecked { why } => return Err((State::Unchecked, why)),
        Found::Anchored { at } => at,
        Found::Moved { at, .. } => Some(at),
    };
    let (body, index) = on.ok_or_else(|| (State::Unchecked, format!("`{}` could not be found", item.body)))?;
    let placed = scene.placement(s, item, body.definition_name())?;
    Ok(Spot { body, index, at, placed })
}

/// Where one item stands now.
struct Stand {
    row: MeasurementItem,
    /// The item as `inspect.measure` takes it, or why it can't be measured.
    pick: std::result::Result<Value, String>,
}

fn stand(s: &Session, scene: &Scene, item: &MeasuredItem) -> Stand {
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
    match find(s, scene, item) {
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
    standing_with(s, |_, _| {})
}

/// Where each available pick stands and where to split the path of a temporarily unavailable
/// one at the new link. An already lost pick must never be revived by the import.
pub(super) fn standing_for_link(s: &Session, inside: &BTreeSet<u64>, own: &BTreeSet<u64>) -> (Vec<Option<Stood>>, Waiting) {
    let mut waiting = BTreeMap::new();
    let stood = standing_with(s, |index, item| {
        if inside.contains(&item.maker)
            && let Some(at) = item.path.iter().position(|o| own.contains(o))
        {
            // One that waits for a link inside goes along as what that link will bring back.
            let mut item = item.clone();
            let body = item.deferred.as_ref().map(|source| source.body.clone());
            if body.is_none_or(|body| resume_linked(&s.doc, &mut item, &body)) {
                waiting.insert(index, (at + 1, item));
            }
        }
    });
    (stood, waiting)
}

fn standing_with(s: &Session, mut unavailable: impl FnMut(usize, &MeasuredItem)) -> Vec<Option<Stood>> {
    if s.doc.measurements.is_empty() {
        return Vec::new();
    }
    let Ok(scene) = Scene::new(s) else { return Vec::new() };
    let stood = |(index, item): (usize, &MeasuredItem)| {
        let spot = match find(s, &scene, item) {
            Ok(spot) => spot,
            Err((State::NotNow, _)) => {
                unavailable(index, item);
                return None;
            }
            Err(_) => return None,
        };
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
    s.doc.measurements.iter().flat_map(|m| &m.items).enumerate().map(stood).collect()
}

/// The picks a link is to bring back, by their place among all: where to split each one's path,
/// and the pick.
pub(super) type Waiting = BTreeMap<usize, (usize, MeasuredItem)>;

/// `item`, which waits for a linked body, on that body, `local` here. `false`, and nothing changed,
/// where the link does not say which placement it is in.
pub(super) fn resume_linked(doc: &solidcraft_doc::Document, item: &mut MeasuredItem, local: &str) -> bool {
    let Some(source) = &item.deferred else { return false };
    // A link that keeps the design's components has the body in the one it is in there. Any other
    // has it in the linked component itself.
    if let Some(tree) = doc.links.get(&item.component).and_then(|link| link.tree.as_ref()) {
        let Some(inside) = source.path.iter().map(|o| tree.occurrences.get(o).copied()).collect::<Option<Vec<_>>>() else { return false };
        if !stand_inside(doc, item, inside) {
            return false;
        }
    }
    item.resume_linked_body(local);
    true
}

/// Put `item` in the placement `inside` the one it is in.
fn stand_inside(doc: &solidcraft_doc::Document, item: &mut MeasuredItem, inside: Vec<u64>) -> bool {
    let Some(last) = inside.last() else { return true };
    let Some(occurrence) = doc.occurrences.iter().find(|o| o.id == *last) else { return false };
    (item.component, item.placed) = (occurrence.component, occurrence.name.clone());
    item.path.extend(inside);
    true
}

/// The history a link's bodies are made by came in its place: a pick that waited for the link's
/// Import `import` waits for the copied feature that makes its body.
pub(super) fn wait_for_history(s: &mut Session, component: u64, import: u64, copied: &super::component_clone::Copied) {
    let maps = &copied.config_maps;
    let waits = |item: &MeasuredItem| item.component == component && item.maker == import && item.deferred.is_some();
    if !s.doc.measurements.iter().flat_map(|m| &m.items).any(waits) {
        return;
    }
    let mut measurements = s.doc.measurements.clone();
    for item in measurements.iter_mut().flat_map(|m| &mut m.items).filter(|item| waits(item)) {
        let mut found = item.clone();
        let Some(source) = found.deferred.take() else { continue };
        let Some(&maker) = maps.features.get(&source.maker) else { continue };
        let Some(inside) = source.path.iter().map(|o| copied.occurrences.get(o).copied()).collect::<Option<Vec<_>>>() else { continue };
        let faces = found.name.split('|').filter(|name| !name.is_empty());
        let faces = faces.map(|name| super::component_clone_assembly::face_name(name, &maps.features, &maps.bodies));
        let Some(mut faces) = faces.collect::<Option<Vec<_>>>() else { continue };
        faces.sort_unstable();
        if !stand_inside(&s.doc, &mut found, inside) {
            continue;
        }
        found.name = faces.join("|");
        found.body = maps.bodies.get(&source.body).cloned().unwrap_or(source.body);
        found.maker = maker;
        *item = found;
    }
    s.doc_mut().measurements = measurements;
}

/// Keep the placement outside the link here and the remaining path in the source design.
pub(super) fn defer_link(s: &mut Session, waiting: &Waiting, component: u64, import: u64) {
    if waiting.is_empty() {
        return;
    }
    let mut measurements = s.doc.measurements.clone();
    for (index, item) in measurements.iter_mut().flat_map(|m| &mut m.items).enumerate() {
        let Some((split, pick)) = waiting.get(&index) else { continue };
        *item = pick.clone();
        item.deferred = Some(solidcraft_doc::measurements::MeasuredSource {
            maker: item.maker,
            body: item.body.clone(),
            path: item.path.split_off((*split).min(item.path.len())),
        });
        item.placed = placed_name(s, &item.path);
        item.component = component;
        item.maker = import;
    }
    s.doc_mut().measurements = measurements;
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
    let items: Vec<Stand> = kept.items.iter().take(3).map(|i| stand(s, scene, i)).collect();
    let mut row = MeasurementRow {
        id: kept.id,
        name: kept.name.clone(),
        show_callout: kept.show_callout,
        callout_position: kept.callout_position,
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
        items: Vec::new(),
    };
    // What is lost stays lost, so it is said before what may come back.
    let first = |state: State| items.iter().filter(|i| i.row.state == state).find_map(|i| i.pick.as_ref().err());
    let missing = [State::Lost, State::NotNow, State::Unchecked].into_iter().find_map(|state| first(state).map(|why| (state, why.clone())));
    if let Some((state, why)) = missing {
        (row.state, row.why) = (state, Some(why));
    } else {
        match measure_changed(s, scene, kept, &items) {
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
    items: Vec<MeasuredPick>,
}

#[derive(PartialEq, Eq, Hash)]
struct MeasuredPick {
    // measure_items removes duplicate picks by world body and index. Two occurrences can
    // have identical geometry at the same place and still be two different picks.
    body: String,
    kind: String,
    at: Option<[u64; 3]>,
    index: Option<u64>,
    geometry: u64,
}

/// What `kept` found at `items` is remembered by (`None`: it is measured each time). A volume is,
/// since a sheet's perforations are taken off it and are no part of its body.
fn measured_key(scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> Option<MeasuredKey> {
    if kept.value == "volume" {
        return None;
    }
    let of = |(item, found): (&MeasuredItem, &Stand)| {
        let geometry = scene.world.body(&found.row.body)?.geometry_key()?;
        let index = found.pick.as_ref().ok()?.get("index").and_then(Value::as_u64);
        Some(MeasuredPick { body: found.row.body.clone(), kind: item.kind.clone(), at: item.at.map(|p| p.map(f64::to_bits)), index, geometry })
    };
    Some(MeasuredKey { value: kept.value.clone(), items: kept.items.iter().zip(items).map(of).collect::<Option<_>>()? })
}

/// Measure `kept`, all of whose `items` were found, unless nothing it measures has changed or
/// moved since it was measured last. A number read off the display mesh is never remembered: the
/// mesh is not the body's geometry.
fn measure_changed(s: &Session, scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> Result<Number> {
    let key = measured_key(scene, kept, items);
    if let Some(key) = &key
        && let Ok(cache) = s.measured_cache.lock()
        && let Some(number) = cache.0.get(key)
    {
        return Ok(*number);
    }
    let number = measure(s, scene, &kept.value, items.iter().filter_map(|i| i.pick.clone().ok()).collect())?;
    if let Some(key) = key.filter(|_| number.exact)
        && let Ok(mut cache) = s.measured_cache.lock()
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
fn measure(s: &Session, scene: &Scene, value: &str, picks: Vec<Value>) -> Result<Number> {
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
    /// Whether a kept measurement accounts for this issued ID even after undo and a new edit.
    pub fn issued_for_measurement(&self, id: u64) -> bool {
        self.last_measurement_id == Some(id)
    }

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
    let mut kept = KeptMeasurement { id: ObjectId::numbered(0), name, value, items, show_callout: given.show_callout, callout_position: None };
    let mut row = measured(s, &scene, &kept, CMD)?;
    let d = s.doc_mut();
    kept.id = d.new_object_id()?;
    row.id = kept.id;
    d.measurements.push(kept);
    if given.show_callout {
        s.visibility.hidden_folders.retain(|key| key != MEASUREMENTS_FOLDER);
    }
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
    for kept in s.doc.measurements.iter().take(MAX_MEASUREMENTS) {
        // The Measure window lists them beside its thread and stops when the design changes.
        if solidcraft_doc::progress::cancelled() {
            return Err(EngineError::Cancelled(CMD.into()));
        }
        measurements.push(row(s, &scene, kept)?);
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
    let row = match &given.items {
        Some(items) => {
            kept.items = capture(s, &scene, items, CMD)?;
            measured(s, &scene, &kept, CMD)?
        }
        // A lost one can be renamed.
        None => row(s, &scene, &kept)?,
    };
    if let Some(slot) = s.doc_mut().measurements.get_mut(i) {
        *slot = kept;
    }
    reply(row, CMD)
}

// A display change works even for a missing reference. Never resolve geometry on a drag.
fn callout(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "measurement.callout";
    let given: MeasurementCalloutParams = read(p, CMD)?;
    let i = index_of(s, given.measurement, CMD)?;
    if given.position.is_some_and(|xy| xy.iter().any(|v| !(0.0..=1.0).contains(v))) {
        return Err(bad(CMD, "both coordinates of the callout position must be between 0 and 1"));
    }
    let kept = s.doc_mut().measurements.get_mut(i).ok_or_else(|| bad(CMD, "no such measurement"))?;
    kept.show_callout = given.visible;
    if given.position.is_some() {
        kept.callout_position = given.position;
    }
    reply(MeasurementCallout { measurement: kept.id, visible: kept.show_callout, position: kept.callout_position }, CMD)
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "measurement.delete";
    let given: MeasurementDeleteParams = read(p, CMD)?;
    let i = index_of(s, given.measurement, CMD)?;
    let gone = s.doc_mut().measurements.remove(i);
    reply(MeasurementDeleted { deleted: gone.id }, CMD)
}
