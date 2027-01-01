//! Associative trace definitions and dependency checks. Sampling uses the existing motion
//! driver on a scratch session; only a changed generated wire is handed to the evaluator.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::joints::{self, JointOrigin, Snap};
use solidcraft_doc::motion::{MotionTrace, TraceMotion};
use solidcraft_doc::{IDENTITY, apply_point};
use solidcraft_kernel::api::record::Vec3;

use crate::params::{bad, bool_};
use crate::{Result, Session};

const CMD: &str = "motion.trace.edit";

#[derive(Clone, Debug, Default)]
pub(crate) struct Cache {
    entries: Arc<BTreeMap<u64, CacheEntry>>,
    history: Arc<BTreeMap<u64, Vec<(Value, Vec<Vec3>)>>>,
    #[cfg(test)]
    pub(crate) recomputations: usize,
}

#[derive(Clone, Debug)]
struct CacheEntry {
    inputs: std::result::Result<Value, String>,
    error: Option<String>,
}

fn motion(s: &Session, p: &Value, cmd: &str) -> Result<TraceMotion> {
    let _ = super::motion_plan(s, p, cmd)?;
    if p.get("study").is_some() {
        let study = s.doc.assembly.studies.get(super::study_index(s, p, cmd)?).ok_or_else(|| bad(cmd, "study is missing"))?;
        Ok(TraceMotion::Study { study: study.id })
    } else {
        Ok(TraceMotion::Joint {
            joint: super::joint_id(s, p.get("joint"), cmd)?,
            index: p.get("index").and_then(Value::as_u64).unwrap_or(0) as usize,
            from: p.get("from").cloned().unwrap_or(Value::Null),
            to: p.get("to").cloned().unwrap_or(Value::Null),
        })
    }
}

/// The point `local` of the part `occurrence` places as a joint origin on that part: the snap
/// `point_ref` gives, which follows the part's geometry, else the point itself.
pub(super) fn marked(s: &Session, p: &Value, occurrence: &[u64], local: Vec3, cmd: &str) -> Result<JointOrigin> {
    let point = match p.get("point_ref") {
        Some(v) => {
            // The origin parser uses an occurrence's first placement. A trace can name a
            // different nested instance; convert its world pick to that canonical frame.
            placed_world(s, occurrence)?;
            let mut reference = super::super::joints::in_first_placement(s, v, occurrence, cmd)?;
            // The trace's `occurrence` names the placement, and the reference now sits in its
            // part's first placement: a pick's `path` would anchor it on the copy a second time.
            if let Some(m) = reference.as_object_mut() {
                m.remove("path");
            }
            let o = super::super::joints::origin_param(s, Some(&reference), cmd)?;
            if o.occurrence != occurrence.last().copied().unwrap_or(0) {
                return Err(bad(cmd, "point_ref must belong to the traced occurrence"));
            }
            o
        }
        None => JointOrigin::new(occurrence.last().copied().unwrap_or(0), Snap::Point { point: local, z: None, x: None, slot_faces: None }),
    };
    let referenced = apply_point(&joints::resolve_origin(&s.doc, &s.model.state(), &point)?, Vec3::ZERO);
    if referenced.dist(local) > 1e-4 {
        return Err(bad(cmd, "point_ref must resolve to the traced point"));
    }
    Ok(point)
}

pub(super) fn source(s: &Session, p: &Value, cmd: &str) -> Result<MotionTrace> {
    if s.doc.assembly.traces.len() >= super::MAX_ITEMS {
        return Err(bad(cmd, "too many motion traces"));
    }
    let (occurrence, local) = super::traced_point(s, p, cmd)?;
    let point = marked(s, p, &occurrence, local, cmd)?;
    let motion = motion(s, p, cmd)?;
    let samples = p.get("samples").map(|_| super::sample_count(p, 100, super::MAX_TRACE, cmd)).transpose()?;
    Ok(MotionTrace {
        sketch: 0,
        wire: String::new(),
        occurrence,
        point,
        motion,
        samples,
        seeds: s.doc.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect(),
    })
}

