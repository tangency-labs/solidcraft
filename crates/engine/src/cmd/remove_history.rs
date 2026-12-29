//! Remove History (#18698): a body's history replaced by a base feature that holds its B-rep as
//! it is, so it is edited directly from then on (Press Pull, Delete Face, Move Face), as an
//! imported body is.
//!
//! When the body passes the kernel's checks cleanly, the base feature freezes it into native
//! `ImportRecords` (`records_from_bodies`, stored as `blobs/*.records`) rather than round-tripping
//! through STEP, preserving per-edge/per-vertex tolerances (including repairs) and 1-to-1 face
//! indexing. When the body has a kernel refusal or failing check, it falls back to STEP so the
//! flaw is never hidden behind `native: true`.
//!
//! The features that built only this body go; one that also builds or changes another body stays,
//! with every feature of this body before it, so the other bodies keep their history and their
//! geometry. Unlinked single-body imports that own only this body are updated in place instead of
//! being kept alongside a Remove feature. When other features kept still build the body, a Remove
//! feature takes their body away just before the base feature brings the frozen one in.
//!
//! References to the body's faces and edges (later features, joints, face appearances) are moved
//! to the base feature's faces through the face correspondence kept for each face. The appearance
//! of a face that a later feature cut into pieces goes to every piece. A reference that still fails
//! is reported, never dropped silently.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;
use solidcraft_doc::appearance::FaceLook;
use solidcraft_doc::{BodyName, Document, FeatureKind, Model, ModelBody};
use solidcraft_values::Vec3;

use super::CommandSpec;
use crate::params::{bad, str_};
use crate::schema::browser::{RemoveHistoryBroken, RemoveHistoryParams, RemoveHistoryResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "body.remove_history";
const CONTRACT: TypedContract<RemoveHistoryParams> = TypedContract::new();
/// How many places in the body's history are tried for the base feature: each is one evaluation.
const MAX_TRIALS: usize = 32;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("body.remove_history", "Remove History", crate::checked!("body.remove_history", remove_history))
    .begins_edit()
    .icon("body")
    .contract(&CONTRACT)
    .output(output_schema_for::<RemoveHistoryResult>)
    .params(
        "body: its name → feature, name: the base feature that now holds the body's B-rep; removed: [the features that went: those that built only this body, and the sketches only they used]; kept: [features that built this body and also build or change other bodies, so they stay]; remove?: the Remove feature added before the base when kept features still build the body; faces, edges, vertices, volume_before, volume_after: the body before and after; broken: [{feature, error}] (features that worked and now fail); notes?: [references to the body's faces that could not move to the base feature's]. One undo step; refused, with why, when nothing can be removed",
    )];

pub(super) enum FrozenPayload {
    Records(solidcraft_kernel::SharedRecords),
    Step(std::sync::Arc<str>),
}

/// The body as it is frozen, and the base feature's payload with each of its faces' place in it.
pub(super) struct Frozen {
    pub(super) payload: FrozenPayload,
    /// For each face of the body (by index), the face of the imported base it became when
    /// uniquely identified.
    pub(super) faces: Vec<Option<usize>>,
    pub(super) names: std::sync::Arc<Vec<String>>,
    pub(super) component: u64,
}

/// The body's B-rep kept as the design's own record; `None` where it doesn't read back whole. A
/// closed surface body is kept as the surface it is, its inside empty ([`ModelBody::exchange_body`]):
/// only the model's word says so, and a record has the kernel's body alone.
pub(super) fn try_freeze_native(body: &ModelBody) -> Option<FrozenPayload> {
    let kept = body.exchange_body().ok()?;
    // Kept native only on a check that ran and passed (a mesh as always): `gate` takes a check
    // that did not run as not verified.
    if !matches!(solidcraft_kernel::failing_check(&kept).and_then(solidcraft_kernel::Checked::gate), Ok(None)) {
        return None;
    }
    let entry = solidcraft_kernel::NativeRecordBody { name: body.name.clone(), body: &kept, issues: Vec::new() };
    let (records, _) = solidcraft_kernel::records_from_bodies(&body.name, &[entry]).ok()?;
    let records = solidcraft_kernel::records_frozen(&records, &kept);
    let imp = solidcraft_kernel::records_import(&records).ok()?;
    (imp.bodies.len() == 1 && imp.warnings.is_empty()).then_some(FrozenPayload::Records(records))
}

pub(super) fn freeze(s: &Session, body: &ModelBody) -> Result<Frozen> {
    if let Some(payload) = try_freeze_native(body) {
        return Ok(as_records(s, body, payload));
    }
    freeze_step(s, body).map(|(frozen, _)| frozen)
}

/// [`freeze`] for a copy that must hold the body exactly (a package without history, a body whose
/// history is removed): a flawed body STEP does not bring back as it is (an imported open body,
/// #37071), or whose shape the kernel cannot measure to tell, is kept as records that say what is
/// wrong with it, as a linked design's is. That the STEP text reads is not enough: of a solid with
/// a face it does not take, scx brings in the other faces.
pub(super) fn freeze_exact(s: &Session, body: &ModelBody) -> Result<Frozen> {
    if let Some(payload) = try_freeze_native(body) {
        return Ok(as_records(s, body, payload));
    }
    let step = freeze_step(s, body);
    if let Ok((_, read)) = &step
        && shape(body).and_then(|was| Ok(same_shape(was, shape_of(read)?))).unwrap_or(false)
    {
        return step.map(|(frozen, _)| frozen);
    }
    match flawed_records(s, body) {
        Some(payload) => Ok(as_records(s, body, payload)),
        None => step.map(|(frozen, _)| frozen),
    }
}

