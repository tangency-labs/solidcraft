//! Kept measurements (`measurement.*`, #39287): a distance, a diameter and so on that the design
//! remembers and measures again. The design keeps what is measured, never the number.
//!
//! A kept measurement finds its faces, edges and bodies as a review markup does, through the same
//! code ([`solidcraft_doc::measured_at`]): by the lasting name, then the point picked, with exact
//! geometry. It looks in the bodies as their own components have them, so a moved component keeps
//! its measurements, and then takes the placement it was picked in, so two placements of one
//! component stay two things. The numbers are `inspect.measure`'s. Nothing is measured until
//! `measurement.list` asks, so the measurements cost an edit nothing, and it measures again only
//! what changed or moved ([`solidcraft_doc::measured_at::MeasuredCache`]).
//!
//! A kept measurement is a read-only parameter too (#14145). As one it is measured by the same
//! code in the model just after one step of the timeline, by the evaluation itself, and only when an
//! expression uses it. That step is the earliest from which the number stays as it is ([`step_of`]), so
//! everything after it can use the number.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::measure_sel::MeasureError;
use solidcraft_doc::measured_at::{NOT_EXACT, Scene, Stand, Standing, find, gauge_one, measure_changed, no_parameter, stand, stands};
use solidcraft_doc::measured_body::Timeline;
use solidcraft_doc::measurements::{CUT_AREA, Gauged, KeptMeasurement, MAX_MEASUREMENT_NAME_CHARS, MAX_MEASUREMENTS, MeasuredCut, MeasuredItem};
use solidcraft_doc::saved_sections::{SectionGeometry, support_frame};
use solidcraft_doc::{IDENTITY, Mat, ModelBody, ModelState, marked, mat_inverse, mat_mul};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::measurements::{
    MeasurementAddParams, MeasurementCutPlane, MeasurementDeleteParams, MeasurementDeleted, MeasurementEditParams, MeasurementItem,
    MeasurementItemKind, MeasurementList, MeasurementListParams, MeasurementParameter, MeasurementPick, MeasurementRow, MeasurementState as State,
    MeasurementValue as Measure,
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
        .params("name?; value: distance|center_distance|max_distance|angle (of two items) or diameter|radius|length|area|volume|angle (of one) or cut_area (of a body, with cut); items: one or two of {type: face|edge|body, body, at?: [x,y,z] on the face or edge, index?}; cut?: {plane, offset? or at?} as in inspect.section.measure (a construction plane is followed, and an expression is kept), or {section: the id of a plane on show, point?: [x,y,z] on the cut} → the measurement, as measurement.list gives it"),
    CommandSpec::new("measurement.list", "List Kept Measurements", crate::checked!("measurement.list", list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<MeasurementList>)
        .noundo()
        .read_only()
        .params("→ measurements: [{id, name, value, state: ok|not_now|lost|unchecked, mm? or deg? or mm2? or mm3?, exact?, from?, to?, why?, items: [{type, body, index?, at?, name?, occurrence?, state}], cut?: {follows?, offset, origin?, normal?}}], measured in the design as it is shown now"),
    CommandSpec::new("measurement.edit", "Edit Kept Measurement", crate::checked!("measurement.edit", edit))
        .icon("edit")
        .contract(&EDIT)
        .output(output_schema_for::<MeasurementRow>)
        .params("measurement: id; name?: the new name; items?, cut?: what to measure from now on, as in measurement.add → the measurement, as measurement.list gives it"),
    CommandSpec::new("measurement.delete", "Delete Kept Measurement", crate::checked!("measurement.delete", delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<MeasurementDeleted>)
        .doc_only()
        .params("measurement: id → deleted: id"),
];

/// The model as the design shows it now.
fn scene_of(s: &Session) -> Result<Scene> {
    Ok(Scene::shown(&s.shown_document(), s.model.state(), s.world_state()?, Timeline::of(&s.doc, &s.model)))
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
    /// Where the component the item is kept in was placed, or what the plane of a cut follows.
    place: Option<Mat>,
    /// The body as the design showed it there, and its own coordinates to the world's.
    pub(super) shown: ModelBody,
    pub(super) frame: Mat,
}

/// Where each item of the kept measurements stands, in their order, after those of a cut the body of
/// the face or edge its plane follows (`None`: it does not now).
pub(super) fn standing(s: &Session) -> Vec<Option<Stood>> {
    if s.doc.measurements.is_empty() {
        return Vec::new();
    }
    let Ok(scene) = scene_of(s) else { return Vec::new() };
    let stood = |item: MeasuredItem| {
        let spot = find(&s.doc, &scene, &item).ok()?;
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
            place: scene.placement_of(item.component, &item.path).copied(),
            shown: scene.world.body(&spot.placed.world)?.clone(),
            frame: spot.placed.frame,
        })
    };
    let support = |cut: &MeasuredCut| {
        let on = cut.support.as_ref()?;
        let place = scene.placement_of(on.component, &on.path).and_then(|placed| scene.followed_frame(&s.doc, on, placed));
        Some(Stood { place, ..stood(followed(s, &scene, cut)?)? })
    };
    let all = |m: &KeptMeasurement| -> Vec<Option<Stood>> {
        let on = m.cut.as_deref().filter(|cut| cut.support_body().is_some()).map(support);
        m.items.iter().cloned().map(stood).chain(on).collect()
    };
    s.doc.measurements.iter().flat_map(all).collect()
}

