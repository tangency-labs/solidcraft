//! Code on native histories, seeded plates, two-profile spline lofts and circular flanges.
//! Keep source in the document's existing generator metadata. Native snapshots then
//! own both sides. Never execute or import code found in a design's metadata.
use crate::doc::Document;
pub use craft_script::ts::history::{History, parse as parse_history};
pub use craft_script::ts::solid_code::Form;
use craft_script::ts::solid_code::Shape;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

mod assets;
pub mod hinge;
pub(crate) mod history;

/// Only a dispatch hint. Every operation on a history checks the static syntax.
pub fn is_history(text: &str) -> bool {
    fn trivia(mut rest: &str) -> &str {
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            if let Some(line) = rest.strip_prefix("//") {
                rest = line.split_once(['\r', '\n', '\u{2028}', '\u{2029}']).map_or("", |(_, tail)| tail);
            } else if let Some(block) = rest.strip_prefix("/*") {
                rest = block.split_once("*/").map_or("", |(_, tail)| tail);
            } else {
                return rest;
            }
        }
    }
    let Some(body) = trivia(text).strip_prefix("export").and_then(|v| trivia(v).strip_prefix("default")) else {
        return false;
    };
    let mut body = trivia(body);
    while let Some(rest) = body.strip_prefix('(') {
        body = trivia(rest);
    }
    body.starts_with("<history")
}

#[test]
fn history_dispatch_skips_comments_and_legacy_strings() {
    assert!(is_history("/** @jsxImportSource solidcraft */\nexport /*here*/ default (\n// nested\n (<history format=\"solidcraft/96\">"));
    assert!(!is_history("/* <history> */ export default model(params, () => <part />)"));
    assert!(!is_history("export default model(params, () => <part name={'<history>'} />)"));
}

const TAG: &str = "solidcraft-solid-code/2";
const UNSUPPORTED: &str = "Code can reflect numeric parameter defaults and the literal diameter of the seeded plate hole. Undo or build a separate design for other changes.";

pub fn source(doc: &Document) -> Option<&str> {
    let g = doc.container_generator.as_ref()?;
    (g.get("format")? == TAG).then_some(())?;
    g.get("source")?.as_str()
}

/// Discovery only. Reading and applying still require the verified source.
pub fn info(doc: &Document, pending: bool) -> Option<crate::schema::inspect::CodeInfo> {
    let source = source(doc)?;
    Some(crate::schema::inspect::CodeInfo { kind: if is_history(source) { "history" } else { "compact" }, source_bytes: source.len(), pending })
}

fn model(doc: &Document) -> Result<Value, String> {
    let projected;
    let doc = if !doc.links.is_empty() || doc.features.iter().any(|f| matches!(f.kind, crate::doc::FeatureKind::Import { .. })) {
        projected = assets::project(doc)?;
        &projected
    } else {
        doc
    };
    let mut v = serde_json::to_value(doc).map_err(|e| e.to_string())?;
    // Save As can change the file-derived design title. It is not a modeling input.
    let fields = v.as_object_mut().ok_or(UNSUPPORTED)?;
    fields.remove("name");
    // On open, visibility moves to the session. The history reader preserves it
    // separately while keeping the model fingerprint stable across that move.
    fields.remove("visibility");
    Ok(v)
}