fn params(t: &MotionTrace, point: Vec3) -> Value {
    let mut p = match &t.motion {
        TraceMotion::Joint { joint, index, from, to } => json!({"joint":joint,"index":index,"from":from,"to":to}),
        TraceMotion::Study { study } => json!({"study":study}),
    };
    p["occurrence"] = json!(t.occurrence);
    p["point"] = json!([point.x, point.y, point.z]);
    if let Some(n) = t.samples {
        p["samples"] = json!(n);
    }
    p
}

fn local(s: &Session, t: &MotionTrace) -> Result<Vec3> {
    if t.occurrence.len() > 64
        || t.seeds.len() > joints::MAX_JOINTS
        || t.seeds.iter().any(|(_, q)| q.len() > 6 || q.iter().any(|v| !v.is_finite()))
        || t.point.occurrence != t.occurrence.last().copied().unwrap_or(0)
    {
        return Err(bad(CMD, "invalid saved trace inputs"));
    }
    let m = joints::resolve_origin(&s.doc, &s.model.state(), &t.point)?;
    let p = apply_point(&m, Vec3::ZERO);
    if !p.len().is_finite() || p.len() >= 1e7 {
        return Err(bad(CMD, "invalid trace point"));
    }
    Ok(p)
}

fn placed_world(s: &Session, path: &[u64]) -> Result<solidcraft_doc::Mat> {
    s.doc.path_placement(path).map(|(_, world)| world).ok_or_else(|| bad(CMD, "the trace occurrence path is missing"))
}

/// Only the moving graph connected to the trace/driver is followed. Grounded anchors stop
/// traversal, so another mechanism attached to the same ground does not invalidate this one.
pub(super) fn graph(s: &Session, t: &MotionTrace) -> (BTreeSet<u64>, BTreeSet<u64>) {
    let (occurrences, ids, _) = gather(s, t);
    (occurrences, ids)
}

/// [`graph`], and how many occurrences, joints and links it looked at on the way: each occurrence
/// and joint reached is followed once, however long the chain.
pub(super) fn gather(s: &Session, t: &MotionTrace) -> (BTreeSet<u64>, BTreeSet<u64>, usize) {
    let a = &s.doc.assembly;
    // With contact enabled another mechanism can be an obstacle. Its joint frames and
    // stationary placements are then dependencies too, even without a joint to this trace.
    if a.contact_enabled {
        return (s.doc.occurrences.iter().map(|o| o.id).collect(), a.joints.iter().map(|j| j.id).collect(), 0);
    }
    // One look through the design says what each occurrence and joint leads to.
    let mut looked = 0;
    let grounded: BTreeSet<u64> = s.doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).collect();
    let anchor = |id: u64| id == 0 || grounded.contains(&id);
    // The occurrence a component's contents sit in: its first placement, as `first_path` takes it.
    let mut placement: BTreeMap<u64, u64> = BTreeMap::new();
    for o in &s.doc.occurrences {
        looked += 1;
        placement.entry(o.component).or_insert(o.id);
    }
    let mut holders: BTreeMap<u64, u64> = BTreeMap::new();
    for o in &s.doc.occurrences {
        looked += 1;
        if let Some(holder) = placement.get(&o.parent).filter(|_| o.parent != 0) {
            holders.insert(o.id, *holder);
        }
    }
    let mut ends: BTreeMap<u64, Vec<[u64; 2]>> = BTreeMap::new();
    let mut held: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for j in a.joints.iter().take(joints::MAX_JOINTS) {
        looked += 1;
        ends.entry(j.id).or_default().push([j.a.occurrence, j.b.occurrence]);
        if !j.suppressed {
            for o in [j.a.occurrence, j.b.occurrence].into_iter().filter(|o| !anchor(*o)) {
                held.entry(o).or_default().push(j.id);
            }
        }
    }
    let mut linked: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for l in a.links.iter().take(joints::MAX_JOINTS) {
        looked += 1;
        linked.entry(l.a).or_default().push(l.b);
        linked.entry(l.b).or_default().push(l.a);
    }
    let mut occurrences: BTreeSet<u64> = t.occurrence.iter().copied().collect();
    let mut ids: BTreeSet<u64> = match &t.motion {
        TraceMotion::Joint { joint, .. } => BTreeSet::from([*joint]),
        TraceMotion::Study { study } => a.studies.iter().find(|m| m.id == *study).into_iter().flat_map(|m| m.keys.iter().map(|k| k.joint)).collect(),
    };
    // What was reached and not yet followed.
    let mut parts: Vec<u64> = occurrences.iter().copied().collect();
    let mut drivers: Vec<u64> = ids.iter().copied().collect();
    loop {
        if let Some(j) = drivers.pop() {
            for o in ends.get(&j).into_iter().flatten().flatten() {
                looked += 1;
                if occurrences.insert(*o) {
                    parts.push(*o);
                }
            }
            for other in linked.get(&j).into_iter().flatten() {
                looked += 1;
                if ids.insert(*other) {
                    drivers.push(*other);
                }
            }
        } else if let Some(o) = parts.pop() {
            for j in held.get(&o).into_iter().flatten() {
                looked += 1;
                if ids.insert(*j) {
                    drivers.push(*j);
                }
            }
            if let Some(holder) = holders.get(&o) {
                looked += 1;
                if occurrences.insert(*holder) {
                    parts.push(*holder);
                }
            }
        } else {
            break;
        }
    }
    (occurrences, ids, looked)
}

