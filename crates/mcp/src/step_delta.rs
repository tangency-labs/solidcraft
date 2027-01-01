//! `delta: true` on `execute`, `call_command` and `batch`: what one command did to the design, in
//! a few lines, so an agent working one step at a time can check each step before the next. In a
//! batch every step that keeps an undo step gets its own delta, and step N's "after" is step
//! N+1's "before", so a step costs one read of the design, not two. A server in step mode
//! (`Options::step_mode`) adds it unless a call says `delta: false`.
//!
//! In-process (`solidcraft-cli mcp --headless`) the session works the design out itself
//! (`solidcraft_engine::step_delta`): a body whose geometry is the very same as at the step before
//! keeps its figures, so a step measures only what it made or changed, and the failing features
//! come from the evaluation's own per-feature results. Bridged to the app, the design is read
//! through the same control methods the tools use:
//!
//! - every body's figures as `inspect.measure` gives them (volume, area, centre of mass, box, face and edge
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
//! warning, note or notice, each feature whose warning a parameter change gave or changed, and the
//! measure's notes on the bodies it touched). Two figures are
//! equal within the tolerance `batch` with `report: true` uses (`batch_report::REL_TOL`).
//!
//! A command that keeps no undo step (a read, a view change) changes no geometry, so it gets no
//! delta and costs nothing extra.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use solidcraft_engine::step_delta::{Failing, Figures, StepState};

use crate::backend::Backend;

/// The design before (or after) the command.
pub(crate) struct Snapshot(Arc<StepState>);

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

fn xyz(v: &Value) -> Option<[f64; 3]> {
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
                com: xyz(&body["center_of_mass"]),
                bbox: xyz(&body["bbox"]["min"]).zip(xyz(&body["bbox"]["max"])),
                error: body["error"].as_str().map(str::to_string),
                notes: body["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            };
            Some((name, figures))
        })
        .collect())
}

/// Every failing feature, from the timeline in summary; `None` when it could not be read.
fn read_failing(b: &mut dyn Backend) -> Option<BTreeMap<u64, Failing>> {
    let listed = b.call("document.inspect", json!({"measure": false, "timeline": "summary", "bodies": false})).ok()?;
    let timeline = listed["timeline"].as_array()?;
    Some(
        timeline
            .iter()
            .filter_map(|f| {
                let error = f["error"].as_str()?.to_string();
                Some((f["id"].as_u64()?, Failing { name: f["name"].as_str().unwrap_or("a feature").to_string(), error }))
            })
            .collect(),
    )
}

impl Snapshot {
    /// The design as it is now: worked out in the session when it runs in this process, else
    /// read through the control channel.
    pub(crate) fn take(b: &mut dyn Backend) -> Snapshot {
        if let Some(state) = b.step_state() {
            return Snapshot(state);
        }
        let bodies = read_bodies(b);
        Snapshot(Arc::new(StepState::read(bodies, read_failing(b))))
    }
}

/// Whether `note` in `command`'s reply names or holds a note (`note.add`, `drawing.note.add`,
/// `markup.*`) rather than telling the caller something about the command.
fn note_is_content(command: &str) -> bool {
    command.starts_with("markup.") || command.split('.').any(|part| part == "note")
}

