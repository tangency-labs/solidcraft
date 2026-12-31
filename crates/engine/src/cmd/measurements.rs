//! Kept measurements (`measurement.*`, #39287): a distance, a diameter and so on that the design
//! remembers and measures again. The design keeps what is measured, never the number.
//!
//! A kept measurement finds its faces, edges and bodies as a review markup does, through the same
//! code ([`solidcraft_doc::measured_at`]): by the lasting name, then the point picked, with exact
//! geometry. It looks in the bodies as their own components have them, so a moved component keeps
//! its measurements, and then takes the placement it was picked in, so two placements of one
//! component stay two things. The numbers are `inspect.measure`'s. Adding or editing a measurement
//! reads its row. Other design edits leave the work to `measurement.list`, which measures again only
//! what changed or moved ([`solidcraft_doc::measured_at::MeasuredCache`]).
//!
//! A kept measurement is a read-only parameter too (#14145). As one it is measured by the same
//! code in the model just after one step of the timeline, by the evaluation itself, and only when an
//! expression uses it. That step is the earliest from which the number stays as it is ([`step_of`]), so
//! everything after it can use the number.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::construct::ConstructGeom;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::measure_sel::MeasureError;
use solidcraft_doc::measured_at::{NOT_EXACT, Scene, Stand, Standing, find, gauge_one, measure_changed, missing, no_parameter, stand};
use solidcraft_doc::measured_body::Timeline;
use solidcraft_doc::measured_mass::{self, is_physical};
use solidcraft_doc::measurements::{Gauged, KeptMeasurement, MAX_ITEMS, MAX_MEASUREMENT_NAME_CHARS, MAX_MEASUREMENTS, MeasuredAbout, MeasuredItem};
use solidcraft_doc::{Mat, ModelBody, ModelState, marked, mat_inverse, mat_mul};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::measured_mass::{about_row, capture_about};
use crate::params::bad;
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

/// The Browser's Measurements folder (`Visibility::hidden_folders`): hidden, it keeps every callout
/// out of the view and changes none of them.
pub const MEASUREMENTS_FOLDER: &str = "c0/measurements";

/// The model as the design shows it now.
fn scene_of(s: &Session) -> Result<Scene> {
    let design = match s.shown_document() {
        std::borrow::Cow::Borrowed(_) => s.doc.clone(),
        std::borrow::Cow::Owned(shown) => Arc::new(shown),
    };
    Ok(Scene::shown(design, s.model.state(), s.world_state()?, Timeline::of(&s.doc, &s.model)))
}

/// What `measurement.list` says of `item`, which stands at `stand`.
fn item_row(item: &MeasuredItem, stand: Stand) -> MeasurementItem {
    MeasurementItem {
        kind: item.kind.clone(),
        body: stand.body,
        index: stand.index,
        at: stand.at,
        name: Some(item.name.clone()).filter(|n| !n.is_empty()),
        occurrence: Some(stand.path).filter(|p| !p.is_empty()),
        state: stand.found.map_or_else(|(at, _)| state(at), |()| State::Ok),
    }
}

fn state(standing: Standing) -> State {
    match standing {
        Standing::Ok => State::Ok,
        Standing::NotNow => State::NotNow,
        Standing::Lost => State::Lost,
        Standing::Unchecked => State::Unchecked,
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
    /// Where the component the item is kept in was placed.
    place: Option<Mat>,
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
            let into_link = || {
                let design = s.placed_document();
                let (_, link) = design.stored_path_placement(item.path.get(..=at)?)?;
                let (_, place) = design.stored_path_placement(&item.path)?;
                Some(mat_mul(&mat_inverse(&link)?, &place))
            };
            let into_link = into_link();
            // One that waits for a link inside goes along as what that link will bring back.
            let mut item = item.clone();
            let body = item.deferred.as_ref().map(|source| source.body.clone());
            if body.is_none_or(|body| resume_linked(&s.doc, &mut item, &body)) {
                waiting.insert(index, Waits { split: at + 1, item, into_link });
            }
        }
    });
    (stood, waiting)
}

fn standing_with(s: &Session, mut unavailable: impl FnMut(usize, &MeasuredItem)) -> Vec<Option<Stood>> {
    if s.doc.measurements.is_empty() {
        return Vec::new();
    }
    let Ok(scene) = scene_of(s) else { return Vec::new() };
    let stood = |(index, item): (usize, &MeasuredItem)| {
        let spot = match find(&s.doc, &scene, item) {
            Ok(spot) => spot,
            Err((Standing::NotNow, _)) => {
                unavailable(index, item);
                return None;
            }
            Err(_) => return None,
        };
        let names = match item.kind.as_str() {
            "face" => solidcraft_doc::naming::face_names(spot.body).to_vec(),
            "edge" => marked::edge_face_names(spot.body),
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
            place: scene.place(item.component, &item.path).ok(),
        })
    };
    s.doc.measurements.iter().flat_map(|m| m.all_items()).enumerate().map(stood).collect()
}