/// The face or edge the plane of `cut` follows, as an item measured of it is kept; where its body
/// does not have it now, the body (`None`: it follows neither).
fn followed(s: &Session, scene: &Scene, cut: &MeasuredCut) -> Option<MeasuredItem> {
    let body = cut.support_body()?;
    let picked = || {
        let on = &cut.support.as_ref()?.geometry;
        let b = find(&s.doc, scene, &body).ok()?.body;
        let index = on.index_on(b)?;
        let (kind, name, at) = if matches!(on, SectionGeometry::Edge(_)) {
            ("edge", marked::edge_face_names(b).get(index)?.clone(), solidcraft_kernel::edge_middle(&b.body, index).ok()??)
        } else {
            let closest = b.body.closest_to_point(&[index], &[], [0.0; 3]).ok()??;
            ("face", solidcraft_doc::naming::face_names(b).get(index)?.clone(), Vec3::from(closest.to))
        };
        let at = scene.timeline.made_at(&body.body, body.maker, at)?;
        Some(MeasuredItem { kind: kind.into(), name, at: Some([at.x, at.y, at.z]), ..body.clone() })
    };
    picked().or_else(|| Some(body.clone()))
}

/// Let `change` say of each item of the kept measurements that `stood` somewhere before a command
/// what it is on after it, and of the face or edge the plane of a cut follows.
pub(super) fn follow(s: &mut Session, stood: &[Option<Stood>], mut change: impl FnMut(&mut MeasuredItem, &Stood)) {
    if stood.iter().all(Option::is_none) {
        return;
    }
    let mut measurements = s.doc.measurements.clone();
    let mut stood = stood.iter();
    for m in &mut measurements {
        for item in &mut m.items {
            let Some(Some(was)) = stood.next() else { continue };
            let before = item.clone();
            change(item, was);
            if item.path != before.path {
                item.placed = placed_name(s, &item.path);
            }
            if let Some(cut) = &mut m.cut {
                carry_cut(s, cut, &before, item, was);
            }
        }
        let Some(mut item) = m.cut.as_ref().and_then(|cut| cut.support_body()) else { continue };
        let Some(Some(was)) = stood.next() else { continue };
        change(&mut item, was);
        if let Some(cut) = m.cut.as_mut().filter(|_| !item.gone)
            && let Some(now) = followed_to(s, cut, item, was)
        {
            **cut = now;
        }
    }
    if measurements != s.doc.measurements {
        s.doc_mut().measurements = measurements;
        follow_steps(s);
    }
}

/// `cut` once what its plane follows, which `was` there, is on the body of `item` (`None`: that does not
/// have it).
fn followed_to(s: &Session, cut: &MeasuredCut, mut item: MeasuredItem, was: &Stood) -> Option<MeasuredCut> {
    let mut cut = cut.clone();
    let on = cut.support.as_mut()?;
    let renamed = !item.name.is_empty();
    item.kind = if was.edge.is_some() { "edge" } else { "face" }.into();
    (on.output, on.feature, on.component, on.path) = (Some(item.body.clone()), item.maker, item.component, item.path.clone());
    // Another body has the face or edge now: it calls it otherwise, and can have another frame on it.
    if renamed {
        let scene = scene_of(s).ok()?;
        let spot = find(&s.doc, &scene, &item).ok()?;
        on.geometry = on.geometry.renamed_on(spot.body, spot.index?)?;
        let frame = scene.followed_frame(&s.doc, on, scene.placement_of(on.component, &on.path)?)?;
        cut.plane = solidcraft_doc::map_plane(&mat_mul(&mat_inverse(&frame)?, was.place.as_ref()?), &cut.plane)?;
    }
    Some(cut)
}