fn inputs(s: &Session, t: &MotionTrace) -> Result<Value> {
    let at = local(s, t)?;
    // The plan reads only driving inputs, not the picked point or displayed placement.
    let p = params(t, at);
    placed_world(s, &t.occurrence)?;
    let (default, given, mut plan) = super::motion_plan(s, &p, CMD)?;
    let n = super::sample_count(&p, default.min(super::MAX_TRACE), super::MAX_TRACE, CMD)?;
    let (occurrences, ids) = graph(s, t);
    let st = s.model.state();
    let seeds: BTreeMap<u64, &Vec<f64>> = t.seeds.iter().map(|(id, q)| (*id, q)).collect();
    let params = joints::Params::new(&s.doc);
    let mut joints = Vec::new();
    for j in s.doc.assembly.joints.iter().filter(|j| ids.contains(&j.id)) {
        let mut definition = j.clone();
        definition.name.clear();
        definition.values = seeds.get(&j.id).map(|q| (*q).clone()).unwrap_or_default();
        let (offset_xy, offset, angle, q) = joints::expressed(&params, &definition)?;
        definition.offset_xy = offset_xy;
        definition.offset = offset;
        definition.angle = angle;
        definition.values = q;
        definition.limits = joints::expressed_limits(&params, &definition)?;
        definition.exprs = Default::default();
        let fa = definition.offset_frame_a(joints::resolve_origin(&s.doc, &st, &j.a)?);
        let fb = joints::resolve_origin(&s.doc, &st, &j.b)?;
        joints.push(json!([definition, fa, fb]));
    }
    // Poses of driven parts are outputs. Only anchors and placements no joint places are
    // inputs. Include ancestors of nested paths to notice an enclosing assembly's move.
    let placed: BTreeSet<u64> = s.doc.assembly.joints.iter().filter(|j| !j.suppressed).flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
    let poses: Vec<Value> = s
        .doc
        .occurrences
        .iter()
        .filter(|o| occurrences.contains(&o.id))
        .map(|o| json!([o.id, o.parent, o.component, o.grounded, if o.grounded || !placed.contains(&o.id) { o.transform } else { IDENTITY }]))
        .collect();
    let links: Vec<_> = s
        .doc
        .assembly
        .links
        .iter()
        .filter(|l| ids.contains(&l.a) || ids.contains(&l.b))
        .map(|l| {
            let mut l = l.clone();
            l.coupling = None;
            l
        })
        .collect();
    let study = match &t.motion {
        TraceMotion::Study { study } => match s.doc.assembly.studies.iter().find(|m| m.id == *study) {
            Some(m) => {
                let resolved = if m.has_model_keys() { m.clone() } else { super::resolve_study(s, m, CMD)? };
                let config_rows: Vec<_> = resolved
                    .configs
                    .iter()
                    .map(|c| {
                        s.doc
                            .configs
                            .row(solidcraft_doc::config::RowKey::Name(&c.config))
                            .map(|row| json!([row.name, row.cells]))
                            .unwrap_or(Value::Null)
                    })
                    .collect();
                let config_table =
                    if resolved.configs.is_empty() { Value::Null } else { json!([&s.doc.configs.columns, &s.doc.configs.rules, config_rows]) };
                Some(json!([resolved.steps, resolved.keys, resolved.configs, resolved.params, config_table]))
            }
            None => None,
        },
        _ => None,
    };
    let contact = if s.doc.assembly.contact_enabled {
        // Contact reads geometry, not just the joint frames. Content keys avoid meshing or
        // hashing triangles here; unkeyed bodies conservatively invalidate on a new revision.
        let bodies: Vec<_> = st.bodies.iter().map(|b| json!([b.name, b.component, b.geometry_key().unwrap_or(s.revision)])).collect();
        json!([s.doc.assembly.contact_all, s.doc.assembly.contact_sets, bodies])
    } else {
        Value::Null
    };
    // A plan fills unkeyed coordinates from the current pose. They belong to the retained
    // branch seed instead; normalizing the small value vectors avoids copying the document
    // merely to check whether a cached trace is still valid.
    let mut scratch = s.scratch();
    let mut ends = [plan(&mut scratch, 0, n)?, plan(&mut scratch, n - 1, n)?];
    for end in &mut ends {
        for (id, values) in end {
            if let Some(seed) = seeds.get(id) {
                for (i, v) in values.iter_mut().enumerate() {
                    if !given.contains(&(*id, i)) {
                        *v = seed.get(i).copied().unwrap_or(0.0);
                    }
                }
            }
        }
    }
    Ok(json!([t.sketch, t.wire, t.occurrence, at, n, given, ends, joints, poses, links, study, contact]))
}