/// `body` frozen as `records` of itself: its faces keep their places.
fn as_records(s: &Session, body: &ModelBody, records: FrozenPayload) -> Frozen {
    Frozen {
        payload: records,
        faces: (0..body.body.face_count()).map(Some).collect(),
        names: solidcraft_doc::naming::face_names(body),
        component: s.doc.model_body_component(body),
    }
}

/// The records of a body its check fails saying so; `None` when they would not
/// say it needs repair (its check passed, or was stopped before it could tell), or do not read back.
fn flawed_records(s: &Session, body: &ModelBody) -> Option<FrozenPayload> {
    let issues = super::component_link::record_issues(&s.model, &body.name, &body.body, true);
    if !issues.iter().any(|issue| issue.kind == solidcraft_kernel::IssueKind::NeedsRepair) {
        return None;
    }
    // A closed surface body as the surface it is, as [`try_freeze_native`] keeps it.
    let kept = body.exchange_body().ok()?;
    let entry = solidcraft_kernel::NativeRecordBody { name: body.name.clone(), body: &kept, issues };
    let (records, _) = solidcraft_kernel::records_from_bodies(&body.name, &[entry]).ok()?;
    let records = solidcraft_kernel::records_frozen(&records, &kept);
    let imp = solidcraft_kernel::records_import(&records).ok()?;
    (imp.bodies.len() == 1).then_some(FrozenPayload::Records(records))
}

/// The body through STEP, and as it reads back.
fn freeze_step(s: &Session, body: &ModelBody) -> Result<(Frozen, solidcraft_kernel::Body)> {
    let exported = solidcraft_kernel::step_export_with_face_ids(&[&*body.exchange_body()?], "SolidCraft base body")?;
    let step: std::sync::Arc<str> = exported.text.into();
    let imported = solidcraft_kernel::step_import_shared(&step)?;
    let [read] = imported.bodies.as_slice() else {
        return Err(bad(CMD, format!("{} did not read back as one body from its B-rep ({} bodies)", body.name, imported.bodies.len())));
    };
    // A STEP face split at a seam does not identify just one imported face.
    let mut read_faces: BTreeMap<u64, Option<usize>> = BTreeMap::new();
    for (index, entity) in read.face_origin.iter().enumerate() {
        read_faces.entry(*entity).and_modify(|previous| *previous = None).or_insert(Some(index));
    }
    let written = exported.face_ids.first().map_or(&[][..], Vec::as_slice);
    let faces = (0..body.body.face_count())
        .map(|k| written.get(k).filter(|entity| **entity != 0).and_then(|entity| read_faces.get(entity)).copied().flatten())
        .collect();
    let names = solidcraft_doc::naming::face_names(body);
    let component = s.doc.model_body_component(body);
    Ok((Frozen { payload: FrozenPayload::Step(step), faces, names, component }, read.body.clone()))
}

/// Whether `read`, the bodies a STEP text or records gave back, are `was`, one for one and in shape. That
/// they read is not enough: of a solid with a face it does not take, scx brings in the other faces.
/// A mesh has no shape to compare.
fn came_back(was: &[&solidcraft_kernel::Body], read: &[solidcraft_kernel::ImportedBody]) -> bool {
    let same = |was: &solidcraft_kernel::Body, now: &solidcraft_kernel::Body| {
        was.is_mesh() || now.is_moved_from(was, &IDENTITY) || shape_of(was).and_then(|was| Ok(same_shape(was, shape_of(now)?))).unwrap_or(false)
    };
    was.len() == read.len() && was.iter().zip(read).all(|(was, now)| same(was, &now.body))
}

/// What a base feature holds `bodies` as, named `names`: `step`, their STEP text, where it brings each of
/// them back as it is, else records that say what is wrong with them, where those do. Refused where
/// neither does, rather than leaving out faces.
pub(super) fn whole_payload(s: &Session, cmd: &str, names: &[String], bodies: &[&solidcraft_kernel::Body], step: String) -> Result<FrozenPayload> {
    let read = solidcraft_kernel::step_import_shared(&step);
    if read.as_ref().is_ok_and(|read| came_back(bodies, &read.bodies)) {
        return Ok(FrozenPayload::Step(step.into()));
    }
    let as_records = || {
        let entries: Vec<_> = names
            .iter()
            .zip(bodies)
            .map(|(name, body)| solidcraft_kernel::NativeRecordBody {
                name: name.clone(),
                body,
                issues: super::component_link::record_issues(&s.model, name, body, true),
            })
            .collect();
        let (records, _) = solidcraft_kernel::records_from_bodies(names.first()?, &entries).ok()?;
        let back = solidcraft_kernel::records_import(&records).ok()?;
        came_back(bodies, &back.bodies).then_some(FrozenPayload::Records(records))
    };
    if let Some(records) = as_records() {
        return Ok(records);
    }
    read?;
    Err(bad(cmd, format!("{} does not come back the same from its B-rep", names.join(", "))))
}

/// The largest gap (mm) between an edge and its face that [`freeze_as_saved`] states in a record: a
/// few times the 0.0027 mm of the worst round known (#39228), and too small to see. A body with a
/// larger one goes the way it always has.
const SAVED_GAP: f64 = 0.01;

