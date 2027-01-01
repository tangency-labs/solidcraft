//! `batch` with `report: true` (#24213): what the steps changed, as a structured before/after diff.
//!
//! The design is read twice through the same control methods the tools use: once before the first
//! step and once after the last, and for `dry_run: true` before the rollback, so the report
//! describes the simulated design. A [`Snapshot`] holds
//!
//! - every body as `inspect.measure` gives it (volume, mass, area, centre of mass, bounding box,
//!   face count; one parallel measure of all bodies), tied to the feature that made it by
//!   `document.inspect`;
//! - every feature's error (`document.inspect` with `timeline: "summary"`);
//! - the joints the solve reports as conflicting or failing (`joint.list`, read-only).
//!
//! [`diff`] sets two snapshots side by side:
//!
//! - bodies added, removed and renamed. A body that vanished and one that appeared under another
//!   name are one rename when the same feature made both (`via: "feature"`; the rename commands
//!   keep the feature), else when nothing but the name differs (`via: "geometry"`: same volume,
//!   mass, area, centre, box and face count). Only a one-to-one match counts, never a guess among
//!   several;
//! - bodies present in both whose figures moved: volume, mass, area, centre of mass, bounding box
//!   and face count, each as `{before, after, delta}`, and the inertia tensor as `{before, after}`:
//!   holes moved apart symmetrically change no other figure;
//! - features that are in error now and were not before (or did not exist), and joints that
//!   conflict or fail now and did not before, each with the reason.
//!
//! Tolerance: two volumes, masses or areas are equal when they differ by at most
//! `max(1e-9 * the larger, 1e-9)`; two lengths (centre of mass, box corners) when they differ by at
//! most `max(1e-9 * the largest coordinate of the body before and after, 1e-9)` mm.
//!
//! Turned or mirrored: a mirror or a turn keeps a body's volume, area and face count, so those alone
//! miss it. The inertia tensor about the centre of mass (world axes, `component.properties` of the
//! root, per body) tells it from material moved inside the body: a mirror or a turn keeps the
//! tensor's invariants (trace, sum of the principal 2 x 2 minors, determinant) within a relative
//! 1e-6 (a mesh body's tensor comes from its triangles) and changes the tensor itself or the centre of mass
//! measured from the middle of the bounding box (the tensor by at least 1e-4 of its trace; the
//! centre only when the box keeps its sizes and the centre's offset keeps its components' sizes,
//! as a turn or mirror of the box onto itself does). Material moved inside a body (a hole that a
//! parameter shifts) is not flagged unless it happens to look like a turn or mirror of the box; a
//! plain move changes neither. A mirrored curved body may tessellate differently, so its
//! invariants can differ by more than the tolerance and a flip be missed, never falsely flagged. The flag is
//! `turned_or_mirrored: true`: second moments cannot tell a mirror from a turn, and a body that is
//! symmetric under the turn or mirror (a box mirrored about its own middle) is not caught, as it
//! has not changed. A body is checked only when its name is unique in `component.properties` (a
//! placed copy is not: it is left unflagged); when that command fails the flag is left out and
//! `unavailable` says so.
//!
//! Placed copies of a component share the feature ids of the bodies they show, so the feature pass of
//! the rename match can pair a copy with the wrong body of the same feature; `via: "geometry"` may
//! be a body deleted and an identical one created under another name.
//!
//! The control methods cannot tell which bodies the steps touched (no geometry identity crosses
//! them), so each snapshot measures every body, once, on all cores (`inspect.measure` and
//! `component.properties`); `report` costs two of those, unless `document.inspect`'s `revision` is
//! the same after the batch, when the second pass is skipped and the first one reused.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::backend::Backend;

/// The relative tolerance of every comparison and its absolute floor (mm³, g, mm² or mm), the
/// same as a step's `delta` uses (see the module docs).
pub(crate) use solidcraft_engine::step_delta::{ABS_TOL, REL_TOL};

/// Relative tolerance on the inertia invariants and on the tensor's own entries (a mesh body's
/// tensor comes from its triangles; a B-rep body's is integrated on its exact surfaces).
const TENSOR_TOL: f64 = 1e-6;
/// How far an entry of the tensor must move, as a share of the trace, to count as turned or mirrored.
const MOVED_TOL: f64 = 1e-4;

type Xyz = [f64; 3];
type Tensor = [[f64; 3]; 3];

/// One body as measured.
#[derive(Clone, Debug)]
struct Body {
    name: String,
    /// The feature that made it, by id.
    feature: Option<u64>,
    closed: bool,
    volume: Option<f64>,
    mass_g: Option<f64>,
    area: Option<f64>,
    com: Option<Xyz>,
    bbox: Option<(Xyz, Xyz)>,
    faces: Option<u64>,
    /// Its inertia about its centre of mass in world axes (g·mm²), when `component.properties`
    /// gave one under a name no other placement shares.
    inertia: Option<Tensor>,
}

/// One feature of the timeline.
#[derive(Clone, Debug)]
struct Feature {
    name: String,
    kind: String,
    error: Option<String>,
}

/// A joint the solve reports: `kind` is `conflict` or `error`.
#[derive(Clone, Debug)]
struct JointProblem {
    kind: &'static str,
    joint: u64,
    name: String,
    why: String,
}

/// The design as `report` compares it. A part that could not be read is `None`, with its reason
/// in `notes`, and is left out of the diff rather than guessed.
#[derive(Clone)]
pub(crate) struct Snapshot {
    bodies: Option<Vec<Body>>,
    features: Option<BTreeMap<u64, Feature>>,
    joints: Option<Vec<JointProblem>>,
    /// How many times the design had changed (`document.inspect`); equal revisions are one design.
    revision: Option<u64>,
    notes: Vec<String>,
}

