//! Bidirectional native feature history. No source-provided function is ever called.
//! The source describes the same inputs the normal design loader validates. The only
//! external resources available to a build are the components granted by the caller.
use super::{assets, is_history, metadata, model, source};
use crate::cmd::CommandSpec;
use crate::doc::Document;
use crate::schema::code::{Apply, Enable, Read, Revision, Source};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Session};
use craft_script::ts::history::{emit, parse, rewrite};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const ENABLE: TypedContract<Enable> = TypedContract::new();
const READ: TypedContract<Read> = TypedContract::new();
const APPLY: TypedContract<Apply> = TypedContract::new();

pub(crate) static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("code.enable", "Enable Code", crate::checked!("code.enable", enable))
        .icon("edit")
        .params("replace?: explicitly convert a compact code-based design to editable History. Returns revision.")
        .contract(&ENABLE)
        .output(output_schema_for::<Revision>),
    CommandSpec::new("code.source", "Read Code", crate::checked!("code.source", read))
        .icon("inspect")
        .params("Read the attached TSX and its revision. Does not run the source.")
        .doc_only()
        .read_only()
        .noundo()
        .contract(&READ)
        .output(output_schema_for::<Source>),
    CommandSpec::new("code.apply", "Apply Code", crate::checked!("code.apply", apply))
        .icon("finish_edit")
        .params(
            "source: editable History TSX, revision?: required on existing designs, assets?: granted component paths by filename. Returns revision.",
        )
        .contract(&APPLY)
        .output(output_schema_for::<Revision>),
];

fn guard(s: &Session) -> Result<(), String> {
    if s.read_only || s.provisional || s.active_sketch.is_some() || s.open_drawing.is_some() || s.moved_uncaptured() || s.forms_prototype.is_some() {
        return Err("Finish the current edit and use a writable design before applying code".into());
    }
    supported(&s.doc)
}

fn supported(doc: &Document) -> Result<(), String> {
    assets::check_carriers(doc)
}

fn read(s: &mut Session, p: &Value) -> crate::Result<Value> {
    crate::schema::read::<Read>("code.source", p)?;
    let source = super::verified(&s.doc).map_err(EngineError::Other)?;
    Ok(json!({"revision":revision(&s.doc)?, "source":source}))
}

fn revision(doc: &Document) -> crate::Result<&str> {
    doc.container_generator.as_ref().and_then(|g| g["sha256"].as_str()).ok_or_else(|| EngineError::Other("Enable Code on this design first".into()))
}

fn enable(s: &mut Session, p: &Value) -> crate::Result<Value> {
    let options = crate::schema::read::<Enable>("code.enable", p)?;
    guard(s).map_err(EngineError::Other)?;
    if s.doc.container_generator.is_some() && (!options.replace || is_history(super::verified(&s.doc).map_err(EngineError::Other)?)) {
        return Err(EngineError::Other(
            "This design already has a source. Preserve it or explicitly convert compact code to editable History.".into(),
        ));
    }
    let mut value = model(&s.doc).map_err(EngineError::Other)?;
    let native = value.clone();
    if !s.visibility.is_empty() {
        value["visibility"] = serde_json::to_value(&s.visibility).map_err(|e| EngineError::Other(e.to_string()))?;
    }
    let text = emit(&value).map_err(EngineError::Other)?;
    let data = metadata(&native, &text).map_err(EngineError::Other)?;
    s.doc_mut().container_generator = Some(data);
    Ok(json!({"revision":revision(&s.doc)?}))
}

fn without_visibility(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.remove("visibility");
    }
    value
}

// The native reader stamps the current format even for an unchanged model.
// These are the only two fields we can carry across a version boundary.
fn copy_format(from: &Value, to: &mut Value) {
    for key in ["format", "format_pending"] {
        if let Some(value) = from.get(key) {
            to[key] = value.clone();
        } else if let Some(fields) = to.as_object_mut() {
            fields.remove(key);
        }
    }
}

pub(super) fn original_format(text: &str, native: &mut Value) -> bool {
    let Ok(source) = parse(text) else { return false };
    let previous = without_visibility(source.document);
    copy_format(&previous, native);
    *native == previous
}

pub(super) fn matches(text: &str, native: &Value) -> Result<(), String> {
    if without_visibility(parse(text)?.document) != *native {
        return Err("History source and native design differ".into());
    }
    Ok(())
}

