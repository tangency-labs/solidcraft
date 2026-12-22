//! `import.recognize` (#3237): turns the features `inspect.recognize` offers into ordinary
//! SolidCraft features, so an imported body becomes editable instead of a dumb solid.
//!
//! This command is the applying half of the pair: `inspect.recognize` reads and changes nothing,
//! and an agent or a person chooses which candidates to accept; `import.recognize` rebuilds them.
//! Each hole is made the way a person would make it by hand: deleting the candidate's faces
//! (`face.delete` with `heal` and `grow`, which takes a blind hole's floor), then one
//! `solid.hole` per candidate drills the exact hole back with the recognized parameters; a round
//! is one `solid.fillet` after its faces are deleted. Each candidate is rebuilt and validated on
//! its own; one that does not match its body is undone and reported in `skipped` while the
//! others stay. The whole command is one undo step: the engine snapshots once, nested commands
//! are covered by it, and any other refusal leaves the design unchanged.
//!
//! Validation is the same idea as a parity check on an import: after a candidate's rebuild the
//! affected body must have the same face count, volume, area and box it had before (within a
//! micrometre in a thousand), so a recognition that misread a shape is refused instead of
//! silently replacing the body with something else.

use std::collections::HashSet;

use serde_json::Value;
use solidcraft_doc::ModelBody;

use super::CommandSpec;
use crate::params::{bad, bool_, string_list};
use crate::schema::recognize::{AppliedFeature, ApplyRecognize, ApplyRecognizeParams, ApplySkipped, Candidate, FeatureSpec, MAX_CANDIDATES};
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
     candidates?: [ids from inspect.recognize] (default every offered candidate of the chosen kinds); validate?: bool (default true: each rebuilt \
     candidate must keep the body's face count and match its volume, area and box) → applied: [{id, body, feature (the new Hole or Fillet \
     feature's id)}]; skipped: [{id, body, reason}]; unchanged (true when nothing was applied); total. Rebuilds each chosen feature the \
     ordinary way, one at a time: face.delete of the candidate's faces (heal and grow), then one solid.hole or solid.fillet; a candidate \
     whose rebuilt body fails validation is undone and reported in skipped while the others stay; one undo step; any other failure leaves \
     the design unchanged",
        )];

/// One nested command, whose error the engine rolls the whole apply back for.
fn nested(s: &mut Session, id: &str, p: &Value) -> Result<Value> {
    let spec = super::find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
    spec.run_nested(s, p)
}

/// A body's face count, volume, area and box, as the validation compares them.
struct Figure {
    volume: f64,
    area: f64,
    faces: usize,
    min: [f64; 3],
    max: [f64; 3],
    sides: [f64; 3],
}

fn figure(b: &ModelBody) -> Option<Figure> {
    let m = b.measure().ok()?;
    Some(Figure {
        volume: m.volume,
        area: m.area,
        faces: m.faces,
        min: [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z],
        max: [m.bbox.max.x, m.bbox.max.y, m.bbox.max.z],
        sides: [m.bbox.side(0), m.bbox.side(1), m.bbox.side(2)],
    })
}

/// Whether `after` matches `before` to [`MATCH`]: the same face count, relative for volume and
/// area, and against each box side (a body of 100 mm may move 0.0001 mm, not a millimetre).
fn matches(before: &Figure, after: &Figure) -> bool {
    if before.faces != after.faces {
        return false;
    }
    let near = |a: f64, b: f64, scale: f64| (a - b).abs() <= scale.max(1.0) * MATCH;
    if !near(after.volume, before.volume, before.volume.abs()) || !near(after.area, before.area, before.area.abs()) {
        return false;
    }
    (0..3).all(|k| {
        let side = before.sides[k].abs().max(after.sides[k].abs());
        near(after.min[k], before.min[k], side) && near(after.max[k], before.max[k], side)
    })
}

