//! Kept measurements (`measurement.*`, #39287): a distance, a diameter and so on that the design
//! remembers and measures again. The design keeps what is measured, never the number.
//!
//! A kept measurement finds its faces, edges and bodies as a review markup does, through the same
//! code ([`super::markups::stand`]): by the lasting name, then the point picked, with exact
//! geometry. It looks in the bodies as their own components have them, so a moved component keeps
//! its measurements, and then takes the placement it was picked in, so two placements of one
//! component stay two things. The numbers are `inspect.measure`'s. Adding or editing a measurement
//! reads its row. Other design edits leave the work to `measurement.list` ([`MeasuredCache`]).
//!
//! A kept measurement is a read-only parameter too (#14145). As one it is measured by the same
//! code ([`gauge`]), in the model just after one step of the timeline, and only when an expression
//! uses it. That step is the earliest from which the number stays as it is ([`step_of`]), so
//! everything after it can use the number.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde_json::{Value, json};
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::measurements::{Gauged, KeptMeasurement, MAX_MEASUREMENT_NAME_CHARS, MAX_MEASUREMENTS, MeasuredAbout, MeasuredItem};
use solidcraft_doc::{Document, IDENTITY, Mat, ModelBody, ModelState};
use solidcraft_geom::Vec3Geom;
use solidcraft_io::markups::{Anchor, MAX_COORD};
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::markups::{self, Found, Words};
use super::measure_sel::{OnMesh, measure_items};
use super::measured_body::Timeline;
use super::measured_mass::{self, is_physical};
use crate::params::bad;
use crate::schema::inspect::MeasuredItems;
use crate::schema::measurements::{
    MeasurementAddParams, MeasurementCallout, MeasurementCalloutParams, MeasurementDeleteParams, MeasurementDeleted, MeasurementEditParams,
    MeasurementItem, MeasurementItemKind, MeasurementList, MeasurementListParams, MeasurementParameter, MeasurementParameterValue, MeasurementPart,
    MeasurementPick, MeasurementRow, MeasurementState as State, MeasurementValue as Measure,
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
        .params("name?; value: distance|center_distance|max_distance|angle (of two items), diameter|radius|length|area|volume|angle (of one), mass|volume|surface_area|center_of_mass|center_of_volume|inertia|principal_moments|radii_of_gyration (of bodies or one component, as component.properties gives them) or second_moments_of_area (of a flat face, with an edge along it the X axis); items: one or two of {type: face|edge|body, body, at?: [x,y,z] on the face or edge, index?}, any number of bodies for a mass and so on, or one {type: component, component?: id or name (default: the whole design), occurrence?: [placement ids]}; about?: of inertia, a point, {point} or {axis} as in component.properties (default: the centre of mass); show_callout?: bool (show it in the view, and the Measurements folder with it; default false) → the measurement, as measurement.list gives it"),
    CommandSpec::new("measurement.list", "List Kept Measurements", crate::checked!("measurement.list", list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<MeasurementList>)
        .noundo()
        .read_only()
        .params("→ measurements: [{id, name, value, state: ok|not_now|lost|unchecked, show_callout?, callout_position?, mm? or deg? or mm2? or mm3? or g? or g_mm2? or parts?: [{part, value, unit}], about?, exact?, from?, to?, why?, parameter?: {name, after, value or values: [{name, value}]}, items: [{type, body, index?, at?, name?, occurrence?, state}]}], measured in the design as it is shown now"),
    CommandSpec::new("measurement.edit", "Edit Kept Measurement", crate::checked!("measurement.edit", edit))
        .icon("edit")
        .contract(&EDIT)
        .output(output_schema_for::<MeasurementRow>)
        .params("measurement: id; name?: the new name; items?, about?: what to measure from now on, as in measurement.add → the measurement, as measurement.list gives it"),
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

/// Most things one measurement measures: bodies, of which a mass can have many.
const MAX_ITEMS: usize = 1000;

/// The Browser's Measurements folder (`Visibility::hidden_folders`): hidden, it keeps every callout
/// out of the view and changes none of them.
pub const MEASUREMENTS_FOLDER: &str = "c0/measurements";

/// How what a measurement measures is looked for, and how a reason speaks of it.
const MEASURED: Words = Words { renamed: false, on_it: "", done: "measured", gone: "no longer exists" };

/// The model as every measurement of one call reads it.
pub(super) struct Scene {
    /// Each body as its own component has it.
    pub(super) own: Arc<ModelState>,
    /// Each placement of each body, where the design shows it.
    world: Arc<ModelState>,
    placed: Vec<Placed>,
    /// The placements of each body, by its own name.
    of_body: HashMap<String, Vec<usize>>,
    /// What became of each body since the feature that made it.
    timeline: Timeline,
    /// The model after one step of the timeline, where a parameter is measured: bodies are as
    /// their components have them, and no placement of them is picked.
    pub(super) step: bool,
    /// The design as it is shown, or as it is after that step, and where its components are placed.
    design: Arc<Document>,
    places: OnceLock<Vec<(u64, Vec<u64>, Mat)>>,
    /// What the bodies of the measurements so far have of a mass, a centre and an inertia.
    pub(super) weighed: Mutex<Vec<measured_mass::Weighed>>,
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
        let design = match s.shown_document() {
            std::borrow::Cow::Borrowed(_) => s.doc.clone(),
            std::borrow::Cow::Owned(shown) => Arc::new(shown),
        };
        let placed: Vec<Placed> = design
            .body_frames_with_source(&own)
            .into_iter()
            .map(|(world, body, component, path, frame)| Placed { world, body, component, path, frame })
            .collect();
        Ok(Scene {
            of_body: by_body(&placed),
            own,
            world,
            placed,
            timeline: Timeline::of(s),
            step: false,
            design,
            places: OnceLock::new(),
            weighed: Mutex::default(),
        })
    }

    /// The model after the last of `steps`.
    fn after(doc: &Document, steps: &[(u64, Arc<ModelState>)]) -> Option<Scene> {
        let (last, own) = steps.last()?;
        let own = own.clone();
        // Placements a later step makes are not there yet.
        let mut design = doc.clone();
        design.marker = doc.features.iter().position(|f| f.id == *last).map(|i| i + 1);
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
        Some(Scene {
            of_body: by_body(&placed),
            world: own.clone(),
            own,
            placed,
            timeline,
            step: true,
            design: Arc::new(design),
            places: OnceLock::new(),
            weighed: Mutex::default(),
        })
    }

    /// The design whose placements stand here.
    pub(super) fn design(&self) -> &Document {
        &self.design
    }

    /// The coordinates of `component` at the placement `path` to the ones measured in: the design's,
    /// or after a step the component's own.
    pub(super) fn place(&self, component: u64, path: &[u64]) -> std::result::Result<Mat, String> {
        if self.step || path.is_empty() {
            return Ok(IDENTITY);
        }
        let places = self.places.get_or_init(|| self.design.placements());
        let found = places.iter().find(|(c, p, _)| *c == component && p == path).map(|(.., m)| *m);
        found.ok_or_else(|| "the component it measures is not placed now".into())
    }

    /// The body `stand` is on: its name in its own component, that component and the placement.
    pub(super) fn stands_on(&self, stand: &Stand) -> Option<(&str, u64, &[u64])> {
        let placed = self.placed.iter().find(|p| p.world == stand.row.body)?;
        Some((&placed.body, placed.component, &placed.path))
    }

    /// The axis of the straight edge or the round face `item`, in the coordinates measured in.
    pub(super) fn axis_of(&self, doc: &Document, item: &MeasuredItem) -> std::result::Result<(Vec3, Vec3), String> {
        let spot = find(doc, self, item).map_err(|(_, why)| why)?;
        let index = spot.index.ok_or("a body has no axis")?;
        let line = if item.kind == "edge" {
            solidcraft_doc::construct::line_of_edge(spot.body, index)
        } else {
            solidcraft_doc::construct::line_of_face(spot.body, index)
        };
        let (origin, along) = line.map_err(|e| e.to_string())?;
        let frame = if self.step { self.design.model_body_offset(spot.body).copied().unwrap_or(IDENTITY) } else { spot.placed.frame };
        Ok((solidcraft_doc::apply_point(&frame, origin), solidcraft_doc::apply_vector(&frame, along)))
    }

    /// The edge or face at the point `at` of the shown body `body` (`None`: of the nearest one).
    pub(super) fn item_at(&self, s: &Session, edge: bool, body: Option<&str>, at: Vec3, cmd: &str) -> Result<MeasuredItem> {
        let nearest = || {
            if !edge {
                return markups::face_at(&self.world, None, at).map(|(b, ..)| b.name.clone());
            }
            let near = self.world.bodies.iter().filter_map(|b| Some((b, edge_picked(b, None, Some(at))?.1.dist(at))));
            near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(b, _)| b.name.clone())
        };
        let kind = if edge { MeasurementItemKind::Edge } else { MeasurementItemKind::Face };
        let body = body.map(str::to_string).or_else(nearest);
        let body = body.ok_or_else(|| bad(cmd, format!("`about`: no {} at that point", if edge { "edge" } else { "face" })))?;
        let pick =
            MeasurementPick { kind, body: Some(body), component: None, occurrence: None, at: Some(crate::schema::types::Point3(at)), index: None };
        capture_one(s, self, &pick, cmd)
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
            && !self.timeline.transferred_from(doc, item.component, &item.body, item.maker)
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
    if item.deferred.is_some() && doc.links.get(&item.component).is_some_and(|link| link.feature == item.maker) {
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
pub(super) struct Stand {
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
    if item.kind == "component" {
        let called = |body: &str, state: State| row(body, if scene.step { &[] } else { &item.path }, state);
        return match component_now(doc, scene, item) {
            Ok(name) => Stand { row: called(&name, State::Ok), pick: Ok(json!({"type": "component"})) },
            Err((state, why)) => Stand { row: called(&item.placed, state), pick: Err(why) },
        };
    }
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

/// What the placed component `item` is called now, or why it is not there.
fn component_now(doc: &Document, scene: &Scene, item: &MeasuredItem) -> std::result::Result<String, (State, String)> {
    let Some(placement) = item.path.last() else { return Ok(doc.name.clone()) };
    let named = |id: &u64| doc.occurrences.iter().find(|o| o.id == *id);
    let what = format!("the component `{}`", item.placed);
    let occurrence = Anchor::Occurrence { path: item.path.clone(), name: item.placed.clone(), at: None };
    if let Found::Gone { why, .. } = markups::stand(doc, &scene.own, &occurrence, &MEASURED).0 {
        return Err((State::Lost, why));
    }
    let Some(placed) = named(placement).filter(|o| o.component == item.component) else {
        return Err((State::Lost, format!("{what} was replaced by another one")));
    };
    // (after a step it is measured in its own coordinates, wherever it is placed later)
    if !scene.step && scene.place(item.component, &item.path).is_err() {
        return Err((State::NotNow, format!("{what} is not placed now: the feature that places it, or the active configuration, leaves it out")));
    }
    Ok(placed.name.clone())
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
        let spot = match find(&s.doc, &scene, item) {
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
    s.doc.measurements.iter().flat_map(|m| m.all_items()).enumerate().map(stood).collect()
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
    let waited: Vec<ObjectId> = s.doc.measurements.iter().filter(|m| m.all_items().any(waits)).map(|m| m.id).collect();
    if waited.is_empty() {
        return;
    }
    let mut measurements = s.doc.measurements.clone();
    for item in measurements.iter_mut().flat_map(|m| m.all_items_mut()).filter(|item| waits(item)) {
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
    // Such a parameter was measured after the Import: now after the last step in its place.
    let Some(last) = s.doc.features.iter().rev().map(|f| f.id).find(|id| maps.features.values().any(|new| new == id)) else { return };
    let mut next = (*s.doc).clone();
    for m in next.measurements.iter_mut().filter(|m| m.param.is_some() && waited.contains(&m.id)) {
        m.after = Some(last);
    }
    if next.check_driven_timeline().is_ok() {
        *s.doc_mut() = next;
    }
}

/// Keep the placement outside the link here and the remaining path in the source design.
pub(super) fn defer_link(s: &mut Session, waiting: &Waiting, component: u64, import: u64) {
    if waiting.is_empty() {
        return;
    }
    let mut measurements = s.doc.measurements.clone();
    for (index, item) in measurements.iter_mut().flat_map(|m| m.all_items_mut()).enumerate() {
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
    for (item, was) in measurements.iter_mut().flat_map(|m| m.all_items_mut()).zip(stood) {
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
pub(super) fn follow_steps(s: &mut Session) {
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
    let items: Vec<Stand> = kept.items.iter().take(MAX_ITEMS).map(|i| stand(&s.doc, scene, i)).collect();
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
        g: None,
        g_mm2: None,
        parts: None,
        about: (kept.value == "inertia").then(|| measured_mass::about_row(&s.doc, scene, kept)),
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
                match (number.values.as_slice(), kept.parts()) {
                    ([value], _) => {
                        let into = match number.measure {
                            Measure::Angle => &mut row.deg,
                            Measure::Area | Measure::SurfaceArea => &mut row.mm2,
                            Measure::Volume => &mut row.mm3,
                            Measure::Mass => &mut row.g,
                            Measure::Inertia => &mut row.g_mm2,
                            _ => &mut row.mm,
                        };
                        *into = Some(*value);
                    }
                    (values, parts) => {
                        let part = |(value, (part, quantity)): (&f64, &solidcraft_doc::measurements::Part)| MeasurementPart {
                            part: (*part).to_string(),
                            value: *value,
                            unit: quantity.unit("mm"),
                        };
                        row.parts = Some(values.iter().zip(parts).map(part).collect());
                    }
                }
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
pub(super) fn plain(e: &EngineError) -> String {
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
/// What bodies weigh is no part of their geometry, so nothing that depends on it is remembered here.
fn measured_key(scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> Option<MeasuredKey> {
    let perforated = || scene.own.surface_sheets.iter().any(|sheet| !sheet.perforations.is_empty());
    if kept.value == "volume" && (!scene.step || perforated()) {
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
fn measure_changed(s: Option<&Session>, cache: &Mutex<MeasuredCache>, scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> Result<Number> {
    if let Some(measure) = measure_named(&kept.value).filter(|m| is_physical(*m, &kept.items)) {
        let (values, exact) = measured_mass::measure(scene, kept, measure, items).map_err(|why| bad("measurement.list", why))?;
        return Ok(Number { measure, values, exact, ends: None });
    }
    let key = measured_key(scene, kept, items);
    if let Some(key) = &key
        && let Ok(cache) = cache.lock()
        && let Some(number) = cache.0.get(key)
    {
        return Ok(number.clone());
    }
    let number = measure(s, scene, &kept.value, items.iter().filter_map(|i| i.pick.clone().ok()).collect())?;
    if let Some(key) = key.filter(|_| number.exact)
        && let Ok(mut cache) = cache.lock()
    {
        if cache.0.len() >= MAX_CACHED {
            cache.0.clear();
        }
        cache.0.insert(key, number.clone());
    }
    Ok(number)
}

#[cfg(test)]
thread_local! {
    /// How many numbers this thread measured: those the cache gave are not among them.
    pub(super) static TIMES_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A number measured, whether it was read off the exact shape, and for a distance its two ends.
#[derive(Clone)]
struct Number {
    measure: Measure,
    /// In the order of [`KeptMeasurement::parts`].
    values: Vec<f64>,
    exact: bool,
    ends: Option<([f64; 3], [f64; 3])>,
}

fn measure_named(value: &str) -> Option<Measure> {
    serde_json::from_value(Value::from(value)).ok()
}

/// Measure `value` of `picks` with `inspect.measure`.
fn measure(s: Option<&Session>, scene: &Scene, value: &str, picks: Vec<Value>) -> Result<Number> {
    let cmd = "measurement.list";
    let measure = measure_named(value).ok_or_else(|| bad(cmd, format!("this version can't measure `{value}`: update SolidCraft")))?;
    #[cfg(test)]
    TIMES_MEASURED.with(|c| c.set(c.get() + 1));
    let (out, on_mesh) = measure_items(s, &scene.world, &Value::Array(picks), measure == Measure::SecondMomentsOfArea)?;
    let found = figure(measure, &out, on_mesh).filter(|n| n.values.iter().all(|v| v.is_finite()));
    found.ok_or_else(|| {
        let of = match measure {
            Measure::Distance | Measure::MaxDistance => "two different items",
            Measure::CenterDistance => "two items, one of them round",
            Measure::Angle => "two flat faces or straight edges, or one arc",
            Measure::Diameter | Measure::Radius => "one round face, circle or arc",
            Measure::Length => "one edge",
            Measure::Area => "one face",
            Measure::Volume => "closed bodies or one component",
            Measure::SecondMomentsOfArea => "one flat face, and with a straight edge along it the X axis",
            Measure::Mass
            | Measure::SurfaceArea
            | Measure::CenterOfMass
            | Measure::CenterOfVolume
            | Measure::Inertia
            | Measure::PrincipalMoments
            | Measure::RadiiOfGyration => OF_BODIES,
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
        Measure::SecondMomentsOfArea => {
            let m = out.area_moments.as_ref()?;
            return Some(Number { measure, values: vec![m.ixx_mm4, m.iyy_mm4, m.ixy_mm4], exact: true, ends: None });
        }
        _ => return None,
    };
    let ends = ends.filter(|(a, b)| a.iter().chain(b).all(|c| c.is_finite()));
    Some(Number { measure, values: vec![value?], exact: !drawn, ends })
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
        .take(MAX_ITEMS)
        .map(|item| {
            let stand = stand(doc, scene, item);
            components.extend(scene.stands_on(&stand).filter(|_| stand.pick.is_ok()).map(|(_, component, _)| component));
            stand
        })
        .collect();
    if let Some((_, why)) = missing(&items) {
        return Err(why);
    }
    if components.windows(2).any(|w| w.first() != w.last()) {
        return Err("its bodies are in different components there, and components are placed after every step".into());
    }
    let number = measure_changed(None, cache, scene, kept, &items).map_err(|e| plain(&e))?;
    if !number.exact {
        return Err(NOT_EXACT.into());
    }
    Ok(if number.measure == Measure::Angle { number.values.iter().map(|v| v.to_radians()).collect() } else { number.values })
}

const NOT_EXACT: &str = "it can only be read off the display mesh, which is about right but not exact";

/// Why `kept` can never be a parameter, whatever the model (`None`: it can).
fn no_parameter(kept: &KeptMeasurement) -> Option<&'static str> {
    if kept.parts().is_empty() || kept.items.len() > MAX_ITEMS {
        return Some("this version can't measure it: update SolidCraft");
    }
    let between = kept.items.windows(2).any(|w| w.first().map(|i| &i.path) != w.last().map(|i| &i.path));
    if !between {
        return None;
    }
    Some(if measure_named(&kept.value).is_some_and(|m| is_physical(m, &kept.items)) {
        "its bodies are in several placed components, and components are placed after every step of the timeline"
    } else {
        "it is between two placed components, and components are placed after every step of the timeline"
    })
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
        let bodies = kept.items.iter().map(|i| stand(&s.doc, &scene, i).row.body).collect();
        let bodies = if measured_mass::root(kept).is_some() { Vec::new() } else { bodies };
        gauge_one(&s.doc, &s.measured_cache, &scene, kept).ok().map(|v| (v, bodies))
    };
    let last = steps.len();
    let scene = Scene::after(&s.doc, &steps).ok_or("the design has no body yet")?;
    let end = gauge_one(&s.doc, &s.measured_cache, &scene, kept)?;
    drop(scene);
    let geometry = |n: usize, bodies: &[String]| -> Option<Vec<(u64, u64)>> {
        let state = &steps.get(n.checked_sub(1)?)?.1;
        // A component is left alone by a step after which it has the same bodies.
        let inside = measured_mass::root(kept).map(|root| measured_mass::bodies_in(&s.doc, state, root));
        inside.as_deref().unwrap_or(bodies).iter().map(|b| state.body(b).and_then(|b| Some((b.feature, b.geometry_key()?)))).collect()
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
        match at(n).filter(|(v, _)| same_numbers(v, &end)) {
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

/// Whether the numbers of one measurement are the same but for rounding: each to the largest of them,
/// since a centre at 0 is at 1e-15 after the next step.
fn same_numbers(a: &[f64], b: &[f64]) -> bool {
    let size = b.iter().fold(1.0_f64, |size, v| size.max(v.abs()));
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1e-9 * size)
}

/// The models after the steps the measurements of one call are measured after, by feature id.
#[derive(Default)]
struct Steps(HashMap<u64, std::result::Result<Scene, String>>);

impl Steps {
    /// What `kept` is as a parameter.
    fn measure(&mut self, s: &Session, kept: &KeptMeasurement) -> Gauged {
        let problem = s.doc.measured_places(kept).into_iter().find_map(|d| d.problem);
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

    /// What `kept` would be as a parameter measured after the last step there is.
    fn last(&mut self, s: &Session, kept: &KeptMeasurement) -> Gauged {
        let results = s.model.results.iter().take(s.doc.marker.unwrap_or(usize::MAX)).filter(|r| !r.skipped);
        let steps: Vec<(u64, Arc<ModelState>)> = results.map(|r| (r.id, r.state.clone())).collect();
        let (last, _) = steps.last().ok_or("the design has no step yet")?;
        let scene = self.0.entry(*last).or_insert_with(|| Scene::after(&s.doc, &steps).ok_or_else(|| "there is no body there".into()));
        gauge_one(&s.doc, &s.measured_cache, scene.as_ref().map_err(|e| e.clone())?, kept)
    }
}

/// What the row of `kept` says of its parameter: its name and what it is there, or why it is none.
fn parameter(s: &Session, steps: &mut Steps, kept: &KeptMeasurement, exact: Option<bool>) -> MeasurementParameter {
    let mut out = MeasurementParameter { name: kept.param.clone(), after: None, feature: None, value: None, values: None, why: None };
    if kept.param.is_none() {
        let why = no_parameter(kept).or((exact == Some(false)).then_some(NOT_EXACT)).map(str::to_owned).or_else(|| steps.last(s, kept).err());
        out.why = Some(why.unwrap_or_else(|| "rename it or pick what it measures again to use it in expressions".into()));
        return out;
    }
    out.feature = kept.after;
    out.after = kept.after.and_then(|id| s.doc.feature(id)).map(|f| f.name.clone());
    match steps.measure(s, kept) {
        Ok(v) => match v.as_slice() {
            [v] => out.value = Some(if kept.value == "angle" { v.to_degrees() } else { *v }),
            all => {
                let named = |(name, v): (String, &f64)| MeasurementParameterValue { name, value: *v };
                out.values = Some(kept.param_names().into_iter().zip(all).map(named).collect());
            }
        },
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
        if let Some(v) = steps.measure(s, kept).ok().and_then(|v| v.get(d.part).copied()) {
            live.insert(d.name, d.quantity.value(v));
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

/// What the measures of `component.properties` are measured of.
const OF_BODIES: &str = "one or more bodies, or one component";

/// What `picks` name in the design, as it is kept.
fn capture(s: &Session, scene: &Scene, measure: Measure, picks: &[MeasurementPick], cmd: &str) -> Result<Vec<MeasuredItem>> {
    let whole = |p: &MeasurementPick| p.kind == MeasurementItemKind::Component;
    let bodies = picks.iter().all(|p| p.kind == MeasurementItemKind::Body) || (picks.len() == 1 && picks.iter().all(whole));
    // (a volume is one of `inspect.measure` too, which has its own words for what it can't take)
    let of_bodies = is_physical(measure, &[]) || (measure == Measure::Volume && bodies);
    if picks.is_empty() || (of_bodies && picks.len() > MAX_ITEMS) || (!of_bodies && picks.len() > 2) {
        return Err(bad(cmd, if of_bodies { "`items` must hold 1 to 1000 bodies" } else { "`items` must hold one or two things to measure" }));
    }
    if of_bodies != bodies && (of_bodies || picks.iter().any(whole)) {
        return Err(bad(cmd, if of_bodies { format!("this is measured of {OF_BODIES}") } else { "a whole component has no such value".into() }));
    }
    let items = picks.iter().map(|p| capture_one(s, scene, p, cmd)).collect::<Result<Vec<_>>>()?;
    let twice = |(i, item): (usize, &MeasuredItem)| items.iter().take(i).any(|other| other == item);
    if of_bodies && items.iter().enumerate().any(twice) {
        return Err(bad(cmd, "a body is given twice"));
    }
    Ok(items)
}

/// The placed component `pick` names, as it is kept.
fn capture_component(s: &Session, scene: &Scene, pick: &MeasurementPick, cmd: &str) -> Result<MeasuredItem> {
    let design = scene.design();
    let asked = match &pick.component {
        Some(key) => {
            let found = design.resolve_component(&key.0).map_err(|e| bad(cmd, e.to_string()))?;
            Some(found.ok_or_else(|| bad(cmd, format!("no component `{}`", key.0)))?)
        }
        None => None,
    };
    let path = pick.occurrence.clone().unwrap_or_else(|| asked.map(|c| design.first_path(c)).unwrap_or_default());
    let component = match path.last() {
        None => 0,
        Some(id) => design.occurrences.iter().find(|o| o.id == *id).map(|o| o.component).ok_or_else(|| bad(cmd, format!("no placement {id}")))?,
    };
    if asked.is_some_and(|c| c != component) {
        return Err(bad(cmd, "the component is not placed there"));
    }
    scene.place(component, &path).map_err(|why| bad(cmd, why))?;
    let placed = placed_name(s, &path);
    Ok(MeasuredItem { kind: "component".into(), config: s.doc.configs.active.clone(), component, path, placed, ..MeasuredItem::default() })
}

fn capture_one(s: &Session, scene: &Scene, pick: &MeasurementPick, cmd: &str) -> Result<MeasuredItem> {
    if pick.kind == MeasurementItemKind::Component {
        return capture_component(s, scene, pick, cmd);
    }
    let picked = pick.body.as_deref().ok_or_else(|| bad(cmd, "say which `body`"))?;
    let no_body = || bad(cmd, format!("no body `{picked}`"));
    let shown = scene.world.body(picked).ok_or_else(no_body)?;
    let placed = scene.placed.iter().find(|p| p.world == picked).ok_or_else(no_body)?;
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
        MeasurementItemKind::Body | MeasurementItemKind::Component => {
            item.kind = "body".into();
            return Ok(item);
        }
        _ if shown.body.is_mesh() => {
            return Err(bad(cmd, format!("`{}` is a mesh body, whose faces and edges have no lasting names: measure the whole body", picked)));
        }
        MeasurementItemKind::Face => ("face", solidcraft_doc::naming::face_names(own).to_vec(), face_picked(scene, shown, pick.index, at)),
        MeasurementItemKind::Edge => ("edge", markups::edge_face_names(own), edge_picked(shown, pick.index, at)),
    };
    if at.is_none() && pick.index.is_none() {
        return Err(bad(cmd, format!("say which {what} of `{}`: `at`, a point on it, or its `index`", picked)));
    }
    let (index, on) = on.ok_or_else(|| {
        let by = if at.is_some() { " at that point" } else { " with that index" };
        bad(cmd, format!("no {what} of `{}`{by}", picked))
    })?;
    let name = names.get(index).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, format!("this {what} of `{}` has no lasting name", picked)))?;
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
    item.at = Some(markups::point(at.ok_or_else(|| bad(cmd, format!("the point on `{}` can't be kept", picked)))?));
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
        Measure::Mass => "Mass",
        Measure::SurfaceArea => "Surface area",
        Measure::CenterOfMass => "Centre of mass",
        Measure::CenterOfVolume => "Centre of volume",
        Measure::Inertia => "Inertia",
        Measure::PrincipalMoments => "Principal moments",
        Measure::RadiiOfGyration => "Radii of gyration",
        Measure::SecondMomentsOfArea => "Second moments of area",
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
    let items = capture(s, &scene, given.value, &given.items, CMD)?;
    let about = about(s, &scene, given.value, &items, given.about.as_ref(), CMD)?;
    let value = serde_json::to_value(given.value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let mut kept = KeptMeasurement {
        id: ObjectId::numbered(0),
        name,
        value,
        items,
        about,
        param: None,
        after: None,
        show_callout: given.show_callout,
        callout_position: None,
    };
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
    if given.show_callout {
        s.visibility.hidden_folders.retain(|key| key != MEASUREMENTS_FOLDER);
    }
    reply(row, CMD)
}

/// `given` as a measurement of `measure` of `items` keeps it.
fn about(
    s: &Session,
    scene: &Scene,
    measure: Measure,
    items: &[MeasuredItem],
    given: Option<&crate::schema::component::About>,
    cmd: &str,
) -> Result<Option<MeasuredAbout>> {
    let Some(given) = given.filter(|given| !given.0.is_null()) else { return Ok(None) };
    let Some(first) = items.first().filter(|_| measure == Measure::Inertia) else {
        return Err(bad(cmd, "only `inertia` is measured about something"));
    };
    measured_mass::capture_about(s, scene, first, &given.0, cmd)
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
    if given.name.is_none() && given.items.is_none() && given.about.is_none() {
        return Err(bad(CMD, "give its new `name`, or the `items` to measure from now on"));
    }
    let mut kept = s.doc.measurements.get(i).cloned().ok_or_else(|| bad(CMD, "no such measurement"))?;
    if let Some(name) = &given.name {
        kept.name = checked_name(name, CMD)?;
    }
    let scene = Scene::new(s)?;
    let again = given.items.is_some() || given.about.is_some();
    let mut row = if again {
        let measure = measure_named(&kept.value);
        let measure = measure.ok_or_else(|| bad(CMD, format!("this version can't measure `{}`: update SolidCraft", kept.value)))?;
        let numbers = kept.param_names();
        if let Some(items) = &given.items {
            kept.items = capture(s, &scene, measure, items, CMD)?;
        }
        kept.about = about(s, &scene, measure, &kept.items, given.about.as_ref(), CMD)?;
        // About an axis an inertia is one number, about a point six.
        for gone in numbers.iter().filter(|n| !kept.param_names().contains(n)) {
            refuse_used(s, gone, "be measured about this instead", CMD)?;
        }
        measured(s, &scene, &kept, CMD)?
    } else {
        // A lost one can be renamed.
        row(s, &scene, &kept)?
    };
    drop(scene);
    let old = kept.param.clone();
    // Measured where it was before, if what was picked now is there: what uses it stays after it.
    let stays = old.is_some() && (!again || Steps::default().measure(s, &kept).is_ok());
    if !stays {
        match step_of(s, &kept) {
            Ok(after) => kept.after = Some(after),
            Err(why) => {
                for old in kept.param_names() {
                    refuse_used(s, &old, &format!("measure this instead: {why}"), CMD)?;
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
    if again {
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
    for name in s.doc.measurements.get(i).map(KeptMeasurement::param_names).unwrap_or_default() {
        refuse_used(s, &name, "be deleted", CMD)?;
    }
    let gone = s.doc_mut().measurements.remove(i);
    reply(MeasurementDeleted { deleted: gone.id }, CMD)
}
