//! What one command did to the design, worked out where the design is: the MCP server's `delta`
//! (`execute`, `call_command` and every step of `batch`, see `solidcraft_mcp`'s `step_delta`).
//!
//! A [`StepState`] is the design as a step left it: each body's figures as `inspect.measure`
//! gives them and each failing feature's error, as `document.inspect` lists the timeline. Taken
//! after a step with the state before it at hand, it measures only the bodies the step made or
//! changed: a body whose geometry is the very same as before ([`solidcraft_kernel::Body::same`])
//! keeps the figures it had, so a step costs what it touched and no read of the whole design.
//! The failing features come from the evaluation's own per-feature results, nothing is checked
//! again.
//!
//! [`StepState::delta`] lists the bodies added, removed and changed (each moved figure's new value
//! and its change), the design's body count and total volume and its change, `problems` (a body
//! that no longer encloses a volume or can no longer be measured, a feature that fails now and did
//! not before) with `valid` true when there are none, and `warnings` (the measure's notes on the
//! bodies the step touched). Two figures are equal within [`REL_TOL`] of the larger, with an
//! [`ABS_TOL`] floor, as `batch`'s `report` compares them.
//!
//! When a step adds a solid body, or moves or resizes one, in a design of two or more solids, a
//! `hint` names the `inspect.interference` call that checks those bodies against the rest. It is
//! worked out from the figures alone; nothing is intersected until the caller asks.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::Session;
use crate::schema::inspect::BodyOutcome;

/// Relative tolerance of every comparison of two figures.
pub const REL_TOL: f64 = 1e-9;
/// Absolute floor of every comparison: mm³, g, mm² or mm.
pub const ABS_TOL: f64 = 1e-9;
/// mm two centres of mass may differ by and count as the same: a rebuild of the same body settles
/// its integrals no closer than this.
const COM_TOL: f64 = 1e-6;
/// Two inertia tensors are the same when no entry moved by more than this part of the trace, as
/// `batch`'s `report` compares them.
const INERTIA_TOL: f64 = 1e-6;

type Xyz = [f64; 3];

/// One body as `inspect.measure` gives it. A figure that is not a number is `None`, as it is in
/// the measure's reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Figures {
    pub closed: bool,
    pub volume: Option<f64>,
    pub area: Option<f64>,
    pub faces: Option<u64>,
    pub edges: Option<u64>,
    /// The centre of mass of a closed body: all that moves when a hole or boss moves inside it.
    pub com: Option<Xyz>,
    pub bbox: Option<(Xyz, Xyz)>,
    /// Why it could not be measured.
    pub error: Option<String>,
    pub notes: Vec<String>,
}

/// A feature that fails: its name and its error.
#[derive(Clone, Debug, PartialEq)]
pub struct Failing {
    pub name: String,
    pub error: String,
}

/// The design as a step left it. A part that could not be read is `Err` or `None`: the delta then
/// says what is missing (`unavailable`) instead of guessing.
#[derive(Clone, Debug)]
pub struct StepState {
    /// Every body's figures, by name.
    pub bodies: Result<BTreeMap<String, Figures>, String>,
    /// The features that fail, by id; `None` when the timeline could not be read.
    pub failing: Option<BTreeMap<u64, Failing>>,
    /// The geometry each body's figures were measured on, to know an untouched body next time.
    kept: BTreeMap<String, solidcraft_kernel::Body>,
    /// The world state the bodies were read from: the same one next time means nothing moved.
    world: Option<Arc<solidcraft_doc::ModelState>>,
}

fn finite(x: f64) -> Option<f64> {
    x.is_finite().then_some(x)
}

fn figures_of(outcome: BodyOutcome) -> Figures {
    let count = |n: i64| u64::try_from(n).ok();
    match outcome {
        BodyOutcome::Measured(f) => {
            let all = |p: [f64; 3]| p.iter().all(|x| x.is_finite()).then_some(p);
            Figures {
                closed: f.closed,
                volume: f.volume_mm3.and_then(finite),
                area: finite(f.area_mm2),
                faces: count(f.faces),
                edges: count(f.edges),
                com: f.center_of_mass.filter(|p| p.iter().all(|x| x.is_finite())),
                bbox: all(f.bbox.min).zip(all(f.bbox.max)),
                error: None,
                notes: f.notes,
            }
        }
        BodyOutcome::Failed(x) => {
            Figures { faces: x.faces.and_then(count), edges: x.edges.and_then(count), error: Some(x.error), ..Figures::default() }
        }
    }
}

