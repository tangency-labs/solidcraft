//! `delta: true` on `execute`, `call_command` and `batch`: what one command did to the design, in
//! a few lines, so an agent working one step at a time can check each step before the next. In a
//! batch every step that keeps an undo step gets its own delta, and step N's "after" is step
//! N+1's "before", so a step costs one read of the design, not two. A server in step mode
//! (`Options::step_mode`) adds it unless a call says `delta: false`.
//!
//! The design is read before and after the command through the same control methods the tools
//! use, so it works headless and bridged to the app:
//!
//! - every body's figures as `inspect.measure` gives them (volume, area, box, face and edge
//!   counts, whether it encloses a volume). A body keeps its measure once worked out, so on a
//!   design measured at the previous step only the bodies the command made or changed are
//!   integrated again;
//! - every feature's error (`document.inspect`, timeline summary, nothing measured), so a step
//!   that leaves a later feature failing says so.
//!
//! The delta lists the bodies added, removed and changed, with each changed figure's new value
//! and its change; the design's body count and total volume and its change; `problems` (a body
//! that no longer encloses a volume, one that can no longer be measured, a feature that fails now
//! and did not before) with `valid` true when there are none; and `warnings` (the command's own
//! warning, note or notice, and the measure's notes on the bodies it touched). Two figures are
//! equal within the tolerance `batch` with `report: true` uses (`batch_report::REL_TOL`).
//!
//! A command that keeps no undo step (a read, a view change) changes no geometry, so it gets no
//! delta and costs nothing extra.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::backend::Backend;
use crate::batch_report::{ABS_TOL, Failures, REL_TOL};

type Xyz = [f64; 3];

/// One body as `inspect.measure` gave it.
#[derive(Clone, Debug, PartialEq)]
struct Figures {
    closed: bool,
    volume: Option<f64>,
    area: Option<f64>,
    faces: Option<u64>,
    edges: Option<u64>,
    bbox: Option<(Xyz, Xyz)>,
    /// Why it could not be measured.
    error: Option<String>,
    notes: Vec<String>,
}

/// The design before (or after) the command. A part that could not be read is `None`: the delta
/// then says what is missing (`unavailable`) instead of guessing.
pub(crate) struct Snapshot {
    bodies: Result<BTreeMap<String, Figures>, String>,
    failures: Failures,
}

/// Whether `delta` was asked for; `default` when the call does not say (true on a server in step
/// mode). Anything but `true` or `false` is refused before the command runs, so a typo never
/// builds a step that then goes unchecked.
pub(crate) fn wanted(a: &Map<String, Value>, default: bool) -> Result<bool, String> {
    match a.get("delta") {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err("delta: must be true or false".into()),
    }
}

/// Whether `command` can change geometry: every command that keeps an undo step, and any id the
/// registry does not know (a plugin's), which is measured rather than assumed harmless.
pub(crate) fn applies_to(command: &str) -> bool {
    solidcraft_engine::find_command(command).is_none_or(|spec| spec.undoable)
}

fn xyz(v: &Value) -> Option<Xyz> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

fn read_bodies(b: &mut dyn Backend) -> Result<BTreeMap<String, Figures>, String> {
    let m = b.call("engine.execute", json!({"command": "inspect.measure", "params": {}}))?;
    let list = m["bodies"].as_array().ok_or("inspect.measure gave no body list")?;
    Ok(list
        .iter()
        .filter_map(|body| {
            let name = body["name"].as_str()?.to_string();
            let figures = Figures {
                closed: body["closed"].as_bool().unwrap_or(false),
                volume: body["volume_mm3"].as_f64(),
                area: body["area_mm2"].as_f64(),
                faces: body["faces"].as_u64(),
                edges: body["edges"].as_u64(),
                bbox: xyz(&body["bbox"]["min"]).zip(xyz(&body["bbox"]["max"])),
                error: body["error"].as_str().map(str::to_string),
                notes: body["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            };
            Some((name, figures))
        })
        .collect())
}

impl Snapshot {
    pub(crate) fn take(b: &mut dyn Backend) -> Snapshot {
        Snapshot { bodies: read_bodies(b), failures: Failures::read(b) }
    }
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

fn total_volume(bodies: &BTreeMap<String, Figures>) -> f64 {
    bodies.values().filter(|f| f.error.is_none()).filter_map(|f| f.volume).filter(|v| v.is_finite()).sum()
}

/// Whether `note` in `command`'s reply names or holds a note (`note.add`, `drawing.note.add`,
/// `markup.*`) rather than telling the caller something about the command.
fn note_is_content(command: &str) -> bool {
    command.starts_with("markup.") || command.split('.').any(|part| part == "note")
}

/// The command's own warnings: `warning`, `note` and `notice.message` of its reply.
fn reply_warnings(command: &str, reply: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let note = if note_is_content(command) { &Value::Null } else { &reply["note"] };
    for v in [&reply["warning"], note, &reply["notice"]["message"]] {
        if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
            out.push(s.to_string());
        }
    }
    if let Some(list) = reply["warnings"].as_array() {
        out.extend(list.iter().filter_map(Value::as_str).map(str::to_string));
    }
    out
}

/// The delta between `before` and the design as it is now, for a command whose reply is `reply`.
pub(crate) fn delta(b: &mut dyn Backend, command: &str, before: &Snapshot, reply: &Value) -> Value {
    between(command, before, &Snapshot::take(b), reply)
}

/// The delta from `before` to `after`, for `command` whose reply is `reply`.
pub(crate) fn between(command: &str, before: &Snapshot, after: &Snapshot, reply: &Value) -> Value {
    let mut unavailable = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let mut warnings = reply_warnings(command, reply);
    let mut out = Map::new();
    match (&before.bodies, &after.bodies) {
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
                        if let Some(c) = changed(name, o, f) {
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
                    warnings.extend(f.notes.iter().filter(|n| old.get(name).is_none_or(|o| !o.notes.contains(n))).map(|n| format!("{name}: {n}")));
                }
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
    if !(before.failures.is_read() && after.failures.is_read()) {
        unavailable.push("features: the timeline could not be read, so a feature this step broke would go unseen".to_string());
    }
    for f in before.failures.newly_failing(&after.failures) {
        let name = f["name"].as_str().unwrap_or("a feature");
        let error = f["error"].as_str().unwrap_or("it fails");
        problems.push(format!("{name} fails: {error}"));
    }
    out.insert("valid".into(), json!(problems.is_empty() && unavailable.is_empty()));
    out.insert("problems".into(), json!(problems));
    out.insert("warnings".into(), json!(warnings));
    if !unavailable.is_empty() {
        out.insert("unavailable".into(), json!(unavailable));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A note's id or text in `note` is what the command made, not a warning about it.
    #[test]
    fn a_note_command_s_note_is_not_a_warning() {
        let reply = json!({"note": "n:3f", "warning": "w"});
        assert_eq!(reply_warnings("drawing.note.add", &reply), ["w"]);
        assert_eq!(reply_warnings("markup.add", &json!({"note": "fix the hole"})), Vec::<String>::new());
        assert_eq!(reply_warnings("solid.hole", &json!({"note": "measured from the entry face"})), ["measured from the entry face"]);
    }
}