/// [`freeze`], for a body kept as an earlier version saved it. One with a gap that version let
/// through (#39228) is refused as a record, and its STEP text can come back without the face at the
/// gap: it is frozen as its own record with the gap stated as the edge's tolerance, where that
/// comes back as it was saved and passes the check. Only a closed body is, and only opening a saved design asks for it.
/// One whose STEP text is no single body, as of a body in two pieces that fails a check
/// (#40692), or reads as another body, as of a solid with a face scx does not take (the others come
/// in), is frozen as its own record where that comes back as it was saved: it is what the
/// design was saved with, and the choice left is to show another body in its place.
pub(super) fn freeze_as_saved(s: &Session, body: &ModelBody) -> Result<Frozen> {
    let frozen = freeze(s, body);
    let back = match &frozen {
        Ok(Frozen { payload: FrozenPayload::Records(_), .. }) => true,
        Ok(Frozen { payload: FrozenPayload::Step(step), .. }) => {
            solidcraft_kernel::step_import_shared(step).is_ok_and(|read| matches!(read.bodies.as_slice(), [read] if comes_back(body, &read.body)))
        }
        Err(_) => false,
    };
    if back {
        return frozen;
    }
    let stated = || {
        let entry = solidcraft_kernel::NativeRecordBody { name: body.name.clone(), body: &body.body, issues: Vec::new() };
        let (records, _) = solidcraft_kernel::records_from_bodies(&body.name, &[entry]).ok()?;
        let records = solidcraft_kernel::records_stating_their_gaps(&records.0, SAVED_GAP)?;
        let read = solidcraft_kernel::records_import(&records).ok()?;
        // As [`try_freeze_native`] wants it: nothing to warn of, and a check that ran and passed.
        let sound =
            |read: &solidcraft_kernel::Body| matches!(solidcraft_kernel::failing_check(read).and_then(solidcraft_kernel::Checked::gate), Ok(None));
        let kept = read.warnings.is_empty() && matches!(read.bodies.as_slice(), [read] if sound(&read.body) && comes_back(body, &read.body));
        kept.then_some(records)
    };
    let as_it_is = || {
        // A closed surface body as the surface it is, as [`try_freeze_native`] keeps it.
        let as_shown = body.exchange_body().ok()?;
        let entry = solidcraft_kernel::NativeRecordBody { name: body.name.clone(), body: &as_shown, issues: Vec::new() };
        let (records, _) = solidcraft_kernel::records_from_bodies(&body.name, &[entry]).ok()?;
        let read = solidcraft_kernel::records_import(&records).ok()?;
        let kept = read.warnings.is_empty() && matches!(read.bodies.as_slice(), [read] if comes_back(body, &read.body));
        kept.then_some(records)
    };
    let with_its_gaps = if body.body.is_surface() { None } else { stated() };
    let Some(records) = with_its_gaps.or_else(as_it_is) else { return frozen };
    Ok(Frozen {
        payload: FrozenPayload::Records(records),
        faces: (0..body.body.face_count()).map(Some).collect(),
        names: solidcraft_doc::naming::face_names(body),
        component: s.doc.model_body_component(body),
    })
}

/// Whether `read` is `body`'s shape.
fn comes_back(body: &ModelBody, read: &solidcraft_kernel::Body) -> bool {
    let mut again = body.clone();
    again.body = read.clone();
    super::open_saved_model::difference(body, Some(&again)).is_none()
}

/// The faces of the body that show a face appearance of the design (by index), each with a point on it.
type LookPieces = Vec<(usize, Vec3)>;

/// One way of removing the history: the document, its model and what changed.
struct Trial {
    doc: Document,
    model: Model,
    base: u64,
    remove: Option<u64>,
    removed: Vec<u64>,
    broken: Vec<(String, String)>,
    /// What could not move to the base feature's faces.
    notes: Vec<String>,
}

/// A body's shape as the checks compare it: faces, edges, vertices, shells, volume, centroid, and bounds.
#[derive(Clone, Copy, Debug)]
struct Shape {
    faces: usize,
    edges: usize,
    vertices: usize,
    shells: usize,
    volume: f64,
    centroid: [f64; 3],
    bbox_min: [f64; 3],
    bbox_max: [f64; 3],
}