impl StepState {
    /// From figures read some other way (a bridged app's `inspect.measure` and timeline).
    pub fn read(bodies: Result<BTreeMap<String, Figures>, String>, failing: Option<BTreeMap<u64, Failing>>) -> StepState {
        StepState { bodies, failing, kept: BTreeMap::new(), world: None }
    }

    /// The design in `s` as it is now. Bodies whose geometry is the very same as in `last` keep
    /// the figures they had there; only the others are measured, on all cores.
    pub fn take(s: &Session, last: Option<&StepState>) -> StepState {
        let _span = solidcraft_profile::span("engine", "step_state");
        let failing = s
            .doc
            .features
            .iter()
            .filter_map(|f| {
                let error = s.model.result(f.id)?.error.clone()?;
                Some((f.id, Failing { name: f.name.clone(), error }))
            })
            .collect();
        let world = match s.world_state() {
            Ok(w) => w,
            Err(e) => return StepState { bodies: Err(e.to_string()), failing: Some(failing), kept: BTreeMap::new(), world: None },
        };
        let known = last.and_then(|l| l.bodies.as_ref().ok().map(|b| (l, b)));
        if let Some((l, bodies)) = known
            && l.world.as_ref().is_some_and(|w| Arc::ptr_eq(w, &world))
        {
            return StepState { bodies: Ok(bodies.clone()), failing: Some(failing), kept: l.kept.clone(), world: Some(world) };
        }
        let definitions = s.model.state();
        // A sheet's perforation fields come off what it measures but are not in its B-rep, so a
        // perforated sheet is measured again even when its geometry is the same.
        let perforated = |b: &solidcraft_doc::ModelBody| {
            definitions.surface_sheets.iter().any(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty())
        };
        let mut bodies = BTreeMap::new();
        let mut kept = BTreeMap::new();
        let mut todo = Vec::new();
        for b in &world.bodies {
            let had = known.and_then(|(l, figures)| Some((l.kept.get(&b.name)?, figures.get(&b.name)?)));
            match had {
                Some((body, f)) if body.same(&b.body) && !perforated(b) => {
                    bodies.insert(b.name.clone(), f.clone());
                    kept.insert(b.name.clone(), b.body.clone());
                }
                _ => todo.push(b),
            }
        }
        if !todo.is_empty() {
            let measured = solidcraft_kernel::map_on_threads(&todo, 16, |b| crate::cmd::inspect::measure_sheet(b, Some(&definitions)));
            for (m, b) in measured.into_iter().zip(&todo) {
                let f = match m {
                    Some(m) => figures_of(m.outcome),
                    None => Figures { error: Some("measuring this body failed".into()), ..Figures::default() },
                };
                bodies.insert(b.name.clone(), f);
                kept.insert(b.name.clone(), b.body.clone());
            }
        }
        StepState { bodies: Ok(bodies), failing: Some(failing), kept, world: Some(world) }
    }