/// The plane that cuts the body of `item`, picked as `before`, stays where the design shows it, in
/// whatever component the body is now. A construction plane or axis it follows goes along when that
/// is there too.
fn carry_cut(s: &Session, cut: &mut MeasuredCut, before: &MeasuredItem, item: &MeasuredItem, was: &Stood) {
    let now = s.placed_document().stored_path_placement(&item.path).filter(|_| item.component != before.component);
    if let (Some((_, now)), Some(was)) = (now, was.place)
        && let Some(back) = mat_inverse(&now)
    {
        cut.take_along(&mat_mul(&back, &was));
    }
    if cut.support_body().is_some() {
        return;
    }
    if let Some(on) = cut.support.as_mut().filter(|on| on.component == before.component && on.path == before.path)
        && s.doc.feature(on.feature).is_some_and(|f| f.component == item.component)
    {
        (on.component, on.path) = (item.component, item.path.clone());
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

/// `kept` measured now.
fn row(s: &Session, scene: &Scene, kept: &KeptMeasurement) -> Result<MeasurementRow> {
    let stands = stands(&s.doc, scene, kept);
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
        cut: None,
    };
    if let Some((at, why)) = stands.missing() {
        (row.state, row.why) = (state(at), Some(why));
    } else {
        match measure_changed(&s.measured_cache, scene, kept, &stands) {
            Ok(number) => {
                let into = match kept.value.as_str() {
                    "angle" => &mut row.deg,
                    "area" | CUT_AREA => &mut row.mm2,
                    "volume" => &mut row.mm3,
                    _ => &mut row.mm,
                };
                *into = Some(number.value);
                row.exact = Some(number.exact);
                (row.from, row.to) = number.ends.unzip();
            }
            Err(MeasureError::Cancelled) => return Err(EngineError::Cancelled("measure".into())),
            Err(MeasureError::Failed(why)) => (row.state, row.why) = (State::Unchecked, Some(why)),
        }
    }
    let at = stands.cut.and_then(std::result::Result::ok);
    let plain = |v: Vec3| [v.x + 0.0, v.y + 0.0, v.z + 0.0];
    row.cut = kept.cut.as_ref().map(|cut| MeasurementCutPlane {
        follows: cut.support.as_ref().map(|on| s.section_support_label(on)),
        offset: cut.offset.clone(),
        origin: at.map(|p| plain(p.origin)),
        normal: at.map(|p| plain(p.normal())),
    });
    row.items = kept.items.iter().zip(stands.items).map(|(item, stand)| item_row(item, stand)).collect();
    Ok(row)
}

/// The step `kept` is measured after as a parameter: the earliest one from which it is there and
/// gives the number it gives at the end. Or why it can't be a parameter.
fn step_of(s: &Session, kept: &KeptMeasurement) -> std::result::Result<u64, String> {
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let results = s.model.results.iter().take(marker).filter(|r| !r.skipped);
    let steps: Vec<(u64, Arc<ModelState>)> = results.map(|r| (r.id, r.state.clone())).collect();
    let at = |n: usize| {
        let scene = Scene::after(&s.doc, steps.get(..n)?)?;
        let bodies: Vec<String> = kept.items.iter().map(|i| stand(&s.doc, &scene, i).body).collect();
        gauge_one(&s.doc, &s.measured_cache, &scene, kept).ok().map(|v| (v, bodies))
    };
    let last = steps.len();
    let scene = Scene::after(&s.doc, &steps).ok_or("the design has no body yet")?;
    let end = gauge_one(&s.doc, &s.measured_cache, &scene, kept)?;
    drop(scene);
    let follows = kept.cut.as_ref().and_then(|cut| cut.support.as_ref());
    // Its bodies, and where the plane of a cut is that follows something.
    let geometry = |n: usize, bodies: &[String]| -> Option<(Vec<(u64, u64)>, Option<Mat>)> {
        let state = &steps.get(n.checked_sub(1)?)?.1;
        let bodies = bodies.iter().map(|b| state.body(b).and_then(|b| Some((b.feature, b.geometry_key()?)))).collect::<Option<_>>()?;
        Some((bodies, follows.map(|on| support_frame(&s.doc, state, on, &IDENTITY)).map_or(Some(None), |frame| frame.map(Some))?))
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

/// The kept measurements that nothing uses yet, by their parameters' names: a list of the
/// parameters shows what they are too, or why they have no number.
pub(super) fn unused_values(s: &Session) -> HashMap<String, std::result::Result<solidcraft_doc::expr::Value, String>> {
    let mut steps = Steps::default();
    let mut found = HashMap::new();
    for d in s.doc.measured_params().into_iter().filter(|d| d.value.is_none() && d.problem.is_none()) {
        let Some(kept) = s.doc.measured_param(&d.name) else { continue };
        let value = steps.measure(s, kept).map(|v| solidcraft_doc::expr::Value::of_kind(d.kind, v));
        let name = d.name.clone();
        found.insert(name, value.map_err(|why| solidcraft_doc::DrivenParam { problem: Some(why), ..d }.no_number()));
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
        MeasurementItemKind::Edge => ("edge", marked::edge_face_names(own), edge_picked(shown, pick.index, at)),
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
    item.at = Some(marked::point(at.ok_or_else(|| bad(cmd, format!("the point on `{}` can't be kept", pick.body)))?));
    Ok(item)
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
    /// The cut face of a section, or an edge or a corner of one, which go with the section. The
    /// area of a whole cut can be kept ([`Session::cut_area_item`]).
    CutFace,
    /// The area of a cut face that is only a part of the cut of its body.
    CutPart,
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

    /// What `measurement.add` and `measurement.edit` take to keep the area of the picked cut face
    /// `sel`: the `items` and the `cut`. Only of a whole cut: that is what is kept.
    pub fn cut_area_item(&self, sel: &Sel) -> std::result::Result<Value, NotKept> {
        let Sel::CutFace { body, plane, point } = sel else { return Err(self.measurement_refusal(sel).unwrap_or(NotKept::CutFace)) };
        if !self.cut_face_ready(sel).is_some_and(|face| face.is_ok_and(|face| face.is_whole())) {
            return Err(NotKept::CutPart);
        }
        Ok(cut_area_of(body, *plane, *point))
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

/// What `measurement.add` takes to keep the area where the plane `section` of the section on show cuts
/// `body`, for a slice the cut that `point` is on.
pub fn cut_area_of(body: &str, section: u64, point: Vec3) -> Value {
    json!({"items": [{"type": "body", "body": body}], "cut": {"section": section, "point": [point.x, point.y, point.z]}})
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
        Measure::CutArea => "Cut area",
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
    let items = capture(s, &scene, &given.items, CMD)?;
    let value = serde_json::to_value(given.value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let mut kept = KeptMeasurement { id: ObjectId::numbered(0), name, value, items, cut: None, param: None, after: None };
    kept.cut = cut_of(s, &scene, &kept, given.cut.is_some().then(|| p.get("cut")).flatten(), CMD)?;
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

/// The plane `given` names for the body of `kept`: only a cut has one, and always one.
fn cut_of(s: &Session, scene: &Scene, kept: &KeptMeasurement, given: Option<&Value>, cmd: &str) -> Result<Option<Box<MeasuredCut>>> {
    let cut = match (kept.value == CUT_AREA, given) {
        (false, None) => return Ok(None),
        (false, Some(_)) => return Err(bad(cmd, "`cut` goes with the value `cut_area`")),
        (true, None) => return Err(bad(cmd, "`cut_area` needs `cut`, the plane that cuts the body")),
        (true, Some(cut)) => cut,
    };
    let [body] = kept.items.as_slice() else { return Err(bad(cmd, "`cut_area` is measured of one body")) };
    if body.kind != "body" {
        return Err(bad(cmd, "`cut_area` is measured of a body, not of a face or an edge"));
    }
    super::section::kept_cut(s, scene, body, cut, cmd).map(|cut| Some(Box::new(cut)))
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
    let repicked = given.items.is_some() || given.cut.is_some();
    if given.name.is_none() && !repicked {
        return Err(bad(CMD, "give its new `name`, or the `items` to measure from now on"));
    }
    let mut kept = s.doc.measurements.get(i).cloned().ok_or_else(|| bad(CMD, "no such measurement"))?;
    if let Some(name) = &given.name {
        kept.name = checked_name(name, CMD)?;
    }
    let scene = scene_of(s)?;
    let place = |kept: &KeptMeasurement| kept.items.first().map(|item| (item.component, item.path.clone()));
    let was = place(&kept);
    if let Some(items) = &given.items {
        kept.items = capture(s, &scene, items, CMD)?;
    }
    if given.cut.is_some() {
        kept.cut = cut_of(s, &scene, &kept, p.get("cut"), CMD)?;
    } else if kept.cut.is_some() && place(&kept) != was {
        return Err(bad(CMD, "this body is in another component than the one it was: give `cut` too, the plane that cuts it"));
    } else if kept.cut.is_some() && kept.items.first().is_some_and(|item| item.kind != "body") {
        return Err(bad(CMD, "`cut_area` is measured of a body, not of a face or an edge"));
    }
    // A lost one can be renamed.
    let mut row = if repicked { measured(s, &scene, &kept, CMD)? } else { row(s, &scene, &kept)? };
    drop(scene);
    let old = kept.param.clone();
    // Measured where it was before, if what was picked now is there: what uses it stays after it.
    let stays = old.is_some() && (!repicked || Steps::default().measure(s, &kept).is_ok());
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
    // (one that has a name in expressions has it also when every step up to its own was deleted)
    if kept.after.is_some() || kept.param.is_some() {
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
    if repicked {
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