pub(super) fn reflect(text: &str, expected: &Value, after: &Document, visibility: &crate::Visibility) -> Result<Value, String> {
    supported(after)?;
    let mut actual = model(after)?;
    let old = parse(text)?.document;
    if !visibility.is_empty() {
        actual["visibility"] = serde_json::to_value(visibility).map_err(|e| e.to_string())?;
    }
    if old == actual {
        return metadata(&without_visibility(actual), text);
    }
    if without_visibility(old) != *expected {
        return Err("History is stale. Reopen the last verified version before editing.".into());
    }
    let next = rewrite(text, &actual)?;
    metadata(&without_visibility(actual), &next)
}

// Never accept an unknown attribute that serde would silently skip or a model the
// loader repaired. Identify the first divergent key without printing its contents.
fn difference(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (key, v) in x {
                let nested = format!("{path}.{key}");
                let Some(w) = y.get(key) else { return Some(nested) };
                if let Some(bad) = difference(v, w, &nested) {
                    return Some(bad);
                }
            }
            y.keys().find(|k| !x.contains_key(*k)).map(|k| format!("{path}.{k}"))
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            x.iter().zip(y).enumerate().find_map(|(i, (v, w))| difference(v, w, &format!("{path}[{i}]")))
        }
        (Value::Number(x), Value::Number(y)) if (x.is_f64() || y.is_f64()) && x.as_f64() == y.as_f64() => None,
        _ if a == b => None,
        _ => Some(path.to_owned()),
    }
}

fn fill_generated(input: &mut Value, native: &Value) {
    fn complete(from: &Value, to: &mut Value, fields: &[&str]) {
        for &k in fields {
            if to.get(k).is_none()
                && let Some(v) = from.get(k)
            {
                to[k] = v.clone();
            }
        }
    }
    complete(native, input, &["format_pending", "next_component_color_index"]);
    for (name, keys) in [("features", &["param_names", "body_names", "suppressed"][..]), ("params", &["model"][..])] {
        if let (Some(items), Some(values)) = (input[name].as_array_mut(), native[name].as_array()) {
            for (item, v) in items.iter_mut().zip(values) {
                complete(v, item, keys);
            }
        }
    }
}

fn validate_ids(doc: &mut Document, original: &Document) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    let mut next = doc.next_item_id().map_err(|e| e.to_string())?.max(original.next_id);
    for id in doc.features.iter().map(|f| f.id).chain(doc.components.iter().map(|c| c.id)).chain(doc.occurrences.iter().map(|o| o.id)) {
        if id == 0 || !ids.insert(id) {
            return Err(format!("Invalid or duplicate design ID {id}"));
        }
        next = next.max(id.checked_add(1).ok_or("Design ID overflow")?);
    }
    if doc.marker.is_some_and(|m| m > doc.features.len()) {
        return Err("History marker is beyond the last feature".into());
    }
    doc.next_id = next;
    Ok(())
}

fn apply(s: &mut Session, p: &Value) -> crate::Result<Value> {
    let options = crate::schema::read::<Apply>("code.apply", p)?;
    guard(s).map_err(EngineError::Other)?;
    if let Some(existing) = source(&s.doc) {
        if !is_history(existing) || options.revision.as_deref() != Some(revision(&s.doc)?) {
            return Err(EngineError::Other("Use the current History source and revision from code.source".into()));
        }
        super::verified(&s.doc).map_err(EngineError::Other)?;
    } else if options.revision.is_some()
        || s.doc.container_generator.is_some()
        || s.path.is_some()
        || !s.visibility.is_empty()
        || *s.doc != Document::new(&s.doc.name)
    {
        return Err(EngineError::Other("Start in an empty design or enable Code first".into()));
    }
    build(s, options).map_err(|msg| EngineError::BadParams { cmd: "code.apply".into(), msg })?;
    Ok(json!({"revision":revision(&s.doc)?}))
}

