//! `import.recognize` (#3237): turns the features `inspect.recognize` offers into ordinary
//! SolidCraft features, so an imported body becomes editable instead of a dumb solid.
//!
//! This command is the applying half of the pair: `inspect.recognize` reads and changes nothing,
//! and an agent or a person chooses which candidates to accept; `import.recognize` rebuilds them.
//! Each hole is made the way a person would make it by hand: one `face.delete` fills every hole's
//! faces in the selected bodies (with `heal` and `grow`, which takes a blind hole's floor), then
//! one `solid.hole` per candidate drills the exact hole back with the recognized parameters. The
//! whole command is one undo step: the engine snapshots once, nested commands are covered by it,
//! and any refusal, including a failed validation, restores the design exactly.
//!
//! Validation is the same idea as a parity check on an import: the bodies' volumes, areas and
//! boxes must be what they were before (within a micrometre in a thousand), so a recognition that
//! misread a shape is refused instead of silently replacing the body with something else.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::ModelBody;

use super::CommandSpec;
use crate::params::{bad, bool_, string_list};
use crate::schema::recognize::{AppliedFeature, ApplyRecognize, ApplyRecognizeParams, Candidate, FeatureSpec, MAX_CANDIDATES};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<ApplyRecognizeParams> = TypedContract::new();

/// The share of a body's before-value the rebuilt body must match for volume, area and box.
const MATCH: f64 = 1e-6;

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("import.recognize", "Recognize Imported Features", crate::checked!("import.recognize", apply))
        .icon("import")
        .contract(&CONTRACT)
        .output(output_schema_for::<ApplyRecognize>)
        .params(
            "body?: name (default every solid body); kinds?: [hole, fillet] (default both); \
     candidates?: [ids from inspect.recognize] (default every offered candidate of the chosen kinds); validate?: bool (default true: the rebuilt \
     bodies must match the imported volume, area and box) → applied: [{id, body, feature (the new Hole or Fillet feature's id)}]; skipped: \
     [{id, body, reason}]; unchanged (true when nothing was applied); total. Rebuilds each chosen feature the ordinary way: one face.delete \
     of the candidates' faces (heal and grow), then one solid.hole or solid.fillet per candidate; one undo step; any failure or a failed \
     validation leaves the design unchanged",
        )];

/// One nested command, whose error the engine rolls the whole apply back for.
fn nested(s: &mut Session, id: &str, p: &Value) -> Result<Value> {
    let spec = super::find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
    spec.run_nested(s, p)
}

/// A body's volume, area and box, as the validation compares them.
struct Figure {
    volume: f64,
    area: f64,
    min: [f64; 3],
    max: [f64; 3],
}

fn figure(b: &ModelBody) -> Option<Figure> {
    let m = b.measure().ok()?;
    Some(Figure { volume: m.volume, area: m.area, min: [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z], max: [m.bbox.max.x, m.bbox.max.y, m.bbox.max.z] })
}

/// Whether `after` matches `before` to [`MATCH`]: relative for volume and area, and against each
/// box side (a body of 100 mm may move 0.0001 mm, not a millimetre).
fn matches(before: &Figure, after: &Figure) -> bool {
    let near = |a: f64, b: f64, scale: f64| (a - b).abs() <= scale.max(1.0) * MATCH;
    if !near(after.volume, before.volume, before.volume.abs()) || !near(after.area, before.area, before.area.abs()) {
        return false;
    }
    (0..3).all(|k| {
        let side = (before.max[k] - before.min[k]).abs().max((after.max[k] - after.min[k]).abs());
        near(after.min[k], before.min[k], side) && near(after.max[k], before.max[k], side)
    })
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "import.recognize";
    let only = super::recognize::only_body(cmd, p)?;
    let kinds = super::recognize::check_kinds(cmd, p)?;
    let wanted = match p.get("candidates") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let ids = string_list(cmd, p, "candidates")?;
            if ids.len() > MAX_CANDIDATES {
                return Err(bad(cmd, format!("at most {MAX_CANDIDATES} candidates")));
            }
            Some(ids)
        }
    };
    let validate = bool_(p, "validate").unwrap_or(true);
    let offers = super::recognize::offers(s, only, kinds, cmd)?;
    let chosen: Vec<&Candidate> = match &wanted {
        None => offers.candidates.iter().collect(),
        Some(ids) => {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                let c = offers
                    .candidates
                    .iter()
                    .find(|c| c.id == *id)
                    .ok_or_else(|| bad(cmd, format!("no candidate `{id}`: run inspect.recognize again")))?;
                out.push(c);
            }
            out
        }
    };
    if chosen.is_empty() {
        return serde_json::to_value(ApplyRecognize { applied: Vec::new(), skipped: Vec::new(), unchanged: true, total: 0 })
            .map_err(|e| EngineError::Other(e.to_string()));
    }
    let mut by_body: BTreeMap<&str, Vec<&Candidate>> = BTreeMap::new();
    for c in &chosen {
        by_body.entry(c.body.as_str()).or_default().push(c);
    }
    let state = s.model.state();
    let mut before: Vec<(String, Figure)> = Vec::new();
    for name in by_body.keys() {
        let b = state.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
        let f = figure(b).ok_or_else(|| bad(cmd, format!("body `{name}` cannot be measured, so the rebuild cannot be validated")))?;
        before.push((name.to_string(), f));
    }
    for (body, group) in &by_body {
        let mut faces: Vec<String> = Vec::new();
        for c in group {
            for f in &c.faces {
                if !faces.contains(f) {
                    faces.push(f.clone());
                }
            }
        }
        if faces.is_empty() {
            return Err(bad(cmd, format!("body `{body}`: a chosen candidate has no faces to delete")));
        }
        nested(s, "face.delete", &serde_json::json!({"faces": faces, "body": body, "heal": true, "grow": true}))?;
    }
    let mut applied = Vec::new();
    for c in &chosen {
        let r = match &c.spec {
            FeatureSpec::Hole(hs) => {
                let mut spec = serde_json::to_value(hs.as_ref()).map_err(|e| EngineError::Other(e.to_string()))?;
                spec["targets"] = serde_json::json!([c.body]);
                nested(s, "solid.hole", &spec)?
            }
            FeatureSpec::Fillet(fs) => {
                let params = serde_json::json!({"body": c.body, "edges": [fs.edge], "radius": &fs.radius, "tangent_chain": false});
                nested(s, "solid.fillet", &params)?
            }
        };
        let feature = r["feature"].as_u64().ok_or_else(|| bad(cmd, "the feature command returned no feature id"))?;
        applied.push(AppliedFeature { id: c.id.clone(), body: c.body.clone(), feature });
    }
    s.refresh();
    if validate {
        let state = s.model.state();
        for (name, was) in &before {
            let b = state.body(name).ok_or_else(|| bad(cmd, format!("body `{name}` went missing")))?;
            let now = figure(b).ok_or_else(|| bad(cmd, format!("body `{name}` cannot be measured after the rebuild")))?;
            if !matches(was, &now) {
                return Err(bad(
                    cmd,
                    format!(
                        "body `{name}` does not match after the rebuild: volume {} was {}, area {} was {}, box {:?}..{:?} was {:?}..{:?}; nothing was changed",
                        now.volume, was.volume, now.area, was.area, now.min, now.max, was.min, was.max
                    ),
                ));
            }
        }
    }
    let total = applied.len();
    serde_json::to_value(ApplyRecognize { applied, skipped: Vec::new(), unchanged: false, total }).map_err(|e| EngineError::Other(e.to_string()))
}