fn seeded(s: &Session, t: &MotionTrace) -> Session {
    let mut scratch = s.scratch();
    let seeds: BTreeMap<_, _> = t.seeds.iter().map(|(id, q)| (*id, q)).collect();
    for j in &mut scratch.doc_mut().assembly.joints {
        if let Some(q) = seeds.get(&j.id) {
            j.values = (*q).clone();
        }
    }
    scratch
}

pub(super) fn remember(s: &mut Session, t: &MotionTrace) {
    let key = inputs(s, t).map_err(|e| e.to_string());
    if let Ok(key) = &key
        // design-only: a motion trace's wire is in one of the design's sketches.
        && let Some(points) = s.doc.sketch(t.sketch).ok().and_then(|sk| sk.wires.iter().find(|w| w.id == t.wire)).map(|w| w.fit.clone())
    {
        remember_points(s, t.sketch, key.clone(), points);
    }
    Arc::make_mut(&mut s.motion_traces.entries).insert(t.sketch, CacheEntry { inputs: key, error: None });
}

fn remember_points(s: &mut Session, id: u64, key: Value, points: Vec<Vec3>) {
    let history = Arc::make_mut(&mut s.motion_traces.history).entry(id).or_default();
    if history.iter().all(|(old, _)| *old != key) {
        if history.len() >= 8 {
            history.remove(0);
        }
        history.push((key, points));
    }
}

fn same_points(a: &[Vec3], b: &[Vec3]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.dist(*b) < 1e-9)
}