/// An error that says no later call can work either: no app, the app is busy or refused to run it.
fn gone(error: &str) -> bool {
    error.starts_with(crate::backend::NOT_RUNNING)
        || error.starts_with(crate::backend::STILL_RUNNING)
        || error.contains(crate::backend::REFUSED_UNRUN)
}

fn call(b: &mut dyn Backend, command: &str, params: Value) -> Result<Value, String> {
    b.call("engine.execute", json!({"command": command, "params": params}))
}

fn xyz(v: &Value) -> Option<Xyz> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

/// The feature that made each body, by body name, from `document.inspect`.
fn body_features(d: &Value) -> BTreeMap<String, u64> {
    d["bodies"].as_array().into_iter().flatten().filter_map(|b| Some((b["name"].as_str()?.to_string(), b["feature"].as_u64()?))).collect()
}

fn features_of(d: &Value) -> BTreeMap<u64, Feature> {
    d["timeline"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some((
                f["id"].as_u64()?,
                Feature {
                    name: f["name"].as_str().unwrap_or_default().to_string(),
                    kind: f["type"].as_str().unwrap_or_default().to_string(),
                    error: f["error"].as_str().map(str::to_string),
                },
            ))
        })
        .collect()
}

fn bodies_of(m: &Value, feature_of: &BTreeMap<String, u64>) -> Vec<Body> {
    m["bodies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let name = b["name"].as_str()?.to_string();
            Some(Body {
                feature: feature_of.get(&name).copied(),
                closed: b["closed"].as_bool().unwrap_or(false),
                volume: b["volume_mm3"].as_f64(),
                mass_g: b["mass_g"].as_f64(),
                area: b["area_mm2"].as_f64(),
                com: xyz(&b["center_of_mass"]),
                bbox: xyz(&b["bbox"]["min"]).zip(xyz(&b["bbox"]["max"])),
                faces: b["faces"].as_u64(),
                inertia: None,
                name,
            })
        })
        .collect()
}

fn tensor(v: &Value) -> Option<Tensor> {
    let rows = v.as_array().filter(|r| r.len() == 3)?;
    let mut t = [[0.0; 3]; 3];
    for (slot, row) in t.iter_mut().zip(rows) {
        *slot = xyz(row)?;
    }
    Some(t)
}