/// The command's own warnings: `warning`, `note` and `notice.message` of its reply, then each
/// entry of `warnings`: a text as it is, and a feature's warning (`{feature, warning}`, as
/// `parameters.change` lists them) as `feature: warning`. A feature whose warning ended (`null`)
/// warns of nothing. Then `mate_warnings`, the joints a parameter change broke, and `failing_joints`,
/// those another change did, as `name: why`.
fn reply_warnings(command: &str, reply: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let note = if note_is_content(command) { &Value::Null } else { &reply["note"] };
    for v in [&reply["warning"], note, &reply["notice"]["message"]] {
        if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
            out.push(s.to_string());
        }
    }
    if let Some(list) = reply["warnings"].as_array() {
        out.extend(list.iter().filter_map(|w| match (w.as_str(), w["feature"].as_str(), w["warning"].as_str()) {
            (Some(s), _, _) => Some(s.to_string()),
            (None, Some(feature), Some(s)) => Some(format!("{feature}: {s}")),
            _ => None,
        }));
    }
    out.extend(reply["mate_warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
    if let Some(joints) = reply["failing_joints"].as_array() {
        out.extend(joints.iter().filter_map(|j| Some(format!("{}: {}", j["name"].as_str()?, j["why"].as_str()?))));
    }
    out
}

/// Newly failing features reported by a command's reply (`failing: [{feature, error}]` or
/// `batch`'s `[{name, error}]`), such as features after the timeline rollback marker that
/// `timeline.delete` checks on the whole history (#36073).
fn reply_failing(reply: &Value) -> Vec<String> {
    let Some(list) = reply["failing"].as_array() else { return Vec::new() };
    list.iter()
        .filter_map(|f| {
            let error = f["error"].as_str().filter(|e| !e.is_empty())?;
            let feature = match f.get("feature").or_else(|| f.get("name")) {
                None => "a feature",
                Some(v) => v.as_str().filter(|s| !s.is_empty())?,
            };
            Some(format!("{feature} fails: {error}"))
        })
        .collect()
}

/// The delta between `before` and the design as it is now, for a command whose reply is `reply`.
pub(crate) fn delta(b: &mut dyn Backend, command: &str, before: &Snapshot, reply: &Value) -> Value {
    between(command, before, &Snapshot::take(b), reply)
}

/// The delta from `before` to `after`, for `command` whose reply is `reply`: newly failing
/// features reported in `reply["failing"]` (such as ones past a rollback marker) are added to
/// `problems` without duplication, and the command's own warnings come before the measure's notes
/// on the bodies it touched.
pub(crate) fn between(command: &str, before: &Snapshot, after: &Snapshot, reply: &Value) -> Value {
    let mut d = before.0.delta(&after.0);
    let failing = reply_failing(reply);
    if !failing.is_empty()
        && let Some(list) = d.get_mut("problems").and_then(Value::as_array_mut)
    {
        let mut added = false;
        for problem in failing {
            let entry = Value::from(problem);
            if !list.contains(&entry) {
                list.push(entry);
                added = true;
            }
        }
        if added {
            d["valid"] = json!(false);
        }
    }
    let mut warnings = reply_warnings(command, reply);
    if !warnings.is_empty()
        && let Some(list) = d.get_mut("warnings").and_then(Value::as_array_mut)
    {
        warnings.extend(list.drain(..).filter_map(|v| v.as_str().map(str::to_string)));
        *list = warnings.into_iter().map(Value::from).collect();
    }
    d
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
        // #40563: a joint the change broke is a warning too, so a short step list keeps the step.
        assert_eq!(reply_warnings("parameters.change", &json!({"warnings": ["w"], "mate_warnings": ["joint"]})), ["w", "joint"]);
        let edited = json!({"feature": 5, "failing_joints": [{"joint": 9, "name": "Pin", "why": "the face no longer exists"}]});
        assert_eq!(reply_warnings("timeline.edit", &edited), ["Pin: the face no longer exists"]);
    }

    /// A parameter change lists the features whose warning it gave, changed or ended as
    /// `{feature, warning}` (#29849): a feature that warns now reaches the delta with its name, one
    /// whose warning ended does not, and a plain text in the same list is kept.
    #[test]
    fn a_parameter_change_s_feature_warnings_reach_the_delta() {
        let reply = json!({"warnings": [
            {"feature": "Block", "warning": "the profile crosses itself"},
            {"feature": "Hole1", "warning": null},
            "w"
        ]});
        assert_eq!(reply_warnings("parameters.change", &reply), ["Block: the profile crosses itself", "w"]);
    }

    /// In-process the session works the delta out itself, measuring only the bodies a step
    /// touched; bridged, it is read through `inspect.measure` and the timeline. Both must say the
    /// same of every step: a new body, a second one that the later steps leave alone, a hole in
    /// the first, a parameter change that makes the hole fail, and an undo.
    #[test]
    fn the_session_s_delta_is_the_one_read_through_the_control_channel() {
        let mut h = crate::tests::plain_headless();
        let read = |h: &mut crate::backend::Headless| Snapshot(Arc::new(StepState::read(read_bodies(h), read_failing(h))));
        let steps = [
            ("parameters.change", json!({"name": "depth", "expression": "10 mm"})),
            ("solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})),
            ("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]})),
            ("solid.hole", json!({"position": [10, 10, 10], "diameter": 5, "depth": "depth"})),
            ("parameters.change", json!({"name": "depth", "expression": "0 mm"})),
            ("edit.undo", json!({})),
        ];
        let (mut session_before, mut read_before) = (Snapshot::take(&mut h), read(&mut h));
        let mut deltas = Vec::new();
        for (command, params) in steps {
            let reply = h.call("engine.execute", json!({"command": command, "params": params})).unwrap_or_else(|e| panic!("{command}: {e}"));
            let (session_after, read_after) = (Snapshot::take(&mut h), read(&mut h));
            let d = between(command, &session_before, &session_after, &reply);
            assert_eq!(d, between(command, &read_before, &read_after, &reply), "{command}");
            assert!(d["bodies"].is_object() && d.get("unavailable").is_none(), "{command}: {d}");
            (session_before, read_before) = (session_after, read_after);
            deltas.push(d);
        }
        assert_eq!(
            deltas[3]["bodies"]["changed"].as_array().map(|c| c.iter().map(|b| b["name"].clone()).collect()),
            Some(vec![json!("Body1")]),
            "{}",
            deltas[3]
        );
        assert_eq!(deltas[4]["valid"], false, "{}", deltas[4]);
        assert!(deltas[4]["problems"][0].as_str().is_some_and(|p| p.starts_with("Hole1 fails")), "{}", deltas[4]);
        assert_eq!(deltas[5]["valid"], true, "{}", deltas[5]);
    }

    /// A failing feature reported in `reply["failing"]` that is absent from `delta.problems`
    /// (for example, a post-marker feature checked by `timeline.delete`) is appended and marks the
    /// delta invalid; malformed entries and empty errors are skipped, and a missing `feature`
    /// falls back to `"a feature"` (#36073).
    #[test]
    fn reply_failing_is_appended_to_problems_and_marks_delta_invalid() {
        let state = Snapshot(Arc::new(StepState::read(Ok(BTreeMap::new()), Some(BTreeMap::new()))));
        let reply = json!({"deleted": [1, 2], "failing": [
            {"feature": "Pat", "error": "missing body"},
            {"error": "no name"},
            {"feature": "", "error": "blank feature"},
            {"feature": 7, "error": "bad feature type"},
            {"feature": null, "error": "null feature"},
            {"feature": "Empty", "error": ""},
            "oops",
            {"feature": "Pat", "error": "missing body"}
        ]});
        let d = between("timeline.delete", &state, &state, &reply);
        assert_eq!(d["valid"], false, "{d}");
        assert_eq!(d["problems"], json!(["Pat fails: missing body", "a feature fails: no name"]), "{d}");
    }

    /// A failing feature already present in `delta.problems` (such as a non-rolled-back delete)
    /// is not duplicated when `reply["failing"]` reports the same failure (#36073).
    #[test]
    fn reply_failing_already_in_delta_problems_is_not_duplicated() {
        let before = Snapshot(Arc::new(StepState::read(Ok(BTreeMap::new()), Some(BTreeMap::new()))));
        let failing = BTreeMap::from([(3, Failing { name: "C".into(), error: "missing body Plate".into() })]);
        let after = Snapshot(Arc::new(StepState::read(Ok(BTreeMap::new()), Some(failing))));
        let reply = json!({"deleted": [1], "failing": [{"feature": "C", "error": "missing body Plate"}]});
        let d = between("timeline.delete", &before, &after, &reply);
        assert_eq!(d["valid"], false, "{d}");
        assert_eq!(d["problems"], json!(["C fails: missing body Plate"]), "{d}");
    }
}