fn sample(s: &Session, t: &MotionTrace) -> Result<Vec<Vec3>> {
    let at = local(s, t)?;
    let mut scratch = seeded(s, t);
    scratch.clear_pending_moves();
    let world = placed_world(&scratch, &t.occurrence)?;
    let p = params(t, apply_point(&world, at));
    let (mut points, _) = super::sample_trace(&scratch, &p, CMD)?;
    super::finish_trace(&mut points);
    if points.len() < 2 {
        return Err(bad(CMD, "the traced point no longer moves"));
    }
    Ok(points)
}

/// Refresh generated curves once after the input model and joint origins are current. A
/// failed dependency retains the last curve and publishes a warning instead of a stale success.
pub(crate) fn refresh(s: &mut Session) {
    // Designs without associations (and scratch evaluation copies) pay no trace-refresh cost
    // and must not recursively re-enter `inputs`/`sample` during `StudyModelApplier` resets.
    if s.is_copy || s.doc.assembly.traces.is_empty() {
        s.motion_traces.entries = Default::default();
        s.motion_traces.history = Default::default();
        return;
    }
    let existing: BTreeSet<u64> = s.doc.features.iter().map(|f| f.id).collect();
    if s.doc.assembly.traces.iter().any(|t| !existing.contains(&t.sketch)) {
        s.doc_mut().assembly.traces.retain(|t| existing.contains(&t.sketch));
    }
    if s.doc.assembly.traces.is_empty() {
        s.motion_traces.entries = Default::default();
        s.motion_traces.history = Default::default();
        return;
    }
    let traces: Vec<_> = s.doc.assembly.traces.iter().take(super::MAX_ITEMS).cloned().collect();
    for r in &mut s.model.results {
        if traces.iter().any(|t| t.sketch == r.id) && r.warning.as_ref().is_some_and(|w| w.starts_with("Motion Trace: ")) {
            r.warning = None;
        }
    }
    if s.motion_traces.entries.keys().any(|id| !traces.iter().any(|t| t.sketch == *id)) {
        Arc::make_mut(&mut s.motion_traces.entries).retain(|id, _| traces.iter().any(|t| t.sketch == *id));
        Arc::make_mut(&mut s.motion_traces.history).retain(|id, _| traces.iter().any(|t| t.sketch == *id));
    }
    let mut changed = false;
    for t in &traces {
        if s.doc.feature(t.sketch).is_none_or(|f| f.suppressed) {
            continue;
        }
        let key = inputs(s, t).map_err(|e| e.to_string());
        let cached = key
            .as_ref()
            .ok()
            .and_then(|key| s.motion_traces.history.get(&t.sketch).and_then(|h| h.iter().find(|(old, _)| old == key)).map(|(_, p)| p.clone()));
        let unchanged = s.motion_traces.entries.get(&t.sketch).is_some_and(|old| old.inputs == key);
        if unchanged
            && cached.as_ref().is_none_or(|points| {
                // design-only: a motion trace's wire is in one of the design's sketches.
                s.doc.sketch(t.sketch).ok().and_then(|sk| sk.wires.iter().find(|w| w.id == t.wire)).is_some_and(|w| same_points(&w.fit, points))
            })
        {
            continue;
        }
        let result = match &key {
            Ok(_) => match cached {
                Some(points) => Ok(points),
                None => {
                    #[cfg(test)]
                    {
                        s.motion_traces.recomputations += 1;
                    }
                    sample(s, t).map_err(|e| e.to_string())
                }
            },
            Err(e) => Err(e.clone()),
        };
        if let (Ok(key), Ok(points)) = (&key, &result) {
            remember_points(s, t.sketch, key.clone(), points.clone());
        }
        let error = match result {
            // design-only: a motion trace's wire is in one of the design's sketches.
            Ok(points) => match s.doc.sketch(t.sketch).ok().and_then(|sk| sk.wires.iter().find(|w| w.id == t.wire)) {
                Some(wire) if same_points(&wire.fit, &points) => None,
                Some(_) => {
                    // design-only: a motion trace's wire is in one of the design's sketches.
                    if let Ok(sk) = s.doc_mut().sketch_mut(t.sketch)
                        && let Some(wire) = sk.wires.iter_mut().find(|w| w.id == t.wire)
                    {
                        wire.pts = solidcraft_sketch::fit_polyline(&points);
                        wire.fit = points;
                        // Its points are new: 3D constraints on the old ones go (#10608).
                        sk.drop_wire_constraints_on(&t.wire);
                        changed = true;
                    }
                    None
                }
                None => Some("the generated trace curve is missing; detach or recreate the trace".to_string()),
            },
            Err(e) => Some(e),
        };
        Arc::make_mut(&mut s.motion_traces.entries).insert(t.sketch, CacheEntry { inputs: key, error });
    }
    if changed {
        s.model.evaluate(&s.doc);
        s.evaluations = s.evaluations.saturating_add(1);
        s.revision += 1;
    }
    for t in &traces {
        if let Some(error) = s.motion_traces.entries.get(&t.sketch).and_then(|e| e.error.as_ref())
            && let Some(r) = s.model.results.iter_mut().find(|r| r.id == t.sketch)
        {
            r.warning = Some(format!("Motion Trace: {error}; showing its last successful curve"));
        }
    }
}