fn signature(model: &Value, text: &str) -> Result<String, String> {
    let bytes = serde_json::to_vec(&(model, text)).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn checked(doc: &Document) -> Result<(&str, Value), String> {
    let text = source(doc).ok_or(UNSUPPORTED)?;
    let mut value = model(doc)?;
    let stored = doc.container_generator.as_ref().and_then(|g| g.get("sha256")).and_then(Value::as_str);
    // An older file may have been restamped by the native loader. Verify the
    // original pair exactly, keeping its revision until the first real edit.
    if stored == Some(signature(&value, text)?.as_str())
        || (is_history(text) && history::original_format(text, &mut value) && stored == Some(signature(&value, text)?.as_str()))
    {
        return Ok((text, value));
    }
    Err("Code and native document differ. Reopen a verified pair or build a separate design.".into())
}

pub fn verified(doc: &Document) -> Result<&str, String> {
    checked(doc).map(|r| r.0)
}

fn metadata(value: &Value, text: &str) -> Result<Value, String> {
    if text.len() > craft_script::ts::history::MAX_BYTES {
        return Err("Source exceeds the 64 MiB archive safety budget".into());
    }
    Ok(json!({"format":TAG,"source":text,"sha256":signature(value,text)?}))
}

fn scalar(expr: &str, unit: &str) -> Result<f64, String> {
    let raw = expr.trim();
    let n = raw.strip_suffix(unit).unwrap_or(raw).trim().parse::<f64>().map_err(|_| UNSUPPORTED)?;
    if !(0.0..=1e9).contains(&n) {
        return Err(UNSUPPORTED.into());
    }
    Ok(n)
}

fn match_form(value: &Value, text: &str) -> Result<Form, String> {
    let form = Form::parse(text).ok_or(UNSUPPORTED)?;
    let plate = form.plate.as_ref().ok_or(UNSUPPORTED)?;
    let features = value["features"].as_array().ok_or(UNSUPPORTED)?;
    let matches = match (plate.shape, features.as_slice()) {
        (Shape::Plate, [base, hole, row]) => {
            if let Some((_, d)) = &plate.diameter
                && scalar(hole["diameter"].as_str().ok_or(UNSUPPORTED)?, "mm")? != *d
            {
                return Err(UNSUPPORTED.into());
            }
            base["type"] == "box"
                && hole["type"] == "hole"
                && row["type"] == "pattern"
                && row["features"] == json!([hole["id"]])
                && row["pattern"]["type"] == "rectangular"
        }
        (Shape::Grip, [foot, rim, loft]) => {
            foot["type"] == "sketch"
                && rim["type"] == "sketch"
                && loft["type"] == "loft"
                && loft["sections"][0]["sketch"] == foot["id"]
                && loft["sections"][1]["sketch"] == rim["id"]
        }
        (Shape::Flange, [stock, bore, bolt, circle]) => {
            stock["type"] == "cylinder"
                && bore["type"] == "hole"
                && bolt["type"] == "hole"
                && circle["type"] == "pattern"
                && circle["features"] == json!([bolt["id"]])
                && circle["pattern"]["type"] == "circular"
        }
        _ => false,
    };
    if !matches || value["units"] != "mm" {
        return Err(UNSUPPORTED.into());
    }
    let params = value["params"].as_array().ok_or(UNSUPPORTED)?;
    if params.len() != form.fields.len() {
        return Err(UNSUPPORTED.into());
    }
    for (p, f) in params.iter().zip(&form.fields) {
        let unit = p["unit"].as_str().ok_or(UNSUPPORTED)?;
        if p["name"] != f.key
            || !matches!(unit, "mm" | "")
            || (unit != f.unit && !(unit == "mm" && f.unit.is_empty() && !f.integer))
            || scalar(p["expr"].as_str().ok_or(UNSUPPORTED)?, unit)? != f.value
        {
            return Err(UNSUPPORTED.into());
        }
    }
    Ok(form)
}

/// Only for a freshly compiled output and the immutable input used to produce it.
pub fn initial(doc: &Document, text: &str) -> Result<Value, String> {
    if doc.container_generator.is_some() {
        return Err("Preserve the existing generator metadata".into());
    }
    let native = model(doc)?;
    if is_history(text) {
        history::matches(text, &native)?;
    } else if let Some(index) = hinge::Index::parse(text) {
        hinge::validate(&native, &index)?
    } else {
        match_form(&native, text)?;
    }
    metadata(&native, text)
}

/// Mirror just the expected temporary rollback or appended parameters of a
/// native feature dialog. Its caller still compares every field, including the
/// derived text and digest, before accepting work on the original model.
pub(super) fn editor_revision(before: &Document, expected: &mut Document, visibility: &crate::Visibility) -> crate::Result<()> {
    if source(before).is_some_and(is_history) {
        let data = reflect(before, expected, "timeline.roll_to", visibility).map_err(crate::EngineError::Other)?;
        expected.container_generator = Some(data);
    }
    Ok(())
}

/// Called at the engine's pre-commit validation point. A refusal takes the ordinary
/// rollback route. Undo and redo already carry the appropriate metadata in the snapshot.
pub(crate) fn reflect(before: &Document, after: &Document, cmd: &str, visibility: &crate::Visibility) -> Result<Value, String> {
    let (text, mut expected) = checked(before)?;
    if matches!(cmd, "code.apply" | "code.enable") {
        verified(after)?;
        return after.container_generator.clone().ok_or_else(|| UNSUPPORTED.into());
    }
    if is_history(text) {
        return history::reflect(text, &expected, after, visibility);
    }
    if let Some(index) = hinge::Index::parse(text) {
        hinge::validate(&expected, &index)?;
        if cmd == hinge::PROMOTE {
            return hinge::promoted(after, &expected);
        }
        return hinge::reflect(text, &index, expected, &model(after)?, cmd);
    }
    let mut form = match_form(&expected, text)?;
    let next = model(after)?;
    let mut draft = text.to_owned();
    for (i, (old, new)) in before.params.iter().zip(&after.params).enumerate() {
        if old.expr != new.expr {
            let value = scalar(&new.expr, &new.unit)?;
            let id = form.fields.get(i).ok_or(UNSUPPORTED)?.id.clone();
            if !form.set(&mut draft, &id, value) {
                return Err(UNSUPPORTED.into());
            }
            expected["params"][i]["expr"] = json!(new.expr);
        }
    }
    let diameter = &next["features"][1]["diameter"];
    if expected["features"][1]["diameter"] != *diameter {
        let (span, _) = form.plate.and_then(|p| p.diameter).ok_or(UNSUPPORTED)?;
        let d = scalar(diameter.as_str().ok_or(UNSUPPORTED)?, "mm")?;
        if d <= 0.0 {
            return Err(UNSUPPORTED.into());
        }
        draft.replace_range(span, &d.to_string());
        expected["features"][1]["diameter"] = diameter.clone();
    }
    if expected != next {
        return Err(UNSUPPORTED.into());
    }
    match_form(&next, &draft)?;
    metadata(&next, &draft)
}

/// Translate a draft into one native undo step. Compact sources still require a
/// separate build for unsupported edits, including comment-only changes.
pub fn command(doc: &Document, draft: &str) -> Result<(&'static str, Value), String> {
    let (text, native) = checked(doc)?;
    if is_history(text) {
        let revision = signature(&native, text)?;
        return Ok(("code.apply", json!({"source":draft,"revision":revision})));
    }
    if let Some(index) = hinge::Index::parse(text) {
        return hinge::command(text, &index, &native, draft);
    }
    let mut original = match_form(&native, text)?;
    let proposed = Form::parse(draft).ok_or(UNSUPPORTED)?;
    let mut trial = text.to_owned();
    let mut changes = serde_json::Map::new();
    for (i, f) in proposed.fields.iter().enumerate() {
        let old = original.fields.get(i).ok_or(UNSUPPORTED)?;
        if old.id != f.id || old.key != f.key {
            return Err(UNSUPPORTED.into());
        }
        if old.value != f.value {
            if !original.set(&mut trial, &f.id, f.value) {
                return Err(UNSUPPORTED.into());
            }
            let unit = &doc.params.get(i).ok_or(UNSUPPORTED)?.unit;
            changes.insert(f.key.clone(), json!(format!("{} {}", f.value, unit).trim()));
        }
    }
    if !changes.is_empty() && trial == draft {
        return Ok(("parameters.change", json!({"changes":changes})));
    }
    if changes.is_empty()
        && let (Some((span, old)), Some((_, d))) = (original.plate.and_then(|p| p.diameter), proposed.plate.and_then(|p| p.diameter))
    {
        trial.replace_range(span, &d.to_string());
        if d != old && trial == draft {
            return Ok(("timeline.edit", json!({"feature":native["features"][1]["id"],"set":{"diameter":d.to_string()}})));
        }
    }
    Err("Apply either numeric defaults or the hole diameter in one step. Keep other edits with Save As and Build.".into())
}