/// Rebuild each chosen candidate on its own, validating each affected body after its rebuild;
/// a candidate that does not match is undone to its snapshot and reported in `skipped`.
fn apply_candidates(s: &mut Session, chosen: &[&Candidate], validate: bool, cmd: &str) -> Result<(Vec<AppliedFeature>, Vec<ApplySkipped>)> {
    let mut applied = Vec::new();
    let mut skipped = Vec::new();
    for c in chosen {
        if c.faces.is_empty() {
            return Err(bad(cmd, format!("body `{}`: a chosen candidate has no faces to delete", c.body)));
        }
        let before = {
            let state = s.model.state();
            let b = state.body(&c.body).ok_or_else(|| bad(cmd, format!("no body `{}`", c.body)))?;
            figure(b).ok_or_else(|| bad(cmd, format!("body `{}` cannot be measured, so the rebuild cannot be validated", c.body)))?
        };
        let snapshot = s.doc.clone();
        nested(s, "face.delete", &serde_json::json!({"faces": &c.faces, "body": &c.body, "heal": true, "grow": true}))?;
        let r = match &c.spec {
            FeatureSpec::Hole(hs) => {
                let mut spec = serde_json::to_value(hs.as_ref()).map_err(|e| EngineError::Other(e.to_string()))?;
                spec["targets"] = serde_json::json!([&c.body]);
                nested(s, "solid.hole", &spec)?
            }
            FeatureSpec::Fillet(fs) => {
                let params = serde_json::json!({"body": &c.body, "edges": [fs.edge], "radius": &fs.radius, "tangent_chain": false});
                nested(s, "solid.fillet", &params)?
            }
        };
        let feature = r["feature"].as_u64().ok_or_else(|| bad(cmd, "the feature command returned no feature id"))?;
        s.refresh();
        if validate {
            let state = s.model.state();
            let mismatch = match state.body(&c.body) {
                None => Some(format!("body `{}` went missing after the rebuild", c.body)),
                Some(b) => match figure(b) {
                    None => Some(format!("body `{}` cannot be measured after the rebuild", c.body)),
                    Some(after) if matches(&before, &after) => None,
                    Some(after) => Some(format!(
                        "body `{}` does not match after the rebuild: faces {} was {}, volume {} was {}, area {} was {}, box {:?}..{:?} was {:?}..{:?}",
                        c.body,
                        after.faces,
                        before.faces,
                        after.volume,
                        before.volume,
                        after.area,
                        before.area,
                        after.min,
                        after.max,
                        before.min,
                        before.max
                    )),
                },
            };
            if let Some(reason) = mismatch {
                s.restore_document(snapshot);
                skipped.push(ApplySkipped { id: c.id.clone(), body: c.body.clone(), reason });
                continue;
            }
        }
        applied.push(AppliedFeature { id: c.id.clone(), body: c.body.clone(), feature });
    }
    Ok((applied, skipped))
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
            let mut seen: HashSet<&str> = HashSet::with_capacity(ids.len());
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                if !seen.insert(id.as_str()) {
                    return Err(bad(cmd, format!("`candidates` lists `{id}` more than once")));
                }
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
    let (applied, skipped) = apply_candidates(s, &chosen, validate, cmd)?;
    let total = applied.len();
    let unchanged = applied.is_empty();
    serde_json::to_value(ApplyRecognize { applied, skipped, unchanged, total }).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn figure_with(faces: usize) -> Figure {
        Figure { volume: 100.0, area: 60.0, faces, min: [0.0; 3], max: [10.0; 3], sides: [10.0; 3] }
    }

    #[test]
    fn validation_refuses_a_face_count_change() {
        assert!(matches(&figure_with(6), &figure_with(6)));
        assert!(!matches(&figure_with(6), &figure_with(7)));
    }

    #[test]
    fn a_mismatched_candidate_is_undone_while_a_matching_one_is_kept() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 4}));
        run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 4}));
        let offers = super::super::recognize::offers(&s, None, super::super::recognize::Kinds { hole: true, fillet: false }, "import.recognize")
            .unwrap_or_else(|e| panic!("offers: {e}"));
        assert_eq!(offers.candidates.len(), 2);
        let good = &offers.candidates[0];
        let real = &offers.candidates[1];
        let spec = match &real.spec {
            FeatureSpec::Hole(h) => {
                let mut h = (**h).clone();
                h.diameter = "8 mm".into();
                FeatureSpec::Hole(Box::new(h))
            }
            _ => panic!("expected a hole candidate"),
        };
        let bad = Candidate {
            id: "hole:Plate:2-test".into(),
            kind: real.kind.clone(),
            body: real.body.clone(),
            faces: real.faces.clone(),
            spec,
            hole: None,
            warnings: Vec::new(),
        };
        let before = {
            let state = s.model.state();
            figure(state.body("Plate").unwrap_or_else(|| panic!("no Plate body"))).unwrap_or_else(|| panic!("Plate cannot be measured"))
        };
        let features_before = s.doc.features.len();
        let (applied, skipped) = apply_candidates(&mut s, &[good, &bad], true, "import.recognize").unwrap_or_else(|e| panic!("apply: {e}"));
        assert_eq!(applied.len(), 1, "{applied:?}");
        assert_eq!(applied[0].id, good.id);
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert_eq!(skipped[0].id, "hole:Plate:2-test");
        assert_eq!(skipped[0].body, "Plate");
        assert!(skipped[0].reason.contains("does not match after the rebuild"), "{}", skipped[0].reason);
        assert_eq!(s.doc.features.len(), features_before + 2, "only the kept candidate's delete and hole remain");
        let after = {
            let state = s.model.state();
            figure(state.body("Plate").unwrap_or_else(|| panic!("no Plate body"))).unwrap_or_else(|| panic!("Plate cannot be measured"))
        };
        assert!(matches(&before, &after), "the skipped candidate was undone");
        let holes = run(&mut s, "inspect.holes", json!({}));
        let holes = holes["holes"].as_array().cloned().unwrap_or_default();
        assert_eq!(holes.len(), 2, "{holes:?}");
        for h in &holes {
            assert!((h["diameter"].as_f64().unwrap_or(0.0) - 4.0).abs() < 1e-6, "{h}");
        }
    }
}