    /// What changed from `self` to `after`: `{bodies: {added, removed, changed}, total, valid,
    /// problems, warnings, unavailable?}`. `warnings` holds the measure's notes on the bodies
    /// that changed; the caller puts the command's own warnings in front.
    pub fn delta(&self, after: &StepState) -> Value {
        let mut unavailable = Vec::new();
        let mut problems: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut out = Map::new();
        match (&self.bodies, &after.bodies) {
            (Ok(old), Ok(new)) => {
                let mut add = Vec::new();
                let mut change = Vec::new();
                for (name, f) in new {
                    match old.get(name) {
                        None => {
                            add.push(added(name, f));
                            if let Some(e) = &f.error {
                                problems.push(format!("{name} could not be measured: {e}"));
                            }
                        }
                        Some(o) => {
                            let respread = || respread(name, o, f, self.kept.get(name).zip(after.kept.get(name)));
                            if let Some(c) = changed(name, o, f).or_else(respread) {
                                change.push(c);
                            }
                            if o.closed && !f.closed && f.error.is_none() {
                                problems.push(format!("{name} no longer encloses a volume"));
                            }
                            if o.error.is_none()
                                && let Some(e) = &f.error
                            {
                                problems.push(format!("{name} can no longer be measured: {e}"));
                            }
                        }
                    }
                    if old.get(name) != Some(f) {
                        warnings
                            .extend(f.notes.iter().filter(|n| old.get(name).is_none_or(|o| !o.notes.contains(n))).map(|n| format!("{name}: {n}")));
                    }
                }
                if let Some(h) = fit_hint(old, new) {
                    out.insert("hint".into(), json!(h));
                }
                let removed: Vec<&String> = old.keys().filter(|n| !new.contains_key(*n)).collect();
                out.insert("bodies".into(), json!({"added": add, "removed": removed, "changed": change}));
                let (v0, v1) = (total_volume(old), total_volume(new));
                out.insert(
                    "total".into(),
                    json!({"bodies": new.len(), "volume_mm3": round(v1), "volume_change_mm3": round(if same(v0, v1) { 0.0 } else { v1 - v0 })}),
                );
            }
            (Err(e), _) | (_, Err(e)) => unavailable.push(format!("bodies: {e}")),
        }
        match (&self.failing, &after.failing) {
            (Some(old), Some(new)) => {
                for (id, f) in new {
                    if !old.contains_key(id) {
                        problems.push(format!("{} fails: {}", f.name, f.error));
                    }
                }
            }
            _ => unavailable.push("features: the timeline could not be read, so a feature this step broke would go unseen".to_string()),
        }
        out.insert("valid".into(), json!(problems.is_empty() && unavailable.is_empty()));
        out.insert("problems".into(), json!(problems));
        out.insert("warnings".into(), json!(warnings));
        if !unavailable.is_empty() {
            out.insert("unavailable".into(), json!(unavailable));
        }
        Value::Object(out)
    }
}

/// Most bodies a hint names; more, and it points at the whole design.
const HINT_NAMES: usize = 8;

/// The hint after a step that added a solid or moved or resized one, in a design with two or more
/// solids: the `inspect.interference` call that checks them against the rest.
fn fit_hint(old: &BTreeMap<String, Figures>, new: &BTreeMap<String, Figures>) -> Option<String> {
    let solid = |f: &Figures| f.closed && f.error.is_none();
    if new.values().filter(|f| solid(f)).count() < 2 {
        return None;
    }
    let moved: Vec<&String> = new
        .iter()
        .filter(|(name, f)| {
            solid(f)
                && old.get(*name).is_none_or(|o| !solid(o) || !same_opt(o.volume, f.volume) || !same_com(o.com, f.com) || !same_box(o.bbox, f.bbox))
        })
        .map(|(name, _)| name)
        .collect();
    let (n, call) = match moved.len() {
        0 => return None,
        n if n > HINT_NAMES => (n, "{}".to_string()),
        n => (n, json!({"bodies": moved, "against": "*"}).to_string()),
    };
    let what = if n == 1 { format!("{} was added or moved", moved.first()?) } else { format!("{n} bodies were added or moved") };
    Some(format!("{what}; pictures cannot show whether parts overlap: check fit with inspect.interference {call}"))
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= (REL_TOL * a.abs().max(b.abs())).max(ABS_TOL)
}

fn same_opt(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => same(x, y),
        (x, y) => x.is_none() && y.is_none(),
    }
}

fn same_com(a: Option<Xyz>, b: Option<Xyz>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.iter().zip(b).all(|(x, y)| (x - y).abs() <= COM_TOL),
        (a, b) => a.is_none() && b.is_none(),
    }
}

fn same_box(a: Option<(Xyz, Xyz)>, b: Option<(Xyz, Xyz)>) -> bool {
    match (a, b) {
        (Some((a0, a1)), Some((b0, b1))) => a0.iter().chain(&a1).zip(b0.iter().chain(&b1)).all(|(x, y)| same(*x, *y)),
        (x, y) => x.is_none() && y.is_none(),
    }
}

/// A figure as the delta gives it: at most six decimals, no `-0`.
fn round(x: f64) -> Value {
    let r = (x * 1e6).round() / 1e6;
    json!(if r == 0.0 { 0.0 } else { r })
}

fn bbox_json((min, max): (Xyz, Xyz)) -> Value {
    json!({"min": min.map(round), "max": max.map(round)})
}