/// The inertia of each body of `component.properties` whose name is that of one placement only
/// (a name shared by several placements cannot be tied to a body of `inspect.measure`).
fn inertias_of(p: &Value) -> BTreeMap<String, Tensor> {
    let rows = p["bodies"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for name in rows.iter().filter_map(|b| b["name"].as_str()) {
        *count.entry(name).or_default() += 1;
    }
    rows.iter()
        .filter_map(|b| {
            let name = b["name"].as_str().filter(|n| count.get(n) == Some(&1))?;
            Some((name.to_string(), tensor(&b["inertia_g_mm2"])?))
        })
        .collect()
}

fn joint_problems(j: &Value) -> Vec<JointProblem> {
    let mut out = Vec::new();
    for (kind, key) in [("conflict", "conflicts"), ("error", "errors")] {
        for p in j[key].as_array().into_iter().flatten() {
            out.push(JointProblem {
                kind,
                joint: p["joint"].as_u64().unwrap_or(0),
                name: p["name"].as_str().unwrap_or_default().to_string(),
                why: p["why"].as_str().unwrap_or_default().to_string(),
            });
        }
    }
    out
}

impl Snapshot {
    /// Read the design as it is now. Read-only: nothing in the design changes.
    pub(crate) fn take(b: &mut dyn Backend) -> Snapshot {
        Self::read(b, None)
    }

    /// Read the design after the batch. When its revision is the one `before` was read at, nothing
    /// changed and `before` is the answer: the measures are not run again.
    pub(crate) fn take_after(b: &mut dyn Backend, before: &Snapshot) -> Snapshot {
        Self::read(b, Some(before))
    }

    fn read(b: &mut dyn Backend, before: Option<&Snapshot>) -> Snapshot {
        let mut notes = Vec::new();
        let listed = b.call("document.inspect", json!({"measure": false, "timeline": "summary", "bodies": true}));
        // No app, a busy one or a refusal: the calls that follow would fail the same way.
        if let Err(e) = &listed
            && gone(e)
        {
            notes.push(format!("the design could not be read ({e})"));
            return Snapshot { bodies: None, features: None, joints: None, revision: None, notes };
        }
        let revision = listed.as_ref().ok().and_then(|d| d["revision"].as_u64());
        if let (Some(prior), Some(now)) = (before, revision)
            && prior.revision == Some(now)
        {
            return prior.clone();
        }
        let (features, feature_of) = match &listed {
            Ok(d) => (Some(features_of(d)), body_features(d)),
            Err(e) => {
                notes.push(format!("features: not read ({e})"));
                (None, BTreeMap::new())
            }
        };
        let mut bodies = match call(b, "inspect.measure", json!({})) {
            Ok(m) => Some(bodies_of(&m, &feature_of)),
            Err(e) => {
                notes.push(format!("bodies: not measured ({e})"));
                None
            }
        };
        let joints = match call(b, "joint.list", json!({"quiet": true})) {
            Ok(j) => Some(joint_problems(&j)),
            Err(e) => {
                notes.push(format!("joints: not read ({e})"));
                None
            }
        };
        if let Some(list) = bodies.as_mut() {
            match call(b, "component.properties", json!({"component": "root"})) {
                Ok(p) if p["bodies"].is_array() => {
                    let inertia = inertias_of(&p);
                    for body in list {
                        body.inertia = inertia.get(&body.name).copied();
                    }
                }
                Ok(_) => notes.push("turned_or_mirrored: not checked (component.properties listed no bodies)".into()),
                Err(e) => notes.push(format!("turned_or_mirrored: not checked (component.properties: {e})")),
            }
        }
        Snapshot { bodies, features, joints, revision, notes }
    }
}

/// Whether `a` and `b` are equal within the tolerance, `scale` being the magnitude it is relative to.
fn same(a: f64, b: f64, scale: f64) -> bool {
    (a - b).abs() <= (REL_TOL * scale).max(ABS_TOL)
}

/// The largest coordinate of either body's box and centre, mm: what the length tolerance is relative to.
fn length_scale(a: &Body, b: &Body) -> f64 {
    let mut scale = 0.0f64;
    for body in [a, b] {
        for v in body.bbox.iter().flat_map(|(lo, hi)| [*lo, *hi]).chain(body.com) {
            for x in v {
                scale = scale.max(x.abs());
            }
        }
    }
    scale
}

/// `{before, after, delta}` of a figure that moved; `None` when it did not.
fn scalar(before: Option<f64>, after: Option<f64>) -> Option<Value> {
    match (before, after) {
        (None, None) => None,
        (Some(x), Some(y)) if same(x, y, x.abs().max(y.abs())) => None,
        _ => {
            let delta = before.zip(after).map(|(x, y)| y - x);
            Some(json!({"before": before, "after": after, "delta": delta}))
        }
    }
}

/// A point that moved, with the distance it moved; `None` when it did not.
fn point(before: Option<Xyz>, after: Option<Xyz>, scale: f64) -> Option<Value> {
    match (before, after) {
        (None, None) => None,
        (Some(p), Some(q)) if (0..3).all(|i| same(p[i], q[i], scale)) => None,
        _ => {
            let delta = before.zip(after).map(|(p, q)| [q[0] - p[0], q[1] - p[1], q[2] - p[2]]);
            let distance = delta.map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
            Some(json!({"before": before, "after": after, "delta": delta, "distance_mm": distance}))
        }
    }
}

/// A bounding box that changed; `None` when it did not.
fn boxes(before: Option<(Xyz, Xyz)>, after: Option<(Xyz, Xyz)>, scale: f64) -> Option<Value> {
    match (before, after) {
        (None, None) => None,
        (Some((a_lo, a_hi)), Some((b_lo, b_hi))) if (0..3).all(|i| same(a_lo[i], b_lo[i], scale) && same(a_hi[i], b_hi[i], scale)) => None,
        _ => {
            let side = |b: Option<(Xyz, Xyz)>| b.map(|(min, max)| json!({"min": min, "max": max}));
            Some(json!({"before": side(before), "after": side(after)}))
        }
    }
}

/// The centre of mass measured from the middle of the bounding box: unchanged by a move, changed by
/// a mirror or a turn of a body that is not symmetric.
fn offset(b: &Body) -> Option<Xyz> {
    let (lo, hi) = b.bbox?;
    let c = b.com?;
    Some([0, 1, 2].map(|i| c[i] - (lo[i] + hi[i]) / 2.0))
}

/// The invariants of an inertia tensor under any rotation or mirror: its trace, the sum of its
/// principal 2 x 2 minors and its determinant.
fn invariants(t: &Tensor) -> [f64; 3] {
    let trace = t[0][0] + t[1][1] + t[2][2];
    let minors = t[0][0] * t[1][1] - t[0][1] * t[1][0] + t[0][0] * t[2][2] - t[0][2] * t[2][0] + t[1][1] * t[2][2] - t[1][2] * t[2][1];
    let det = t[0][0] * (t[1][1] * t[2][2] - t[1][2] * t[2][1]) - t[0][1] * (t[1][0] * t[2][2] - t[1][2] * t[2][0])
        + t[0][2] * (t[1][0] * t[2][1] - t[1][1] * t[2][0]);
    [trace, minors, det]
}

/// Volume, area and face count unchanged, the inertia invariants kept, and the tensor or the centre
/// of mass seen from the box's middle changed: the body was turned or mirrored. Material moved
/// inside the body changes the invariants and is not flagged; a plain move changes neither.
fn turned_or_mirrored(a: &Body, b: &Body, scale: f64) -> bool {
    let kept = |x: Option<f64>, y: Option<f64>| matches!((x, y), (Some(x), Some(y)) if same(x, y, x.abs().max(y.abs())));
    if a.faces.is_none() || a.faces != b.faces || !kept(a.volume, b.volume) || !kept(a.area, b.area) {
        return false;
    }
    let (Some(p), Some(q)) = (a.inertia, b.inertia) else { return false };
    let (ia, ib) = (invariants(&p), invariants(&q));
    if !ia.iter().zip(&ib).all(|(x, y)| (x - y).abs() <= TENSOR_TOL * x.abs().max(y.abs())) {
        return false;
    }
    let trace = ia[0].abs().max(ib[0].abs());
    // The tensor must move clearly: a hole shifted by a fraction of a millimetre moves it by far less.
    let tensor_moved = (0..3).any(|i| (0..3).any(|j| (p[i][j] - q[i][j]).abs() >= MOVED_TOL * trace));
    // The centre of mass seen from the box's middle counts only when it is what a turn or a mirror
    // of the box onto itself does: the box keeps its sizes and the offset keeps its components'
    // sizes, in another order or with other signs.
    let offset_moved = match (offset(a), offset(b), a.bbox, b.bbox) {
        (Some(u), Some(v), Some(boxa), Some(boxb)) => {
            let sorted = |v: [f64; 3]| {
                let mut v = v;
                v.sort_by(f64::total_cmp);
                v
            };
            let (sa, sb) = (sorted([0, 1, 2].map(|i| boxa.1[i] - boxa.0[i])), sorted([0, 1, 2].map(|i| boxb.1[i] - boxb.0[i])));
            let (oa, ob) = (sorted(u.map(f64::abs)), sorted(v.map(f64::abs)));
            (0..3).all(|i| same(sa[i], sb[i], scale) && same(oa[i], ob[i], scale)) && (0..3).any(|i| !same(u[i], v[i], scale))
        }
        _ => false,
    };
    tensor_moved || offset_moved
}

/// The inertia tensor before and after when an entry moved by more than [`TENSOR_TOL`] of the
/// trace; nothing when either is not known.
fn tensors(a: Option<Tensor>, b: Option<Tensor>) -> Option<Value> {
    let (p, q) = (a?, b?);
    let trace = |t: &Tensor| (t[0][0] + t[1][1] + t[2][2]).abs();
    let limit = (TENSOR_TOL * trace(&p).max(trace(&q))).max(ABS_TOL);
    (0..3).any(|i| (0..3).any(|j| (p[i][j] - q[i][j]).abs() > limit)).then(|| json!({"before": p, "after": q}))
}

fn put(out: &mut Map<String, Value>, key: &str, v: Option<Value>) {
    if let Some(v) = v {
        out.insert(key.to_string(), v);
    }
}

/// What differs between a body before and after; empty when nothing does.
fn changes(a: &Body, b: &Body) -> Map<String, Value> {
    let scale = length_scale(a, b);
    let mut out = Map::new();
    if a.closed != b.closed {
        out.insert("closed".into(), json!({"before": a.closed, "after": b.closed}));
    }
    put(&mut out, "volume_mm3", scalar(a.volume, b.volume));
    put(&mut out, "mass_g", scalar(a.mass_g, b.mass_g));
    put(&mut out, "area_mm2", scalar(a.area, b.area));
    put(&mut out, "center_of_mass", point(a.com, b.com, scale));
    put(&mut out, "bbox", boxes(a.bbox, b.bbox, scale));
    put(&mut out, "inertia_g_mm2", tensors(a.inertia, b.inertia));
    if a.faces != b.faces {
        out.insert("faces".into(), json!({"before": a.faces, "after": b.faces}));
    }
    if turned_or_mirrored(a, b, scale) {
        out.insert("turned_or_mirrored".into(), json!(true));
    }
    out
}

/// A body that was added or removed, in short.
fn brief(b: &Body) -> Value {
    json!({"name": b.name, "closed": b.closed, "volume_mm3": b.volume, "mass_g": b.mass_g, "center_of_mass": b.com})
}

/// Nothing but the name differs: there is something to compare and it is all equal.
fn identical(a: &Body, b: &Body) -> bool {
    (a.volume.is_some() || a.bbox.is_some()) && changes(a, b).is_empty()
}

fn linked(pass: &str, removed: &Body, added: &Body) -> bool {
    match pass {
        _ if removed.name == added.name => false,
        "feature" => removed.feature.is_some() && removed.feature == added.feature,
        _ => identical(removed, added),
    }
}

struct Rename<'a> {
    from: &'a Body,
    to: &'a Body,
    via: &'static str,
}