/// No motion: [`solidcraft_doc::kernel::Body::is_moved_from`] by it reads two records as the same.
const IDENTITY: [[f64; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn shape(body: &ModelBody) -> Result<Shape> {
    // A closed surface body holds no volume, before and after.
    shape_of(&*body.exchange_body()?)
}

fn shape_of(body: &solidcraft_kernel::Body) -> Result<Shape> {
    let m = solidcraft_kernel::measure(body)?;
    Ok(Shape {
        faces: body.face_count(),
        edges: body.edge_count(),
        vertices: body.vertex_count(),
        shells: body.shell_count(),
        volume: m.volume,
        centroid: [m.centroid.x, m.centroid.y, m.centroid.z],
        bbox_min: [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z],
        bbox_max: [m.bbox.max.x, m.bbox.max.y, m.bbox.max.z],
    })
}

fn shape_scale(s: Shape) -> f64 {
    let extent = [0, 1, 2]
        .into_iter()
        .filter_map(|i| {
            let (lo, hi) = (s.bbox_min[i], s.bbox_max[i]);
            (lo.is_finite() && hi.is_finite()).then(|| (hi - lo).abs())
        })
        .fold(0.0_f64, f64::max);
    let coords = s.centroid.into_iter().chain(s.bbox_min).chain(s.bbox_max).filter(|v| v.is_finite()).map(f64::abs).fold(0.0_f64, f64::max);
    extent.max(coords)
}

fn same_coords(a: [f64; 3], b: [f64; 3], tolerance: f64) -> bool {
    a.into_iter().zip(b).all(|(x, y)| match (x.is_finite(), y.is_finite()) {
        (false, false) => true,
        (true, true) => (x - y).abs() <= tolerance,
        _ => false,
    })
}

/// The same topology and, within the kernel's measuring accuracy, the same volume, centroid, and bounds.
fn same_shape(a: Shape, b: Shape) -> bool {
    let vol_tol = 1e-6 * a.volume.abs().max(b.volume.abs()).max(1.0);
    let len_tol = 1e-4 * shape_scale(a).max(shape_scale(b)).max(1.0);
    (a.faces, a.edges, a.vertices, a.shells) == (b.faces, b.edges, b.vertices, b.shells)
        && (a.volume - b.volume).abs() <= vol_tol
        && same_coords(a.centroid, b.centroid, len_tol)
        && same_coords(a.bbox_min, b.bbox_min, len_tol)
        && same_coords(a.bbox_max, b.bbox_max, len_tol)
}

/// Whether `now` is `was` built again. The very same kernel body (shared data) is unchanged by
/// construction, and so is one whose record is the same, read without measuring (a pattern's
/// copies built again from the base feature's record, a body the kernel cannot measure); only a
/// body built again differently is measured.
pub(super) fn unchanged(was: &ModelBody, now: &ModelBody) -> Result<bool> {
    Ok(now.body.same_shape(&was.body) || now.body.is_moved_from(&was.body, &IDENTITY) || same_shape(shape(was)?, shape(now)?))
}

/// Each string in `v` that `f` rewrites, rewritten; whether any was.
fn rewrite_strings(v: &mut Value, f: &dyn Fn(&str) -> Option<String>) -> bool {
    match v {
        Value::String(text) => match f(text) {
            Some(new) => {
                *text = new;
                true
            }
            None => false,
        },
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| rewrite_strings(item, f) | changed),
        Value::Object(map) => map.values_mut().fold(false, |changed, item| rewrite_strings(item, f) | changed),
        _ => false,
    }
}

/// `text` with the face names `map` moves moved, or `None` when it names none of them. Only a
/// name the map moves counts: an order-only canonicalization from `remap_topology` must neither
/// rewrite untouched strings nor block rewriting an unsorted legacy edge name.
fn renamed_text(text: &str, map: &BTreeMap<String, Option<String>>) -> Option<String> {
    if map.is_empty() || !text.contains(':') || text.len() > 64 * 1024 {
        return None;
    }
    let (none, none_bodies) = (BTreeMap::new(), BTreeMap::new());
    let baseline = solidcraft_doc::remap_topology(text, &none, &none_bodies);
    let mapped = solidcraft_doc::remap_topology_faces(text, &none, &none_bodies, map).ok()?;
    (mapped != baseline).then_some(mapped)
}

/// Move the names `map` holds of `body`'s faces wherever the features of `doc` after `base`, its
/// joints and its face appearances name them.
pub(super) fn move_faces(doc: &mut Document, base: u64, body: &str, map: &BTreeMap<String, Option<String>>) -> Result<()> {
    let rename = |text: &str| renamed_text(text, map);
    let at = doc.feature_index(base).unwrap_or(usize::MAX);
    for f in doc.features.iter_mut().skip(at.saturating_add(1)) {
        moved(f, &rename)?;
    }
    for joint in &mut doc.assembly.joints {
        moved(joint, &rename)?;
    }
    for origin in &mut doc.assembly.origins {
        moved(origin, &rename)?;
    }
    for face in doc.appearances.faces.iter_mut().filter(|face| face.body == body) {
        if let Some(new) = face.name.as_deref().and_then(rename) {
            face.name = Some(new);
        }
    }
    Ok(())
}

/// Whether a string in `v` may name a face `map` moves: one the renaming rewrites (in any spelling
/// it reads, an older design's included), one an attachment finds by name or unsplit stem, or one
/// the renaming cannot read (an error with this map says nothing about a smaller one).
fn names_any(v: &Value, map: &BTreeMap<String, Option<String>>) -> bool {
    match v {
        Value::String(text) => {
            map.contains_key(text.as_str()) || map.contains_key(solidcraft_doc::naming::strip_piece(text)) || renames_or_fails(text, map)
        }
        Value::Array(items) => items.iter().any(|i| names_any(i, map)),
        Value::Object(fields) => fields.values().any(|i| names_any(i, map)),
        _ => false,
    }
}

/// Whether [`renamed_text`] rewrites `text` with `map`, or cannot read it.
fn renames_or_fails(text: &str, map: &BTreeMap<String, Option<String>>) -> bool {
    if map.is_empty() || !text.contains(':') || text.len() > 64 * 1024 {
        return false;
    }
    let (none, none_bodies) = (BTreeMap::new(), BTreeMap::new());
    let baseline = solidcraft_doc::remap_topology(text, &none, &none_bodies);
    solidcraft_doc::remap_topology_faces(text, &none, &none_bodies, map).map_or(true, |mapped| mapped != baseline)
}

/// `item` with every face or edge name in it moved through `faces`; unchanged when none is.
pub(super) fn moved<T: serde::Serialize + serde::de::DeserializeOwned>(item: &mut T, rename: &dyn Fn(&str) -> Option<String>) -> Result<()> {
    let mut value = serde_json::to_value(&*item).map_err(|e| bad(CMD, e.to_string()))?;
    if rewrite_strings(&mut value, rename) {
        *item = serde_json::from_value(value).map_err(|e| bad(CMD, e.to_string()))?;
    }
    Ok(())
}

fn value_mentions_import(v: &Value, fid_prefix: &str, body_prefix: &str, body_name: &str) -> bool {
    match v {
        Value::String(text) => text == body_name || text.contains(fid_prefix) || text.contains(body_prefix),
        Value::Array(items) => items.iter().any(|i| value_mentions_import(i, fid_prefix, body_prefix, body_name)),
        Value::Object(map) => map.values().any(|i| value_mentions_import(i, fid_prefix, body_prefix, body_name)),
        _ => false,
    }
}

fn feature_reads_import_topology(f: &solidcraft_doc::Feature, import_id: u64, body_name: &str) -> bool {
    if matches!(&f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }) {
        return false;
    }
    let fid_prefix = format!("F{import_id}:");
    let body_prefix = format!("{body_name}:");
    serde_json::to_value(f).map_or(true, |v| value_mentions_import(&v, &fid_prefix, &body_prefix, body_name))
}