pub(super) fn list(s: &Session) -> Vec<Value> {
    s.doc
        .assembly
        .traces
        .iter()
        .map(|t| {
            json!({"sketch":t.sketch,"motion":t.motion,"samples":t.samples,
        "error":s.motion_traces.entries.get(&t.sketch).and_then(|e| e.error.as_ref())})
        })
        .collect()
}

pub(super) fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let key = p.get("sketch").map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).ok_or_else(|| bad(CMD, "give a sketch"))?;
    let id = s.doc.find_feature(&key).map(|f| f.id).ok_or_else(|| bad(CMD, "trace sketch is missing"))?;
    let i = s.doc.assembly.traces.iter().position(|t| t.sketch == id).ok_or_else(|| bad(CMD, "the sketch has no associative trace"))?;
    if bool_(p, "auto_update") == Some(false) {
        s.doc_mut().assembly.traces.remove(i);
        Arc::make_mut(&mut s.motion_traces.entries).remove(&id);
        Arc::make_mut(&mut s.motion_traces.history).remove(&id);
        return reply(id, false);
    }
    let mut t = s.doc.assembly.traces.get(i).cloned().ok_or_else(|| bad(CMD, "trace is missing"))?;
    if p.get("study").is_some() || p.get("joint").is_some() {
        t.motion = motion(s, p, CMD)?;
    } else if let TraceMotion::Joint { from, to, index, .. } = &mut t.motion {
        if let Some(v) = p.get("from") {
            *from = v.clone();
        }
        if let Some(v) = p.get("to") {
            *to = v.clone();
        }
        if let Some(v) = p.get("index") {
            *index = v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(CMD, "invalid index"))?;
        }
    }
    if p.get("samples").is_some() {
        t.samples = Some(super::sample_count(p, 100, super::MAX_TRACE, CMD)?);
    }
    inputs(s, &t)?;
    // Validate before publishing an edited definition; execute can then undo the whole edit.
    if s.doc.assembly.traces.get(i) != Some(&t)
        && let Some(slot) = s.doc_mut().assembly.traces.get_mut(i)
    {
        *slot = t;
    }
    reply(id, true)
}

/// Edit Motion Trace's reply, from its type.
fn reply(sketch: u64, auto_update: bool) -> Result<Value> {
    let edited = crate::schema::motion_trace::MotionTraceEdited { sketch, auto_update, param_warnings: Vec::new() };
    serde_json::to_value(edited).map_err(|e| bad(CMD, e.to_string()))
}