fn put(o: &mut Map<String, Value>, key: &str, v: Option<Value>) {
    if let Some(v) = v {
        o.insert(key.into(), v);
    }
}

/// A new body: everything the step needs to check it.
fn added(name: &str, f: &Figures) -> Value {
    let mut o = Map::new();
    o.insert("name".into(), json!(name));
    if let Some(e) = &f.error {
        o.insert("error".into(), json!(e));
        return Value::Object(o);
    }
    o.insert("closed".into(), json!(f.closed));
    put(&mut o, "volume_mm3", f.volume.map(round));
    put(&mut o, "area_mm2", f.area.map(round));
    put(&mut o, "faces", f.faces.map(Value::from));
    put(&mut o, "edges", f.edges.map(Value::from));
    put(&mut o, "bbox", f.bbox.map(bbox_json));
    Value::Object(o)
}

/// The signed change of a count, when both sides have one.
fn count_change(before: Option<u64>, after: Option<u64>) -> Option<Value> {
    let (x, y) = (i64::try_from(before?).ok()?, i64::try_from(after?).ok()?);
    (x != y).then(|| json!(y - x))
}

/// A body there before and after whose figures moved: each moved figure's new value and its
/// change. `None` when nothing moved.
fn changed(name: &str, old: &Figures, new: &Figures) -> Option<Value> {
    if old == new {
        return None;
    }
    let mut o = Map::new();
    if let Some(e) = &new.error {
        if old.error.as_ref() == Some(e) {
            return None;
        }
        o.insert("name".into(), json!(name));
        o.insert("error".into(), json!(e));
        return Some(Value::Object(o));
    }
    if old.closed != new.closed {
        o.insert("closed".into(), json!(new.closed));
    }
    if !same_opt(old.volume, new.volume) {
        put(&mut o, "volume_mm3", new.volume.map(round));
        put(&mut o, "volume_change_mm3", old.volume.zip(new.volume).map(|(x, y)| round(y - x)));
    }
    if !same_opt(old.area, new.area) {
        put(&mut o, "area_mm2", new.area.map(round));
        put(&mut o, "area_change_mm2", old.area.zip(new.area).map(|(x, y)| round(y - x)));
    }
    if old.faces != new.faces {
        put(&mut o, "faces", new.faces.map(Value::from));
        put(&mut o, "faces_change", count_change(old.faces, new.faces));
    }
    if old.edges != new.edges {
        put(&mut o, "edges", new.edges.map(Value::from));
        put(&mut o, "edges_change", count_change(old.edges, new.edges));
    }
    if !same_com(old.com, new.com) {
        put(&mut o, "center_of_mass", new.com.map(|p| json!(p.map(round))));
    }
    if !same_box(old.bbox, new.bbox) {
        put(&mut o, "bbox", new.bbox.map(bbox_json));
    }
    if o.is_empty() {
        return None;
    }
    let mut out = Map::new();
    out.insert("name".into(), json!(name));
    out.extend(o);
    Some(Value::Object(out))
}

/// A rebuilt body whose other figures are all equal, with its material elsewhere: holes moved
/// apart evenly about its middle. Its inertia is worked out only then, on the geometry before and
/// after. `None` where it has not moved or has no exact inertia.
fn respread(name: &str, old: &Figures, new: &Figures, kept: Option<(&solidcraft_kernel::Body, &solidcraft_kernel::Body)>) -> Option<Value> {
    let (a, b) = kept?;
    if !old.closed || !new.closed || old.error.is_some() || new.error.is_some() || a.same(b) {
        return None;
    }
    let inertia = |body| solidcraft_kernel::measure_inertia(body).ok().flatten();
    let (p, q) = (inertia(a)?, inertia(b)?);
    let trace = (p[0][0] + p[1][1] + p[2][2]).abs().max((q[0][0] + q[1][1] + q[2][2]).abs());
    let moved = p.iter().flatten().zip(q.iter().flatten()).any(|(x, y)| (x - y).abs() > INERTIA_TOL * trace);
    moved.then(|| json!({"name": name, "inertia_changed": true}))
}

fn total_volume(bodies: &BTreeMap<String, Figures>) -> f64 {
    bodies.values().filter(|f| f.error.is_none()).filter_map(|f| f.volume).filter(|v| v.is_finite()).sum()
}