/// The picks a link is to bring back, by their place among all.
pub(super) type Waiting = BTreeMap<usize, Waits>;

/// A pick a link is to bring back.
pub(super) struct Waits {
    /// Where to split its path.
    split: usize,
    item: MeasuredItem,
    /// The coordinates of the component it is kept in to those of the one that becomes the link.
    into_link: Option<Mat>,
}

/// The component `item` is kept in and where that is placed, in `design`.
fn kept_in(design: &solidcraft_doc::Document, item: &MeasuredItem) -> Option<(u64, Mat)> {
    design.stored_path_placement(&item.path).map(|(_, place)| (item.component, place))
}

/// A command put what `kept` measures first into another component: the point or axis its inertia is
/// about, which is kept in that one's coordinates, stays where it is. `was`: the component before,
/// and where that was placed.
pub(super) fn keep_about(design: &solidcraft_doc::Document, kept: &mut KeptMeasurement, was: Option<(u64, Mat)>) {
    let Some((component, was)) = was.filter(|_| kept.about.is_some()) else { return };
    let now = kept.items.first().filter(|first| first.component != component).and_then(|first| kept_in(design, first));
    if let Some(back) = now.and_then(|(_, now)| mat_inverse(&now)) {
        kept.carry_about(&mat_mul(&back, &was));
    }
}