/// Pair a vanished body with an appeared one when the match is one-to-one: first by the feature
/// that made them, then by identical figures.
fn match_renames<'a>(removed: &[&'a Body], added: &[&'a Body]) -> Vec<Rename<'a>> {
    let mut out = Vec::new();
    let mut used_removed = vec![false; removed.len()];
    let mut used_added = vec![false; added.len()];
    for pass in ["feature", "geometry"] {
        for (i, r) in removed.iter().enumerate() {
            if used_removed[i] {
                continue;
            }
            let mut candidates = added.iter().enumerate().filter(|(j, a)| !used_added[*j] && linked(pass, r, a));
            let (Some((j, _)), None) = (candidates.next(), candidates.next()) else { continue };
            let back = removed.iter().enumerate().filter(|(k, x)| !used_removed[*k] && linked(pass, x, added[j])).count();
            if back != 1 {
                continue;
            }
            used_removed[i] = true;
            used_added[j] = true;
            out.push(Rename { from: r, to: added[j], via: if pass == "feature" { "feature" } else { "geometry" } });
        }
    }
    out
}

/// The `bodies` section, and whether anything changed in it.
fn bodies_section(old: &[Body], new: &[Body]) -> (Value, bool) {
    let old_by: BTreeSet<&str> = old.iter().map(|b| b.name.as_str()).collect();
    let new_by: BTreeMap<&str, &Body> = new.iter().map(|b| (b.name.as_str(), b)).collect();
    // A name that another feature makes now is another body: one removed, one added.
    let replaced: BTreeSet<&str> = old
        .iter()
        .filter(|a| new_by.get(a.name.as_str()).is_some_and(|b| a.feature.is_some() && b.feature.is_some() && a.feature != b.feature))
        .map(|a| a.name.as_str())
        .collect();
    let removed: Vec<&Body> = old.iter().filter(|b| replaced.contains(b.name.as_str()) || !new_by.contains_key(b.name.as_str())).collect();
    let added: Vec<&Body> = new.iter().filter(|b| replaced.contains(b.name.as_str()) || !old_by.contains(b.name.as_str())).collect();
    let renames = match_renames(&removed, &added);
    let renamed_from: BTreeSet<&str> = renames.iter().map(|r| r.from.name.as_str()).collect();
    let renamed_to: BTreeSet<&str> = renames.iter().map(|r| r.to.name.as_str()).collect();
    let mut changed: Vec<Value> = Vec::new();
    for a in old.iter().filter(|a| !replaced.contains(a.name.as_str())) {
        if let Some(b) = new_by.get(a.name.as_str()) {
            let c = changes(a, b);
            if !c.is_empty() {
                let mut entry = Map::new();
                entry.insert("name".into(), json!(a.name));
                entry.extend(c);
                changed.push(Value::Object(entry));
            }
        }
    }
    for r in &renames {
        let c = changes(r.from, r.to);
        if !c.is_empty() {
            let mut entry = Map::new();
            entry.insert("name".into(), json!(r.to.name));
            entry.insert("renamed_from".into(), json!(r.from.name));
            entry.extend(c);
            changed.push(Value::Object(entry));
        }
    }
    let added_json: Vec<Value> = added.iter().filter(|b| !renamed_to.contains(b.name.as_str())).map(|b| brief(b)).collect();
    let removed_json: Vec<Value> = removed.iter().filter(|b| !renamed_from.contains(b.name.as_str())).map(|b| brief(b)).collect();
    let renamed_json: Vec<Value> = renames.iter().map(|r| json!({"from": r.from.name, "to": r.to.name, "via": r.via})).collect();
    let any = !(added.is_empty() && removed.is_empty() && changed.is_empty());
    let section = json!({
        "before": old.len(),
        "after": new.len(),
        "added": added_json,
        "removed": removed_json,
        "renamed": renamed_json,
        "changed": changed,
    });
    (section, any)
}

/// The features in error in `new` that were not in `old`, or were not there, each with its reason.
fn newly_in_error(old: &BTreeMap<u64, Feature>, new: &BTreeMap<u64, Feature>) -> Vec<Value> {
    let mut broken = Vec::new();
    for (id, f) in new {
        let Some(error) = &f.error else { continue };
        let was = old.get(id);
        if was.is_some_and(|w| w.error.is_some()) {
            continue;
        }
        broken.push(json!({"id": id, "name": f.name, "type": f.kind, "error": error, "new_feature": was.is_none()}));
    }
    broken
}

/// Every feature's error, read before and after a batch so that a batch whose steps all went
/// through still tells a feature it left failing (#24349). One `document.inspect` with the timeline
/// in summary and no body (nothing measured). `None` when the design could not be read: no
/// feature is then reported.
pub(crate) struct Failures(Option<BTreeMap<u64, Feature>>);

impl Failures {
    pub(crate) fn read(b: &mut dyn Backend) -> Failures {
        let listed = b.call("document.inspect", json!({"measure": false, "timeline": "summary", "bodies": false}));
        Failures(listed.ok().filter(|d| d["timeline"].is_array()).map(|d| features_of(&d)))
    }

    /// The features that fail in `after` and did not fail here, or were not here (`new_feature`):
    /// `[{id, name, type, error, new_feature}]`.
    pub(crate) fn newly_failing(&self, after: &Failures) -> Vec<Value> {
        match (&self.0, &after.0) {
            (Some(old), Some(new)) => newly_in_error(old, new),
            _ => Vec::new(),
        }
    }
}

/// The `features` section: those in error now that were not before, and those that no longer are.
fn features_section(old: &BTreeMap<u64, Feature>, new: &BTreeMap<u64, Feature>) -> (Value, bool) {
    let broken = newly_in_error(old, new);
    let fixed: Vec<Value> = old
        .iter()
        .filter(|(id, f)| f.error.is_some() && new.get(*id).is_some_and(|n| n.error.is_none()))
        .map(|(id, f)| json!({"id": id, "name": f.name, "type": f.kind}))
        .collect();
    // Still in error, but for another reason than before.
    let reason_changed: Vec<Value> = new
        .iter()
        .filter_map(|(id, f)| {
            let (was, now) = (old.get(id)?.error.as_ref()?, f.error.as_ref()?);
            (was != now).then(|| json!({"id": id, "name": f.name, "type": f.kind, "before": was, "after": now}))
        })
        .collect();
    let any = !(broken.is_empty() && fixed.is_empty() && reason_changed.is_empty());
    (json!({"newly_in_error": broken, "no_longer_in_error": fixed, "reason_changed": reason_changed}), any)
}

/// The `joints` section: the joints that conflict or fail now and did not before, and those that
/// still do for another reason.
fn joints_section(old: &[JointProblem], new: &[JointProblem]) -> (Value, bool) {
    let was: BTreeMap<(&str, u64), &str> = old.iter().map(|p| ((p.kind, p.joint), p.why.as_str())).collect();
    let newly: Vec<Value> = new
        .iter()
        .filter(|p| !was.contains_key(&(p.kind, p.joint)))
        .map(|p| json!({"kind": p.kind, "joint": p.joint, "name": p.name, "why": p.why}))
        .collect();
    let reason_changed: Vec<Value> = new
        .iter()
        .filter_map(|p| {
            let before = *was.get(&(p.kind, p.joint))?;
            (before != p.why).then(|| json!({"kind": p.kind, "joint": p.joint, "name": p.name, "before": before, "after": p.why}))
        })
        .collect();
    let now: BTreeSet<(&str, u64)> = new.iter().map(|p| (p.kind, p.joint)).collect();
    let resolved: Vec<Value> =
        old.iter().filter(|p| !now.contains(&(p.kind, p.joint))).map(|p| json!({"kind": p.kind, "joint": p.joint, "name": p.name})).collect();
    let any = !(newly.is_empty() && reason_changed.is_empty() && resolved.is_empty());
    (json!({"newly_in_error": newly, "no_longer_in_error": resolved, "reason_changed": reason_changed}), any)
}

/// The report: `before` set against `after`.
pub(crate) fn diff(before: &Snapshot, after: &Snapshot) -> Value {
    let mut report = Map::new();
    report.insert(
        "tolerance".into(),
        json!({
            "relative": REL_TOL,
            "absolute": ABS_TOL,
            "note": "volume, mass and area are equal when they differ by at most max(relative * the larger, absolute); \
                     lengths (centre of mass, box corners) by at most max(relative * the largest coordinate of the body \
                     before and after, absolute) mm",
        }),
    );
    let mut any = false;
    if let (Some(old), Some(new)) = (&before.bodies, &after.bodies) {
        let (section, changed) = bodies_section(old, new);
        any |= changed;
        report.insert("bodies".into(), section);
    }
    if let (Some(old), Some(new)) = (&before.features, &after.features) {
        let (section, changed) = features_section(old, new);
        any |= changed;
        report.insert("features".into(), section);
    }
    if let (Some(old), Some(new)) = (&before.joints, &after.joints) {
        let (section, changed) = joints_section(old, new);
        any |= changed;
        report.insert("joints".into(), section);
    }
    report.insert("changed".into(), json!(any));
    let mut notes: Vec<&String> = Vec::new();
    for n in before.notes.iter().chain(&after.notes) {
        if !notes.contains(&n) {
            notes.push(n);
        }
    }
    if !notes.is_empty() {
        report.insert("unavailable".into(), json!(notes));
    }
    Value::Object(report)
}

/// Add `report` to `reply` when the batch asked for one: the design now, against `before`.
pub(crate) fn attach(b: &mut dyn Backend, before: Option<&Snapshot>, reply: &mut Value) {
    let Some(before) = before else { return };
    let report = diff(before, &Snapshot::take_after(b, before));
    if !reply.is_object() {
        *reply = json!({"result": reply.take()});
    }
    if let Some(o) = reply.as_object_mut() {
        o.insert("report".into(), report);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn body(name: &str, feature: u64, volume: f64, com: Xyz, bbox: (Xyz, Xyz)) -> Body {
        Body {
            name: name.into(),
            feature: Some(feature),
            closed: true,
            volume: Some(volume),
            mass_g: Some(volume * 0.0078),
            area: Some(volume.det_cbrt().det_powi(2) * 6.0),
            com: Some(com),
            bbox: Some(bbox),
            faces: Some(6),
            inertia: None,
        }
    }

    fn snapshot(bodies: Vec<Body>) -> Snapshot {
        Snapshot { bodies: Some(bodies), features: Some(BTreeMap::new()), joints: Some(Vec::new()), revision: None, notes: Vec::new() }
    }

    const BOX: (Xyz, Xyz) = ([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);

    #[test]
    fn added_removed_and_renamed_bodies_are_told_apart() {
        let before = snapshot(vec![body("Plate", 1, 1000.0, [5.0, 5.0, 5.0], BOX), body("Pin", 2, 50.0, [1.0, 1.0, 1.0], ([0.0; 3], [2.0; 3]))]);
        let after = snapshot(vec![
            body("Base", 1, 1000.0, [5.0, 5.0, 5.0], BOX),
            body("Lid", 3, 300.0, [5.0, 5.0, 15.0], ([0.0, 0.0, 10.0], [10.0, 10.0, 20.0])),
        ]);
        let r = diff(&before, &after);
        assert_eq!(r["bodies"]["renamed"], json!([{"from": "Plate", "to": "Base", "via": "feature"}]), "{r}");
        assert_eq!(r["bodies"]["added"][0]["name"], "Lid", "{r}");
        assert_eq!(r["bodies"]["removed"][0]["name"], "Pin", "{r}");
        assert_eq!(r["bodies"]["changed"], json!([]), "a rename alone changes no figure: {r}");
        assert_eq!(r["changed"], true, "{r}");
    }

    #[test]
    fn a_rename_is_found_by_its_figures_when_the_feature_differs_and_never_among_several() {
        let before = snapshot(vec![body("A", 1, 1000.0, [5.0; 3], BOX)]);
        let after = snapshot(vec![body("B", 9, 1000.0, [5.0; 3], BOX)]);
        assert_eq!(diff(&before, &after)["bodies"]["renamed"], json!([{"from": "A", "to": "B", "via": "geometry"}]));
        let two = snapshot(vec![body("B", 8, 1000.0, [5.0; 3], BOX), body("C", 9, 1000.0, [5.0; 3], BOX)]);
        let r = diff(&before, &two);
        assert_eq!(r["bodies"]["renamed"], json!([]), "{r}");
        assert_eq!((r["bodies"]["added"].as_array().unwrap().len(), r["bodies"]["removed"].as_array().unwrap().len()), (2, 1), "{r}");
    }

    #[test]
    fn a_volume_mass_and_box_change_is_reported_with_its_delta() {
        let before = snapshot(vec![body("Plate", 1, 1000.0, [5.0, 5.0, 5.0], BOX)]);
        let after = snapshot(vec![body("Plate", 1, 1200.0, [6.0, 5.0, 5.0], ([0.0; 3], [12.0, 10.0, 10.0]))]);
        let r = diff(&before, &after);
        let c = &r["bodies"]["changed"][0];
        assert_eq!(c["name"], "Plate");
        assert_eq!(c["volume_mm3"]["delta"], 200.0, "{c}");
        assert!((c["mass_g"]["delta"].as_f64().unwrap() - 200.0 * 0.0078).abs() < 1e-9, "{c}");
        assert_eq!(c["center_of_mass"]["distance_mm"], 1.0, "{c}");
        assert_eq!(c["bbox"]["after"]["max"], json!([12.0, 10.0, 10.0]), "{c}");
        assert!(c.get("turned_or_mirrored").is_none(), "the volume changed: {c}");
    }

    #[test]
    fn noise_below_the_tolerance_is_not_a_change() {
        let before = snapshot(vec![body("Plate", 1, 1000.0, [5.0, 5.0, 5.0], BOX)]);
        let after = snapshot(vec![body("Plate", 1, 1000.0 * (1.0 + 1e-11), [5.0 + 1e-11, 5.0, 5.0], BOX)]);
        let r = diff(&before, &after);
        assert_eq!(r["bodies"]["changed"], json!([]), "{r}");
        assert_eq!(r["changed"], false, "{r}");
    }

    /// An asymmetric body's inertia about its centre of mass: a product of inertia off the diagonal.
    const ASYMMETRIC: Tensor = [[10.0, 1.0, 0.0], [1.0, 20.0, 0.0], [0.0, 0.0, 30.0]];

    fn with_tensor(mut b: Body, t: Tensor) -> Body {
        b.inertia = Some(t);
        b
    }

    fn flag(r: &Value) -> (&Value, bool) {
        let c = &r["bodies"]["changed"][0];
        (c, c.get("turned_or_mirrored").and_then(Value::as_bool) == Some(true))
    }

    #[test]
    fn a_mirror_or_a_turn_that_keeps_the_volume_is_flagged_and_a_plain_move_is_not() {
        // An asymmetric body: its centre of mass sits at x = 3 in a box that spans 0..10.
        let before = snapshot(vec![with_tensor(body("Bracket", 1, 1000.0, [3.0, 4.0, 5.0], BOX), ASYMMETRIC)]);
        // Mirrored about x = 5: same volume, area and box, the centre on the other side, the
        // product of inertia of the other sign.
        let mirror = [[10.0, -1.0, 0.0], [-1.0, 20.0, 0.0], [0.0, 0.0, 30.0]];
        let r = diff(&before, &snapshot(vec![with_tensor(body("Bracket", 1, 1000.0, [7.0, 4.0, 5.0], BOX), mirror)]));
        let (c, flagged) = flag(&r);
        assert!(flagged, "{c}");
        assert!(c.get("volume_mm3").is_none() && c.get("bbox").is_none() && c["center_of_mass"]["distance_mm"] == 4.0, "{c}");
        // Mirrored about the plane through its centre of mass (x = 3): the centre stays, the box moves.
        let r =
            diff(&before, &snapshot(vec![with_tensor(body("Bracket", 1, 1000.0, [3.0, 4.0, 5.0], ([-4.0, 0.0, 0.0], [6.0, 10.0, 10.0])), mirror)]));
        let (c, flagged) = flag(&r);
        assert!(flagged && c.get("center_of_mass").is_none() && c.get("bbox").is_some(), "{c}");
        // A quarter turn about z: x and y moments swap, the invariants stay.
        let turn = [[20.0, -1.0, 0.0], [-1.0, 10.0, 0.0], [0.0, 0.0, 30.0]];
        let r = diff(&before, &snapshot(vec![with_tensor(body("Bracket", 1, 1000.0, [4.0, 3.0, 5.0], BOX), turn)]));
        assert!(flag(&r).1, "{r}");
        // Moved by 20 along x: the tensor about the centre is the same, centre and box shift together.
        let moved = body("Bracket", 1, 1000.0, [23.0, 4.0, 5.0], ([20.0, 0.0, 0.0], [30.0, 10.0, 10.0]));
        let r = diff(&before, &snapshot(vec![with_tensor(moved, ASYMMETRIC)]));
        let (c, flagged) = flag(&r);
        assert!(!flagged && c["center_of_mass"]["distance_mm"] == 20.0, "{c}");
        // A parameter moving a hole inside the body: volume, area and box kept, the centre of mass
        // moved a little, but the moments are not those of a turned or mirrored body.
        let hole = [[10.0, 1.0, 0.0], [1.0, 20.0, 0.0], [0.0, 0.0, 33.0]];
        let r = diff(&before, &snapshot(vec![with_tensor(body("Bracket", 1, 1000.0, [3.2, 4.0, 5.0], BOX), hole)]));
        let (c, flagged) = flag(&r);
        assert!(!flagged && c.get("center_of_mass").is_some(), "{c}");
        // The same tensor, the same box, the centre of mass 1 µm aside: material moved inside, not a turn.
        let r = diff(&before, &snapshot(vec![with_tensor(body("Bracket", 1, 1000.0, [3.001, 4.0, 5.0], BOX), ASYMMETRIC)]));
        let (c, flagged) = flag(&r);
        assert!(!flagged && c.get("center_of_mass").is_some(), "{c}");
        // Without a tensor on either side nothing is said.
        let r = diff(
            &snapshot(vec![body("Bracket", 1, 1000.0, [3.0, 4.0, 5.0], BOX)]),
            &snapshot(vec![body("Bracket", 1, 1000.0, [7.0, 4.0, 5.0], BOX)]),
        );
        assert!(!flag(&r).1, "{r}");
    }

    #[test]
    fn a_name_made_by_another_feature_is_a_removed_and_an_added_body() {
        let before = snapshot(vec![body("Plate", 1, 1000.0, [5.0; 3], BOX)]);
        let after = snapshot(vec![body("Plate", 2, 1500.0, [5.0; 3], BOX)]);
        let r = diff(&before, &after);
        assert_eq!((r["bodies"]["added"].as_array().map(Vec::len), r["bodies"]["removed"].as_array().map(Vec::len)), (Some(1), Some(1)), "{r}");
        assert_eq!((&r["bodies"]["changed"], &r["bodies"]["renamed"]), (&json!([]), &json!([])), "{r}");
    }

    #[test]
    fn a_feature_that_recovered_or_failed_otherwise_counts_as_a_change() {
        let feature = |error: Option<&str>| Feature { name: "Fillet1".into(), kind: "Fillet".into(), error: error.map(str::to_string) };
        let mut before = snapshot(Vec::new());
        let mut after = snapshot(Vec::new());
        before.features = Some(BTreeMap::from([(1, feature(Some("radius too large"))), (2, feature(Some("a")))]));
        after.features = Some(BTreeMap::from([(1, feature(None)), (2, feature(Some("b")))]));
        let r = diff(&before, &after);
        assert_eq!(r["features"]["no_longer_in_error"][0]["id"], 1, "{r}");
        assert_eq!(r["features"]["reason_changed"], json!([{"id": 2, "name": "Fillet1", "type": "Fillet", "before": "a", "after": "b"}]), "{r}");
        assert_eq!(r["changed"], true, "{r}");
        after.features = Some(BTreeMap::from([(1, feature(None)), (2, feature(Some("a")))]));
        assert_eq!(diff(&before, &after)["changed"], true);
        before.features = after.features.clone();
        assert_eq!(diff(&before, &after)["changed"], false);
    }

    #[test]
    fn features_and_joints_newly_in_error_carry_their_reason() {
        let feature = |error: Option<&str>| Feature { name: "Fillet1".into(), kind: "Fillet".into(), error: error.map(str::to_string) };
        let mut before = snapshot(Vec::new());
        let mut after = snapshot(Vec::new());
        before.features = Some(BTreeMap::from([(4, feature(None)), (5, feature(Some("old failure"))), (6, feature(Some("fixed soon")))]));
        after.features = Some(BTreeMap::from([
            (4, feature(Some("radius too large"))),
            (5, feature(Some("old failure"))),
            (6, feature(None)),
            (7, feature(Some("new"))),
        ]));
        let problem = |kind, joint, why: &str| JointProblem { kind, joint, name: format!("J{joint}"), why: why.into() };
        before.joints = Some(vec![problem("conflict", 1, "was already open")]);
        after.joints = Some(vec![problem("conflict", 1, "was already open"), problem("error", 2, "origin lost"), problem("conflict", 3, "loop")]);
        let r = diff(&before, &after);
        let broken = r["features"]["newly_in_error"].as_array().unwrap();
        assert_eq!(broken.iter().map(|f| f["id"].as_u64().unwrap()).collect::<Vec<_>>(), [4, 7], "{r}");
        assert_eq!(
            (&broken[0]["error"], &broken[0]["new_feature"], &broken[1]["new_feature"]),
            (&json!("radius too large"), &json!(false), &json!(true))
        );
        assert_eq!(r["features"]["no_longer_in_error"][0]["id"], 6, "{r}");
        let joints = r["joints"]["newly_in_error"].as_array().unwrap();
        assert_eq!(
            joints.iter().map(|j| (j["kind"].as_str().unwrap(), j["joint"].as_u64().unwrap(), j["why"].as_str().unwrap())).collect::<Vec<_>>(),
            [("error", 2, "origin lost"), ("conflict", 3, "loop")]
        );
        assert_eq!(r["changed"], true);
    }

    /// A backend that records what it is asked and answers every read with an empty design.
    struct Fake {
        calls: Vec<String>,
        revision: u64,
        fail: Option<String>,
    }

    impl Backend for Fake {
        fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
            let what = if method == "engine.execute" { params["command"].as_str().unwrap_or_default() } else { method };
            self.calls.push(what.to_string());
            if method == "document.inspect" {
                return match &self.fail {
                    Some(e) => Err(e.clone()),
                    None => Ok(json!({"revision": self.revision, "timeline": [], "bodies": []})),
                };
            }
            Ok(json!({"bodies": [], "conflicts": [], "errors": []}))
        }
        fn has_ui(&self) -> bool {
            false
        }
        fn describe(&self) -> String {
            "fake".into()
        }
    }

    #[test]
    fn an_unchanged_revision_skips_the_second_read() {
        let mut b = Fake { calls: Vec::new(), revision: 5, fail: None };
        let before = Snapshot::take(&mut b);
        assert_eq!(b.calls, ["document.inspect", "inspect.measure", "joint.list", "component.properties"]);
        b.calls.clear();
        let after = Snapshot::take_after(&mut b, &before);
        assert_eq!(b.calls, ["document.inspect"]);
        assert_eq!(diff(&before, &after)["changed"], false);
        b.calls.clear();
        b.revision = 6;
        Snapshot::take_after(&mut b, &before);
        assert_eq!(b.calls.len(), 4, "{:?}", b.calls);
    }

    #[test]
    fn a_missing_app_stops_the_snapshot_after_one_call() {
        let mut b = Fake { calls: Vec::new(), revision: 1, fail: Some(format!("{} 127.0.0.1:1", crate::backend::NOT_RUNNING)) };
        let s = Snapshot::take(&mut b);
        assert_eq!(b.calls, ["document.inspect"]);
        let r = diff(&s, &s);
        assert!(r.get("bodies").is_none() && r.get("features").is_none() && r.get("joints").is_none(), "{r}");
        assert!(r["unavailable"][0].as_str().is_some_and(|n| n.contains("could not be read")), "{r}");
    }

    #[test]
    fn what_could_not_be_read_is_named_and_left_out() {
        let mut before = snapshot(Vec::new());
        before.joints = None;
        before.notes.push("joints: not read (no assembly)".into());
        let after = snapshot(Vec::new());
        let r = diff(&before, &after);
        assert!(r.get("joints").is_none() && r.get("bodies").is_some(), "{r}");
        assert_eq!(r["unavailable"], json!(["joints: not read (no assembly)"]), "{r}");
    }
}