fn remove_history(s: &mut Session, p: &Value) -> Result<Value> {
    let asked = str_(p, "body").map(str::trim).filter(|b| !b.is_empty()).ok_or_else(|| bad(CMD, "`body` must name the body"))?;
    // A placed copy's name means the body it shows.
    let name = s.own_body_name(asked).ok_or_else(|| bad(CMD, format!("no body `{asked}`")))?;
    if s.doc.marker.is_some_and(|m| m < s.doc.features.len()) {
        return Err(bad(CMD, "the history marker is rolled back: move it to the end first"));
    }
    let state = s.model.state();
    let before = state.body(&name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?.clone();
    if before.body.is_mesh() {
        return Err(bad(CMD, "not supported yet: removing the history of a mesh body"));
    }
    let all = s.body_features();
    let built = all.get(&name).cloned().unwrap_or_default();
    let order: HashMap<u64, usize> = s.doc.features.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    let shared: BTreeSet<u64> = all.iter().filter(|(body, _)| **body != name).flat_map(|(_, list)| list.iter().copied()).collect();
    let place = |id: &u64| order.get(id).copied().unwrap_or(usize::MAX);
    let last_built = built.iter().map(place).max();
    // An unlinked single-body import (owning no child subcomponents) can be updated in place so
    // its component, occurrences and joints keep their identity without leaving an old import row,
    // provided no intermediate feature of another body reads its topology before its last builder.
    let can_replace_in_place = |id: u64| {
        !shared.contains(&id)
            && !s.doc.links.values().any(|l| l.feature == id)
            && s.doc.feature(id).is_some_and(|f| {
                matches!(&f.kind, FeatureKind::Import { skip, .. } if skip.is_empty())
                    && !s.doc.components.iter().any(|c| c.parent == f.component && c.id != f.component)
            })
            && s.model.result(id).is_some_and(|r| r.state.bodies.iter().filter(|b| b.feature == id).count() == 1)
            && !s.doc.features.iter().any(|f| {
                !built.contains(&f.id)
                    && place(&id) < place(&f.id)
                    && last_built.is_some_and(|end| place(&f.id) < end)
                    && feature_reads_import_topology(f, id, &name)
            })
    };
    // A linked design's or multi-body inserted file's import keeps its component and its link.
    let fixed = |id: u64| {
        s.doc.feature(id).is_none_or(|f| {
            s.doc.links.values().any(|l| l.feature == id)
                || matches!(f.kind, FeatureKind::MeshImport { .. })
                || ((f.made_component.is_some() || s.doc.feature_owns_component(f)) && !can_replace_in_place(id))
        })
    };
    if let [only] = built.as_slice()
        && s.doc.feature(*only).is_some_and(|f| matches!(f.kind, FeatureKind::Import { .. }))
    {
        return Err(bad(CMD, format!("{name} has no history to remove: it is a base body already")));
    }
    // Every feature of this body before the last one that stays feeds what that one does to the
    // other bodies: those stay too.
    let last_kept = built.iter().filter(|id| shared.contains(id) || fixed(**id)).map(place).max();
    let mut removable: Vec<u64> = built.iter().copied().filter(|id| last_kept.is_none_or(|k| place(id) > k)).collect();
    removable.sort_by_key(place);
    let in_place_import = removable
        .first()
        .copied()
        .filter(|&id| can_replace_in_place(id) && s.doc.feature(id).is_some_and(|f| f.made_component.is_some() || s.doc.feature_owns_component(f)));
    let feature_name = |id: &u64| s.doc.feature(*id).map(|f| f.name.clone()).unwrap_or_default();
    let kept_builders: Vec<u64> = built.iter().copied().filter(|id| !removable.contains(id)).collect();
    if removable.is_empty() {
        let kept: Vec<String> = kept_builders.iter().map(feature_name).collect();
        return Err(bad(CMD, format!("nothing to remove: every feature that built {name} also builds other bodies ({})", kept.join(", "))));
    }
    let last = *removable.last().ok_or_else(|| bad(CMD, "nothing to remove"))?;
    // The body as the last feature that built it left it: anything after that changed none of its
    // geometry.
    let at_last = s.model.result(last).and_then(|r| r.state.body(&name).cloned()).ok_or_else(|| bad(CMD, format!("{name} is not built")))?;
    let frozen = freeze_exact(s, &at_last)?;
    let looks: Vec<LookPieces> = s.doc.face_look_pieces(&at_last);
    // The other bodies as they are, each measured only if a trial gives back a different body
    // for it ([`trial`]): measuring every body of a large design was most of the command's time.
    let others: BTreeMap<String, (&ModelBody, u64)> =
        state.bodies.iter().filter(|b| b.name != name).map(|b| (b.name.clone(), (b, s.doc.model_body_component(b)))).collect();
    let want = (shape(&before)?, s.doc.model_body_component(&before));
    // The earliest start that keeps every other body as it is wins; a start later keeps more of
    // this body's history.
    let mut refusal = None;
    let mut chosen = None;
    for start in 0..removable.len().min(MAX_TRIALS) {
        let mut best: Option<Trial> = None;
        // With the sketches only the removed features used, then (when that breaks something)
        // without removing them.
        for take_sketches in [true, false] {
            match trial(s, &name, &removable[start..], take_sketches, in_place_import, &frozen, &looks, &others, want) {
                Ok(t) => {
                    let fewer = best.as_ref().is_none_or(|b| t.broken.len() < b.broken.len());
                    let clean = t.broken.is_empty();
                    if fewer {
                        best = Some(t);
                    }
                    if clean {
                        break;
                    }
                }
                Err(e) => {
                    refusal.get_or_insert(e);
                    break;
                }
            }
        }
        if let Some(t) = best {
            chosen = Some(t);
            break;
        }
    }
    let Some(t) = chosen else {
        return Err(refusal.unwrap_or_else(|| bad(CMD, "the history could not be removed")));
    };
    let removed: Vec<String> = t.removed.iter().map(feature_name).collect();
    let kept: Vec<String> = built.iter().filter(|id| !t.removed.contains(id) && **id != t.base).map(feature_name).collect();
    let base_name = t.doc.feature(t.base).map(|f| f.name.clone()).unwrap_or_default();
    let remove = t.remove.and_then(|id| t.doc.feature(id)).map(|f| f.name.clone());
    let after = t.model.state().body(&name).map(shape).transpose()?.ok_or_else(|| bad(CMD, format!("{name} is not built")))?;
    let broken = t.broken.iter().map(|(feature, error)| RemoveHistoryBroken { feature: feature.clone(), error: error.clone() }).collect();
    let base = t.base;
    // The trial already evaluated exactly this design: keep its model, so the refresh below
    // finds every result in it and rebuilds nothing (it still walks the timeline to check them,
    // as after a timeline reorder).
    s.model = t.model;
    s.set_doc(t.doc);
    s.selection.clear();
    s.refresh();
    let reply = RemoveHistoryResult {
        feature: base,
        name: base_name,
        removed,
        kept,
        remove,
        faces: after.faces,
        edges: after.edges,
        vertices: after.vertices,
        volume_before: want.0.volume,
        volume_after: after.volume,
        broken,
        notes: t.notes.clone(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// Remove the features `removable` (with the sketches only they use, when `take_sketches`) and
/// put the base feature where the last of them was. Refused when another body, or this one,
/// would not come out as it is.
fn trial(
    s: &Session,
    name: &str,
    removable: &[u64],
    take_sketches: bool,
    in_place_import: Option<u64>,
    frozen: &Frozen,
    looks: &[LookPieces],
    others: &BTreeMap<String, (&ModelBody, u64)>,
    want: (Shape, u64),
) -> Result<Trial> {
    let mut doc = (*s.doc).clone();
    let in_place = in_place_import.filter(|id| removable.first() == Some(id));
    let mut gone: BTreeSet<u64> = removable.iter().copied().collect();
    if let Some(orig_id) = in_place {
        gone.remove(&orig_id);
    }
    if take_sketches {
        let sketches: Vec<u64> = doc
            .features
            .iter()
            .filter(|f| matches!(f.kind, FeatureKind::Sketch { .. }) && !gone.contains(&f.id))
            .filter(|sketch| {
                let users: Vec<u64> = doc.features.iter().filter(|f| f.kind.input_sketches().contains(&sketch.id)).map(|f| f.id).collect();
                !users.is_empty() && users.iter().all(|u| gone.contains(u))
            })
            .map(|f| f.id)
            .collect();
        gone.extend(sketches);
    }
    let last = removable.last().copied().ok_or_else(|| bad(CMD, "nothing to remove"))?;
    let (step, records) = match &frozen.payload {
        FrozenPayload::Records(r) => (std::sync::Arc::from(""), Some(r.clone())),
        FrozenPayload::Step(st) => (st.clone(), None),
    };
    let taken = |doc: &Document, n: &str| doc.features.iter().any(|f| f.name == n);
    // The name itself while it is free, else the first numbered one that is.
    let free = |doc: &Document, n: String| if taken(doc, &n) { solidcraft_doc::copy_name(&n, |c| taken(doc, c)) } else { n };
    let (base, remove) = if let Some(orig_id) = in_place {
        let f = doc.feature_mut(orig_id).ok_or_else(|| bad(CMD, format!("import feature {orig_id} is gone")))?;
        let file = match &f.kind {
            FeatureKind::Import { file, .. } => file.clone(),
            _ => name.to_string(),
        };
        f.closed_surface_models = records.is_none();
        f.main_shapes_only = records.is_none();
        f.construction_left_out = records.is_none();
        f.kind = FeatureKind::Import { file, step, components: Vec::new(), skip: Vec::new(), records, body_index: None };
        f.body_names = vec![name.to_string()];
        f.requested_body_names.clear();
        (orig_id, None)
    } else {
        // The body's creator stays: its body goes just before the base brings the frozen one in.
        let creator = s.model.state().body(name).map(|b| b.feature);
        let needs_remove = creator.is_some_and(|c| !gone.contains(&c));
        let base_name = free(&doc, format!("{name} Base"));
        let base = doc.add_feature(
            FeatureKind::Import { file: name.to_string(), step, components: Vec::new(), skip: Vec::new(), records, body_index: None },
            Some(&base_name),
        )?;
        if let Some(f) = doc.feature_mut(base) {
            f.component = frozen.component;
            f.body_names = vec![name.to_string()];
        }
        let remove = if needs_remove {
            let remove_name = free(&doc, format!("Remove {name}"));
            let id =
                doc.add_feature(FeatureKind::Remove { bodies: vec![BodyName(name.to_string())], body_features: Vec::new() }, Some(&remove_name))?;
            if let Some(f) = doc.feature_mut(id) {
                f.component = frozen.component;
            }
            Some(id)
        } else {
            None
        };
        // Both were added at the end: they go right after the last feature removed, the Remove first.
        let added: Vec<_> = doc.features.iter().filter(|f| f.id == base || Some(f.id) == remove).cloned().collect();
        doc.features.retain(|f| f.id != base && Some(f.id) != remove);
        let at = doc.feature_index(last).map_or(doc.features.len(), |i| i + 1);
        let mut added = added;
        added.sort_by_key(|f| f.id != remove.unwrap_or(u64::MAX));
        for (k, f) in added.into_iter().enumerate() {
            doc.features.insert(at + k, f);
        }
        (base, remove)
    };
    // The body's face names, each to the base feature's face it became; a name another body's
    // face also has is left alone.
    // Only this body's names are looked for: the other bodies' names are read, never copied.
    let own: BTreeSet<&str> = frozen.names.iter().map(String::as_str).filter(|n| !n.is_empty()).collect();
    // The other bodies' names are slow to work out on a large design (a third of a second at 743
    // bodies, #33250), and only matter when the design names one of this body's faces: they are
    // read only then. Whether it does is asked of the renaming itself, with every name of the body
    // moved, over the whole design (every string it holds, more than the renaming and rebinding
    // below reach), so any spelling it reads counts, an older design's included.
    let every: BTreeMap<String, Option<String>> = own.iter().map(|n| ((*n).to_owned(), Some(format!("F{base}:face:0")))).collect();
    // The features that go are left out: their own picks of the body's faces are deleted with them.
    let used = serde_json::to_value(&*s.doc).map_or(true, |mut v| {
        if let Some(Value::Array(features)) = v.get_mut("features") {
            features.retain(|f| f.get("id").and_then(Value::as_u64).is_none_or(|id| !gone.contains(&id)));
        }
        names_any(&v, &every)
    });
    let state_now = s.model.state();
    let mut other_names: BTreeSet<&str> = BTreeSet::new();
    let other_faces: Vec<_> = if used {
        state_now.bodies.iter().filter(|b| b.name != name && !b.body.is_mesh()).map(solidcraft_doc::naming::face_names).collect()
    } else {
        Vec::new()
    };
    for faces in &other_faces {
        other_names.extend(faces.iter().filter_map(|n| own.get(n.as_str()).copied()));
    }
    let mut map: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (k, old) in frozen.names.iter().enumerate() {
        if old.is_empty() || other_names.contains(old.as_str()) {
            continue;
        }
        let new = frozen.faces.get(k).copied().flatten().map(|i| format!("F{base}:face:{i}"));
        map.entry(old.clone()).and_modify(|previous| *previous = None).or_insert(new);
    }
    let map: BTreeMap<String, Option<String>> = map.into_iter().filter(|(_, new)| new.is_some()).collect();
    // The attachments that name the body's faces by what made them (a sketch on a face, a face's
    // appearance, a print face) move to the base feature's faces, measured on the design built
    // with the removed features left out (suppressed), and keep their sketches where they were.
    let renamed: BTreeMap<String, String> = map.iter().filter_map(|(old, new)| Some((old.clone(), new.clone()?))).collect();
    let mut first = doc.clone();
    for f in first.features.iter_mut().filter(|f| gone.contains(&f.id)) {
        f.suppressed = true;
    }
    // Evaluated only when an attachment on the body's faces is moved: most bodies have none,
    // and the evaluation walks the whole timeline.
    let probe = std::cell::OnceCell::new();
    let evaluate_probe = || {
        let mut m = s.model.clone();
        m.evaluate(&first);
        m
    };
    let probe_state = || probe.get_or_init(evaluate_probe).state();
    let mut notes = doc.rebind_frozen_faces_with(&s.doc, name, base, &renamed, &s.model.state(), solidcraft_doc::After::Later(&probe_state));
    let rename = |text: &str| renamed_text(text, &map);
    // Features before the base still find the faces the features kept before them made.
    let at = doc.feature_index(base).unwrap_or(usize::MAX);
    let later: BTreeSet<u64> = doc.features.iter().skip(at.saturating_add(1)).map(|f| f.id).collect();
    for f in doc.features.iter_mut().filter(|f| later.contains(&f.id) && !gone.contains(&f.id)) {
        moved(f, &rename)?;
    }
    for joint in &mut doc.assembly.joints {
        moved(joint, &rename)?;
    }
    for origin in &mut doc.assembly.origins {
        moved(origin, &rename)?;
    }
    for face in doc.appearances.faces.iter_mut().filter(|face| face.body == name) {
        if let Some(new) = face.name.as_deref().and_then(rename) {
            face.name = Some(new);
        }
    }
    looks_on_base(&mut doc, base, frozen, looks)?;
    let mut removed = Vec::new();
    for id in gone.iter().copied().collect::<Vec<_>>() {
        if doc.feature(id).is_some() {
            removed.extend(doc.delete_feature(id)?);
        }
    }
    let mut model = probe.into_inner().unwrap_or_else(|| s.model.clone());
    model.evaluate(&doc);
    // A Remove feature kept from before that took away bodies only the removed features made (a
    // piece a removed cut split off, whose history was removed before) now finds none of them:
    // it goes with them, or keeps only the bodies still there, rather than failing from then on.
    if fold_moot_removes(s, &mut doc, &model, remove, &mut removed)? {
        model.evaluate(&doc);
    }
    if let Some(error) = model.result(base).and_then(|r| r.error.clone()) {
        return Err(bad(CMD, format!("the base feature fails: {error}")));
    }
    let after = model.state();
    let mut names: Vec<&str> = after.bodies.iter().map(|b| b.name.as_str()).filter(|n| *n != name).collect();
    names.sort_unstable();
    let mut expected: Vec<&str> = others.keys().map(String::as_str).collect();
    expected.sort_unstable();
    if names != expected {
        return Err(bad(CMD, format!("removing the history of {name} would change which other bodies the design has")));
    }
    for b in after.bodies.iter().filter(|b| b.name != name) {
        let Some((was, component)) = others.get(&b.name) else { continue };
        if !unchanged(was, b)? || doc.model_body_component(b) != *component {
            return Err(bad(CMD, format!("{} is built from {name}'s history, so it would change", b.name)));
        }
    }
    let body = after.body(name).ok_or_else(|| bad(CMD, format!("{name} would not be built")))?;
    let got = shape(body)?;
    if !same_shape(want.0, got) {
        return Err(bad(
            CMD,
            format!(
                "{name}'s B-rep does not come back the same (faces {} → {}, edges {} → {}, vertices {} → {}, volume {} → {})",
                want.0.faces, got.faces, want.0.edges, got.edges, want.0.vertices, got.vertices, want.0.volume, got.volume
            ),
        ));
    }
    if doc.model_body_component(body) != want.1 {
        return Err(bad(CMD, format!("{name} would move to another component")));
    }
    if let Some(was) = s.model.state().body(name) {
        notes.extend(lost_looks((&s.doc, was), (&doc, body)));
    }
    let broken = super::edit::newly_broken_in_history(&s.doc, &s.model, &doc, &model);
    Ok(Trial { doc, model, base, remove, removed, broken, notes })
}

/// Put each face appearance of the body on every face of the base feature that shows it (`looks`, in
/// the order of the design's face appearances): one appearance for each piece of a face that was
/// cut after it was painted. The pieces take the place of the appearance they come from, so a later
/// one still wins over an earlier one. One that no face shows, or whose faces the base feature does
/// not tell apart, stays as the renaming left it.
fn looks_on_base(doc: &mut Document, base: u64, frozen: &Frozen, looks: &[LookPieces]) -> Result<()> {
    let held = doc.appearances.faces.len();
    let mut faces = Vec::with_capacity(held);
    for (k, face) in std::mem::take(&mut doc.appearances.faces).into_iter().enumerate() {
        let pieces = looks.get(k).map_or(&[][..], Vec::as_slice);
        let on_base = |&(index, point): &(usize, Vec3)| {
            let index = frozen.faces.get(index).copied().flatten()?;
            Some(FaceLook { point, name: Some(format!("F{base}:face:{index}")), ..face.clone() })
        };
        let moved: Vec<FaceLook> = pieces.iter().filter_map(on_base).collect();
        if moved.is_empty() {
            faces.push(face);
        } else {
            faces.extend(moved);
        }
    }
    let more = faces.len() > held;
    doc.appearances.faces = faces;
    // Only a design this adds to is held to the limit of the other appearance commands.
    if more {
        doc.appearances.check_budget().map_err(|e| bad(CMD, e.to_string()))?;
    }
    Ok(())
}

/// What to say when faces painted on a body `before` are no longer found on it `after`.
pub(super) fn lost_looks(before: (&Document, &solidcraft_doc::ModelBody), after: (&Document, &solidcraft_doc::ModelBody)) -> Option<String> {
    match before.0.painted_faces_found(before.1).saturating_sub(after.0.painted_faces_found(after.1)) {
        0 => None,
        1 => Some("the appearance of one face could not be kept".into()),
        lost => Some(format!("the appearance of {lost} faces could not be kept")),
    }
}

/// Fold into the removal each Remove feature of the design before (`s`) that worked there and
/// fails in `doc` (evaluated as `model`) because bodies it takes away are no longer built before
/// it, or that opening the design added and that has lost some of those bodies without failing:
/// one whose bodies are all gone is deleted (named in `removed`), one with some left keeps only
/// those. `added` is the Remove feature this removal put in, never folded. Whether anything
/// changed, so `doc` is evaluated again.
fn fold_moot_removes(s: &Session, doc: &mut Document, model: &Model, added: Option<u64>, removed: &mut Vec<u64>) -> Result<bool> {
    let mut deleted = Vec::new();
    let mut trimmed: Vec<(u64, Vec<BodyName>, Vec<solidcraft_doc::FeatureId>)> = Vec::new();
    for (i, f) in doc.features.iter().enumerate() {
        let FeatureKind::Remove { bodies, body_features } = &f.kind else { continue };
        let worked = s.model.result(f.id).is_some_and(|r| r.error.is_none());
        let lost = || {
            let (was, now) = (s.model.state_before(f.id), model.state_before(f.id));
            bodies.iter().any(|b| was.body(&b.0).is_some() && now.body(&b.0).is_none())
        };
        let fails = model.result(f.id).is_some_and(|r| r.error.is_some()) || f.added_by_open.is_some() && lost();
        if Some(f.id) == added || !worked || !fails {
            continue;
        }
        // The bodies there just before it, in the design as it is now: none before the first feature.
        let left: Vec<BodyName> = match i.checked_sub(1).and_then(|k| doc.features.get(k)) {
            None => Vec::new(),
            Some(previous) => {
                let Some(before) = model.result(previous.id).map(|r| r.state.clone()) else { continue };
                bodies.iter().filter(|b| before.body(&b.0).is_some()).cloned().collect()
            }
        };
        if left.len() == bodies.len() {
            continue;
        }
        if left.is_empty() && body_features.is_empty() {
            deleted.push(f.id);
        } else {
            trimmed.push((f.id, left, body_features.clone()));
        }
    }
    let changed = !deleted.is_empty() || !trimmed.is_empty();
    for (id, left, body_features) in trimmed {
        if let Some(f) = doc.feature_mut(id) {
            f.kind = FeatureKind::Remove { bodies: left, body_features };
        }
    }
    for id in deleted {
        if doc.feature(id).is_some() {
            removed.extend(doc.delete_feature(id)?);
        }
    }
    Ok(changed)
}