/// Let `change` change the items of `kept`, whose fixed point or axis stays where it is
/// ([`keep_about`]). Whether it changed one.
pub(super) fn change_items(design: &solidcraft_doc::Document, kept: &mut KeptMeasurement, mut change: impl FnMut(&mut MeasuredItem) -> bool) -> bool {
    let was = kept.items.first().and_then(|first| kept_in(design, first));
    let changed = kept.all_items_mut().fold(false, |changed, item| change(item) | changed);
    keep_about(design, kept, was);
    changed
}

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
    let brought_back = |item: &MeasuredItem| {
        let mut found = item.clone();
        let source = found.deferred.take()?;
        let &maker = maps.features.get(&source.maker)?;
        let inside = source.path.iter().map(|o| copied.occurrences.get(o).copied()).collect::<Option<Vec<_>>>()?;
        let faces = found.name.split('|').filter(|name| !name.is_empty());
        let faces = faces.map(|name| super::component_clone_assembly::face_name(name, &maps.features, &maps.bodies));
        let mut faces = faces.collect::<Option<Vec<_>>>()?;
        faces.sort_unstable();
        if !stand_inside(&s.doc, &mut found, inside) {
            return None;
        }
        found.name = faces.join("|");
        found.body = maps.bodies.get(&source.body).cloned().unwrap_or(source.body);
        found.maker = maker;
        Some(found)
    };
    let design = s.placed_document();
    for kept in measurements.iter_mut().filter(|m| waited.contains(&m.id)) {
        change_items(&design, kept, |item| {
            let found = Some(&*item).filter(|item| waits(item)).and_then(brought_back);
            found.map(|found| *item = found).is_some()
        });
    }
    drop(design);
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
    let mut index = 0;
    for kept in &mut measurements {
        // (a fixed point goes with the first of them)
        if let Some(delta) = waiting.get(&index).filter(|_| !kept.items.is_empty()).and_then(|first| first.into_link) {
            kept.carry_about(&delta);
        }
        for item in kept.all_items_mut() {
            let waits = waiting.get(&index);
            index += 1;
            let Some(waits) = waits else { continue };
            *item = waits.item.clone();
            item.deferred = Some(solidcraft_doc::measurements::MeasuredSource {
                maker: item.maker,
                body: item.body.clone(),
                path: item.path.split_off(waits.split.min(item.path.len())),
            });
            item.placed = placed_name(s, &item.path);
            item.component = component;
            item.maker = import;
        }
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
    let design = s.placed_document();
    let mut stood = stood.iter();
    for kept in &mut measurements {
        let component = kept.items.first().map(|first| first.component);
        let mut place = None;
        for (n, item) in kept.all_items_mut().enumerate() {
            let Some(was) = stood.next().and_then(Option::as_ref) else { continue };
            if n == 0 {
                place = was.place;
            }
            let path = item.path.clone();
            change(item, was);
            if item.path != path {
                item.placed = placed_name(s, &item.path);
            }
        }
        keep_about(&design, kept, component.zip(place));
    }
    drop(design);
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
        about: (kept.value == "inertia").then(|| about_row(&s.doc, scene, kept)),
        exact: None,
        from: None,
        to: None,
        why: None,
        parameter: None,
        items: Vec::new(),
    };
    if let Some((at, why)) = missing(&items) {
        (row.state, row.why) = (state(at), Some(why));
    } else {
        match measure_changed(&s.measured_cache, scene, kept, &items) {
            Ok(number) => {
                match (number.values.as_slice(), kept.parts()) {
                    ([value], _) => {
                        let into = match kept.value.as_str() {
                            "angle" => &mut row.deg,
                            "area" | "surface_area" => &mut row.mm2,
                            "volume" => &mut row.mm3,
                            "mass" => &mut row.g,
                            "inertia" => &mut row.g_mm2,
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
            Err(MeasureError::Cancelled) => return Err(EngineError::Cancelled("measure".into())),
            Err(MeasureError::Failed(why)) => (row.state, row.why) = (State::Unchecked, Some(why)),
        }
    }
    row.items = kept.items.iter().zip(items).map(|(item, stand)| item_row(item, stand)).collect();
    Ok(row)
}

/// The word the design keeps for `measure`.
fn value_of(measure: Measure) -> String {
    serde_json::to_value(measure).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn measure_named(value: &str) -> Option<Measure> {
    serde_json::from_value(Value::from(value)).ok()
}

/// A component `from` of the design was replaced with `to`, the same one, in each of its
/// placements: what measures it as a whole measures the one that is there now.
pub(super) fn replace_component(doc: &mut solidcraft_doc::Document, from: u64, to: u64) {
    let (occurrences, measurements) = (&doc.occurrences, &mut doc.measurements);
    for item in measurements.iter_mut().flat_map(|m| m.items.iter_mut()).filter(|i| i.kind == "component" && i.component == from) {
        let Some(placed) = item.path.last().and_then(|id| occurrences.iter().find(|o| o.id == *id && o.component == to)) else { continue };
        (item.component, item.placed) = (to, placed.name.clone());
    }
}

/// The step `kept` is measured after as a parameter: the earliest one from which it is there and
/// gives the number it gives at the end. Or why it can't be a parameter.
fn step_of(s: &Session, kept: &KeptMeasurement) -> std::result::Result<u64, String> {
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let results = s.model.results.iter().take(marker).filter(|r| !r.skipped);
    let steps: Vec<(u64, Arc<ModelState>)> = results.map(|r| (r.id, r.state.clone())).collect();
    let at = |n: usize| {
        let scene = Scene::after(&s.doc, steps.get(..n)?)?;
        let bodies = kept.all_items().map(|i| stand(&s.doc, &scene, i).body).collect();
        let bodies = if measured_mass::root(kept).is_some() { Vec::new() } else { bodies };
        gauge_one(&s.doc, &s.measured_cache, &scene, kept).ok().map(|v| (v, bodies))
    };
    let last = steps.len();
    let scene = Scene::after(&s.doc, &steps).ok_or("the design has no body yet")?;
    let end = gauge_one(&s.doc, &s.measured_cache, &scene, kept)?;
    drop(scene);
    // Its bodies, and the construction point or axis it is about.
    let geometry = |n: usize, bodies: &[String]| -> Option<(Vec<(u64, u64)>, Option<ConstructGeom>)> {
        let state = &steps.get(n.checked_sub(1)?)?.1;
        let about = kept.about.as_ref().and_then(|about| about.feature);
        let about = about.and_then(|feature| state.construct.iter().find(|c| c.feature == feature)).map(|c| c.geom.clone());
        // A component is left alone by a step after which it has the same bodies.
        let inside = measured_mass::root(kept).map(|root| measured_mass::bodies_in(&s.doc, state, root));
        let of = |b: &String| state.body(b).and_then(|b| Some((b.feature, b.geometry_key()?)));
        Some((inside.as_deref().unwrap_or(bodies).iter().map(of).collect::<Option<_>>()?, about))
    };
    let (mut found, mut bodies) = (last, at(last).map(|(_, b)| b).unwrap_or_default());
    let mut n = last;
    loop {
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

/// The kept measurements that nothing uses yet, by their parameters' names: a list of the
/// parameters shows what they are too, or why they have no number.
pub(super) fn unused_values(s: &Session) -> HashMap<String, std::result::Result<solidcraft_doc::expr::Value, String>> {
    let mut steps = Steps::default();
    let mut found = HashMap::new();
    for d in s.doc.measured_params().into_iter().filter(|d| d.value.is_none() && d.problem.is_none()) {
        let Some(kept) = s.doc.measured_param(&d.name) else { continue };
        let value = steps.measure(s, kept).map(|all| all.get(d.part).map(|v| d.quantity.value(*v)));
        let name = d.name.clone();
        found.insert(
            name,
            match value {
                Ok(Some(v)) => Ok(v),
                Ok(None) => Err(d.no_number()),
                Err(why) => Err(solidcraft_doc::DrivenParam { problem: Some(why), ..d }.no_number()),
            },
        );
    }
    found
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
    let value = &value_of(measure);
    let bodies = picks.iter().all(|p| p.kind == MeasurementItemKind::Body) || (picks.len() == 1 && picks.iter().all(whole));
    // (a volume is one of `inspect.measure` too, which has its own words for what it can't take)
    let of_bodies = is_physical(value, &[]) || (measure == Measure::Volume && bodies);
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
        MeasurementItemKind::Edge => ("edge", marked::edge_face_names(own), edge_picked(shown, pick.index, at)),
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
        let several = marked::faces_named(own, name).len() > 1;
        several.then(|| shown.body.point_inside_face(index).ok()).flatten().filter(|p| p.is_finite())
    } else {
        let several = names.iter().filter(|n| marked::same_edge_faces(n, name)).count() > 1;
        several.then(|| solidcraft_kernel::edge_middle(&shown.body, index).ok().flatten()).flatten()
    };
    let on = inside.unwrap_or(on);
    let back = solidcraft_kernel::affine::inverse(&placed.frame).map_err(|e| bad(cmd, e.to_string()))?;
    item.kind = what.into();
    item.name = name.clone();
    let at = scene.timeline.made_at(&own.name, own.feature, solidcraft_doc::apply_point(&back, on));
    item.at = Some(marked::point(at.ok_or_else(|| bad(cmd, format!("the point on `{}` can't be kept", picked)))?));
    Ok(item)
}

/// The edge or face at the point `at` of the shown body `body` (`None`: of the nearest one).
pub(super) fn item_at(s: &Session, scene: &Scene, edge: bool, body: Option<&str>, at: Vec3, cmd: &str) -> Result<MeasuredItem> {
    let nearest = || {
        if !edge {
            return marked::face_at(&scene.world, None, at).map(|(b, ..)| b.name.clone());
        }
        let near = scene.world.bodies.iter().filter_map(|b| Some((b, edge_picked(b, None, Some(at))?.1.dist(at))));
        near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(b, _)| b.name.clone())
    };
    let kind = if edge { MeasurementItemKind::Edge } else { MeasurementItemKind::Face };
    let body = body.map(str::to_string).or_else(nearest);
    let body = body.ok_or_else(|| bad(cmd, format!("`about`: no {} at that point", if edge { "edge" } else { "face" })))?;
    let pick = MeasurementPick { kind, body: Some(body), component: None, occurrence: None, at: Some(crate::schema::types::Point3(at)), index: None };
    capture_one(s, scene, &pick, cmd)
}

/// The face picked on `shown` and the point of it picked, by its exact surface.
fn face_picked(scene: &Scene, shown: &ModelBody, index: Option<usize>, at: Option<Vec3>) -> Option<(usize, Vec3)> {
    match (index, at) {
        (Some(i), _) if i >= shown.body.face_count() => None,
        (Some(i), Some(at)) => Some((i, shown.body.point_lies_on_face(i, at, marked::reach(shown)).ok()??)),
        (Some(i), None) => Some((i, marked::point_on(shown, i)?)),
        (None, at) => marked::face_at(&scene.world, Some(shown), at?).map(|(_, i, on)| (i, on)),
    }
}

/// The edge picked on `shown` and the point of it picked, by its exact curve.
fn edge_picked(shown: &ModelBody, index: Option<usize>, at: Option<Vec3>) -> Option<(usize, Vec3)> {
    let body = &shown.body;
    let edges = body.topology().edge_count();
    let nearest = |i: usize, p: Vec3| solidcraft_kernel::edge_closest_point(body, i, p).ok().flatten();
    let near = |i: usize, p: Vec3| nearest(i, p).filter(|q| q.dist(p) <= marked::reach(shown)).map(|q| (i, q));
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
                shown.body.point_lies_on_face(index, point, marked::reach(shown)).ok().flatten()
            } else {
                edge_picked(shown, Some(index), Some(point)).map(|(_, on)| on)
            }
        });
        if let Some(on) = on {
            item["at"] = json!(marked::point(on));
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
    let scene = scene_of(s)?;
    let items = capture(s, &scene, given.value, &given.items, CMD)?;
    let about = about(s, &scene, given.value, &items, given.about.as_ref(), CMD)?;
    let mut kept = KeptMeasurement {
        id: ObjectId::numbered(0),
        name,
        value: value_of(given.value),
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
    capture_about(s, scene, first, &given.0, cmd)
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    const CMD: &str = "measurement.list";
    if s.doc.measurements.is_empty() {
        return reply(MeasurementList { measurements: Vec::new() }, CMD);
    }
    let scene = scene_of(s)?;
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
    let scene = scene_of(s)?;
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