fn build(s: &mut Session, options: Apply) -> Result<(), String> {
    let mut input = parse(&options.source)?.document;
    input["name"] = Value::String(s.doc.name.clone());
    let raw = serde_json::to_string(&input).map_err(|e| e.to_string())?;
    let mut next = Document::from_json(&raw).map_err(|e| format!("Invalid History: {e}"))?;
    supported(&next)?;
    validate_ids(&mut next, &s.doc)?;
    next.next_id = next.next_id.max(s.issued_ids);
    // The counter is owned by the native allocator. Never let deleting a feature
    // make its ID available again, even when a user also edits next_id.
    input["next_id"] = json!(next.next_id);
    let canonical = serde_json::to_value(&next).map_err(|e| e.to_string())?;
    // A new declaration need not spell out generated dimension names or
    // bookkeeping. Compare every explicit field, including imported metadata.
    // Accept the reader's current stamp. Any migration that changed a model
    // field still fails the strict comparison below.
    if input["format"] != canonical["format"] || input["format_pending"] != canonical["format_pending"] {
        if crate::doc::format::says_newer(&raw) {
            return Err("Use a version of SolidCraft that understands this History format".into());
        }
        copy_format(&canonical, &mut input);
    }
    fill_generated(&mut input, &canonical);
    if let Some(path) = difference(&input, &canonical, "history") {
        return Err(format!("Unsupported or noncanonical value at {path}. No changes were applied."));
    }
    assets::bind(s, &mut next, &options.assets)?;
    let visibility = std::mem::take(&mut next.visibility);
    let mut desired = without_visibility(input);
    if let Some(map) = desired.as_object_mut() {
        map.remove("name");
    }
    s.visibility = visibility;
    s.doc = Arc::new(next);
    s.refresh();
    if let Some(f) = s.model.results.iter().find(|r| r.error.is_some()) {
        return Err(format!("History feature {} ({}): {}", f.id, f.name, f.error.as_deref().unwrap_or_default()));
    }
    s.pin_body_names();
    let mut value = model(&s.doc)?;
    // Body1, Body2, ... are assigned by the same allocator as for a UI edit.
    // A newly created or last removed body can change the reservation set.
    if let Some(names) = value.get("reserved_body_names") {
        desired["reserved_body_names"] = names.clone();
    } else if let Some(fields) = desired.as_object_mut() {
        fields.remove("reserved_body_names");
    }
    fill_generated(&mut desired, &value);
    if let Some(path) = difference(&desired, &value, "history") {
        return Err(format!("Rebuilding changed {path}. Verify its references before applying."));
    }
    let native = value.clone();
    if !s.visibility.is_empty() {
        value["visibility"] = serde_json::to_value(&s.visibility).map_err(|e| e.to_string())?;
    }
    let text = rewrite(&options.source, &value)?;
    let data = metadata(&native, &text)?;
    s.doc_mut().container_generator = Some(data);
    s.selection.clear();
    s.selection_all_bodies = false;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Session, command: &str, p: Value) -> Value {
        s.execute(command, &p).unwrap_or_else(|e| panic!("{command}: {e}"))
    }

    fn blank() -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name":"Base","body_name":"Base","length":40,"width":30,"height":8}));
        run(
            &mut s,
            "solid.fillet",
            json!({"body":"Base","edges":[[40,30,4],[0,30,4],[0,0,4],[40,0,4]],"radius":4,"tangent_chain":false,"name":"Round"}),
        );
        s
    }

    #[test]
    fn round_trip_feature_identity_and_radius() {
        let mut s = blank();
        assert!(source(&s.doc).is_none());
        let model_before = model(&s.doc).unwrap();
        run(&mut s, "code.enable", json!({}));
        let original = run(&mut s, "code.source", json!({}));
        let initial = original["source"].as_str().unwrap();
        assert_eq!(model(&s.doc).unwrap(), model_before);
        let annotated = initial.replace("<history ", "/* Keep me */ <history ");
        let mut clean = Session::default();
        run(&mut clean, "code.apply", json!({"source":annotated}));
        assert_eq!(model(&clean.doc).unwrap(), model_before);
        let id = clean.doc.features[1].id;
        let refs = clean.doc.features[1].edge_names.clone();
        assert_eq!(refs.len(), 4);
        run(&mut clean, "timeline.edit", json!({"feature":id,"set":{"radius":"3 mm"}}));
        let changed = run(&mut clean, "code.source", json!({}));
        let text = changed["source"].as_str().unwrap();
        assert!(text.contains("/* Keep me */"));
        assert_eq!(parse(text).unwrap().document["features"][1]["radius"], "3 mm");
        assert_eq!(clean.doc.features[1].edge_names, refs);
        let doc = clean.doc.clone();
        assert!(clean.execute("code.apply", &original).is_err());
        assert_eq!(clean.doc, doc);
        run(&mut clean, "edit.undo", json!({}));
        assert_eq!(super::super::verified(&clean.doc).unwrap(), annotated);
        run(&mut clean, "edit.redo", json!({}));
        assert_eq!(super::super::verified(&clean.doc).unwrap(), text);
        run(&mut clean, "code.apply", json!({"source":annotated,"revision":changed["revision"]}));
        assert_eq!(model(&clean.doc).unwrap(), model_before);
        assert_eq!(clean.doc.features[1].edge_names, refs);
    }

    #[test]
    fn old_history_requires_an_intact_pair_and_only_the_file_stamp_may_change() {
        let mut s = blank();
        run(&mut s, "code.enable", json!({}));
        let current = model(&s.doc).unwrap();
        let mut old = current.clone();
        old["format"] = json!("solidcraft/96");
        old["format_pending"] = json!(["canvas-height"]);
        assert_ne!(old, current);
        let text = format!("/* keep */\n{}", rewrite(source(&s.doc).unwrap(), &old).unwrap());
        let data = metadata(&old, &text).unwrap();
        s.doc_mut().container_generator = Some(data.clone());
        let read = run(&mut s, "code.source", json!({}));
        assert_eq!(read["source"], text);
        let mut wrong = s.doc.as_ref().clone();
        wrong.next_id += 1;
        assert!(super::super::verified(&wrong).is_err());
        s.doc_mut().container_generator.as_mut().unwrap()["sha256"] = json!("stale");
        assert!(s.execute("code.source", &json!({})).is_err());
        s.doc_mut().container_generator = Some(data);
        let draft = text.replace("radius=\"4\"", "radius=\"3\"");
        run(&mut s, "code.apply", json!({"source":draft,"revision":read["revision"]}));
        let applied = run(&mut s, "code.source", json!({}));
        let next = applied["source"].as_str().unwrap();
        assert!(next.contains("/* keep */"));
        assert_eq!(parse(next).unwrap().document["format"], current["format"]);
        assert_eq!(parse(next).unwrap().document["features"][1]["radius"], "3");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "code.source", json!({})), read);
        run(&mut s, "timeline.edit", json!({"feature":2,"set":{"radius":"2 mm"}}));
        let next = run(&mut s, "code.source", json!({}));
        assert!(next["source"].as_str().unwrap().contains("/* keep */"));
    }

    #[test]
    fn rejects_lossy_or_invalid_edits_before_committing() {
        let mut s = blank();
        let before = s.doc.clone();
        assert!(s.execute("code.apply", &json!({"source":"export default null"})).is_err());
        assert_eq!(s.doc, before);
        run(&mut s, "code.enable", json!({}));
        let current = run(&mut s, "code.source", json!({}));
        let text = current["source"].as_str().unwrap();
        let current_doc = s.doc.clone();
        let steps = s.undo.len();
        for bad in [
            text.replace("type=\"box\"", "type=\"box\" misspelled={true}"),
            text.replace("radius=\"4\"", "radius=\"-1\""),
            text.replace("id={2}", "id={1}"),
            format!("alert(1); {text}"),
        ] {
            assert_ne!(bad, text);
            let result = s.execute("code.apply", &json!({"source":bad,"revision":current["revision"]}));
            assert!(result.is_err(), "{result:?}");
            assert_eq!(s.doc, current_doc);
            assert_eq!(s.undo.len(), steps);
            assert_eq!(super::super::verified(&s.doc).unwrap(), text);
        }
    }

    #[test]
    fn source_and_native_order_suppression_and_visibility() {
        let mut s = Session::default();
        run(&mut s, "code.enable", json!({}));
        run(&mut s, "solid.box", json!({"name":"Base","body_name":"Base","length":40,"width":30,"height":8}));
        let original = run(&mut s, "code.source", json!({}));
        let minimal = original["source"].as_str().unwrap().replace(
            "</history>",
            r#"
    <feature id={2} name="Ball" type="sphere" center={[60,0,0]} radius="5" operation="new_body" />
  </history>"#,
        );
        run(&mut s, "code.apply", json!({"source":minimal,"revision":original["revision"]}));
        assert_eq!(s.doc.next_id, 3);
        assert_eq!(s.doc.features[1].param_names.len(), 1);
        let expanded = run(&mut s, "code.source", json!({}));
        let annotated = expanded["source"].as_str().unwrap();
        let mut changed = parse(annotated).unwrap().document;
        changed["features"].as_array_mut().unwrap().reverse();
        changed["features"][0]["suppressed"] = json!(true);
        run(&mut s, "code.apply", json!({"source":rewrite(annotated,&changed).unwrap(),"revision":expanded["revision"]}));
        assert_eq!(s.doc.features[0].id, 2);
        assert!(s.doc.features[0].suppressed);
        run(&mut s, "timeline.suppress", json!({"feature":2,"suppressed":false}));
        run(&mut s, "timeline.reorder", json!({"feature":2,"position":1}));
        run(&mut s, "timeline.rename", json!({"feature":2,"name":"Round"}));
        run(&mut s, "browser.visibility", json!({"items":["Base"],"visible":false}));
        let edited = run(&mut s, "code.source", json!({}));
        let shape = parse(edited["source"].as_str().unwrap()).unwrap().document;
        assert_eq!(shape["features"][1]["name"], "Round");
        assert_eq!(shape["features"][1]["suppressed"], false);
        assert!(!shape["visibility"].is_null());
        let mut replay = Session::default();
        run(&mut replay, "code.apply", json!({"source":edited["source"]}));
        assert_eq!(s.visibility, replay.visibility);
        run(&mut s, "timeline.delete", json!({"feature":2}));
        let remaining = run(&mut s, "code.source", json!({}));
        let text = remaining["source"].as_str().unwrap();
        assert_eq!(parse(text).unwrap().features.len(), 1);
        let mut value = parse(text).unwrap().document;
        value["features"] = json!([]);
        value.as_object_mut().unwrap().remove("visibility");
        run(&mut s, "code.apply", json!({"source":rewrite(text,&value).unwrap(),"revision":remaining["revision"]}));
        assert!(s.doc.features.is_empty());
        assert!(s.doc.next_id >= 3);
    }

    #[test]
    fn editing_a_sketch_before_other_features_restores_source_and_groups_undo() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Profile"}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[4,0],[4,3],[0,3],[0,0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"length":4,"width":3,"height":2}));
        run(&mut s, "code.enable", json!({}));
        let initial = run(&mut s, "code.source", json!({}));
        let count = s.undo.len();
        run(&mut s, "sketch.edit", json!({"sketch":1}));
        run(&mut s, "code.source", json!({}));
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(s.undo.len(), count);
        assert_eq!(run(&mut s, "code.source", json!({})), initial);
        run(&mut s, "sketch.edit", json!({"sketch":1}));
        run(&mut s, "sketch.point", json!({"point":[8,7]}));
        run(&mut s, "sketch.point", json!({"point":[6,5]}));
        run(&mut s, "sketch.finish", json!({}));
        let edited = run(&mut s, "code.source", json!({}));
        assert_ne!(initial, edited);
        assert_eq!(s.doc.marker, None);
        assert_eq!(s.undo.len(), count + 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "code.source", json!({})), initial);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(run(&mut s, "code.source", json!({})), edited);
        run(&mut s, "sketch.edit", json!({"sketch":1}));
        run(&mut s, "sketch.point", json!({"point":[20,40]}));
        run(&mut s, "sketch.cancel", json!({}));
        assert_eq!(run(&mut s, "code.source", json!({})), edited);
    }

    #[test]
    fn native_editor_validates_its_exact_rollback_and_applies_to_full_history() {
        let mut s = blank();
        run(&mut s, "solid.sphere", json!({"center":[80,0,0],"radius":2,"name":"Tail","body_name":"Tail"}));
        run(&mut s, "code.enable", json!({}));
        let initial = run(&mut s, "code.source", json!({}));
        let original = s.scratch();
        let undo = std::mem::take(&mut s.undo);
        run(&mut s, "timeline.roll_to", json!({"position":1}));
        s.undo = undo;
        let pinned = s.scratch();
        let commands = [("timeline.edit".into(), json!({"feature":2,"set":{"radius":"3 mm"}}))];
        let result = s.scratch().compute_editor_commands(&commands, &pinned, original.scratch()).unwrap();
        s.accept_commands(result).unwrap();
        let pair = run(&mut s, "code.source", json!({}));
        assert_eq!(pair["source"], initial["source"].as_str().unwrap().replace("radius=\"4\"", "radius=\"3 mm\""));
        assert_eq!(s.doc.marker, None);
        assert_eq!(s.doc.features.len(), 3);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "code.source", json!({})), initial);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(run(&mut s, "code.source", json!({})), pair);

        // Even a valid, comment-only revision is different from a marker change.
        let mut changed = pinned.scratch();
        let mut patch = run(&mut changed, "code.source", json!({}));
        patch["source"] = json!(format!("// revised\n{}", patch["source"].as_str().unwrap()));
        run(&mut changed, "code.apply", patch);
        assert!(changed.scratch().compute_editor_commands(&commands, &changed, original).is_err());
    }

    #[test]
    fn native_editor_keeps_new_parameters_when_cancelled_or_confirmed() {
        for cancel in [true, false] {
            let mut s = blank();
            run(&mut s, "code.enable", json!({}));
            let original = s.scratch();
            let undo = std::mem::take(&mut s.undo);
            run(&mut s, "timeline.roll_to", json!({"position":1}));
            s.undo = undo;
            let pinned = s.scratch();
            run(&mut s, "parameters.add", json!({"name":"rounding","unit":"mm","expression":"3 mm"}));
            if cancel {
                s.restore_editor(&pinned, original).unwrap();
            } else {
                let commands = [("timeline.edit".into(), json!({"feature":2,"set":{"radius":"rounding"}}))];
                let result = s.scratch().compute_editor_commands(&commands, &pinned, original).unwrap();
                s.accept_commands(result).unwrap();
            }
            assert_eq!(s.doc.marker, None);
            let pair = run(&mut s, "code.source", json!({}));
            let value = parse(pair["source"].as_str().unwrap()).unwrap().document;
            assert_eq!(value["params"][0]["name"], "rounding");
            assert_eq!(value["features"][1]["radius"], if cancel { "4" } else { "rounding" });
            if !cancel {
                run(&mut s, "edit.undo", json!({}));
            }
            run(&mut s, "edit.undo", json!({}));
            assert!(s.doc.params.is_empty());
            assert_eq!(s.doc.marker, None);
            run(&mut s, "code.source", json!({}));
        }
    }

    #[test]
    fn native_automatic_names_are_reflected_before_commit() {
        let mut s = Session::default();
        run(&mut s, "code.enable", json!({}));
        run(&mut s, "solid.box", json!({"length":4,"width":3,"height":2}));
        let pair = run(&mut s, "code.source", json!({}));
        let actual = parse(pair["source"].as_str().unwrap()).unwrap().document;
        assert_eq!(actual["features"][0]["body_names"][0], "Body1");
        assert_eq!(actual["reserved_body_names"][0], "Body1");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(run(&mut s, "code.source", json!({})), pair);
    }

    #[test]
    fn native_changes_and_expression_edits_move_together() {
        let mut s = Session::default();
        run(&mut s, "code.enable", json!({}));
        run(&mut s, "parameters.add", json!({"name":"stock","expression":"10 mm","unit":"mm"}));
        run(&mut s, "solid.box", json!({"name":"Base","body_name":"Base","length":40,"width":30,"height":"stock"}));
        let result = run(&mut s, "code.source", json!({}));
        let source = result["source"].as_str().unwrap();
        let mut value = parse(source).unwrap().document;
        assert_eq!(value["features"][0]["height"], "stock");
        value["params"][0]["expr"] = json!("12 mm");
        let draft = rewrite(source, &value).unwrap();
        run(&mut s, "code.apply", json!({"source":draft,"revision":result["revision"]}));
        let measures = run(&mut s, "inspect.measure", json!({}));
        let volume = measures["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 14400.).abs() < 1e-6);
        run(&mut s, "parameters.change", json!({"name":"stock","expression":"8 mm"}));
        let doc = parse(super::super::verified(&s.doc).unwrap()).unwrap().document;
        assert_eq!(doc["params"][0]["expr"], "8 mm");
        assert_eq!(doc["features"][0]["height"], "stock");
    }
}
