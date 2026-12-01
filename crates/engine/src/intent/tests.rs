//! The kinds API: a second kind needs one type and one registration, and no change to the
//! commands, the report, the overlay or the export hook.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::{Document, FabricationMode, IntentSetup, IntentValue};
use solidcraft_io::Format;

use super::{Ctx, Entry, ExportCopy, IntentKind, OverlayShape, Suggestion};
use crate::Session;

/// A test-only kind for CNC: one thing on every body, held by a made-up face name, which takes a
/// number for the CNC mode and says so when an export applies it.
struct Dummy;

impl IntentKind for Dummy {
    fn id(&self) -> &'static str {
        "dummy"
    }

    fn modes(&self) -> &'static [FabricationMode] {
        &[FabricationMode::Cnc]
    }

    fn value_modes(&self) -> &'static [FabricationMode] {
        &[FabricationMode::Cnc]
    }

    fn detect(&self, cx: &Ctx) -> Result<Vec<Suggestion>, String> {
        Ok(cx
            .state
            .bodies
            .iter()
            .map(|b| Suggestion {
                instance: b.name.clone(),
                body: b.definition_name().to_string(),
                target: vec!["Dummy:1".to_string()],
                faces: vec![0],
                variant: "thing".to_string(),
                at: Some([1.0, 2.0, 3.0]),
                radius_mm: None,
                data: Arc::new(()),
            })
            .collect())
    }

    fn overlay(&self, _: &Ctx, _: &Entry) -> Vec<OverlayShape> {
        vec![OverlayShape::Label { at: [1.0, 2.0, 3.0], text: "dummy".into() }]
    }

    fn apply_on_copy(&self, doc: &Document, setup: &IntentSetup, entries: &[&Entry], _: Format, copy: &mut ExportCopy) {
        let value = doc.manufacturing_intent.items.iter().find_map(|x| x.values.get(&setup.process));
        copy.warn(format!("dummy applied to {} with {value:?}", entries.len()));
    }
}

static DUMMY: Dummy = Dummy;

/// A test-only CNC kind that finds two things on each body and refuses one of them when applied,
/// as a kind does for an item the kernel would not keep valid: the other still applies.
struct Flaky;

impl IntentKind for Flaky {
    fn id(&self) -> &'static str {
        "flaky"
    }

    fn modes(&self) -> &'static [FabricationMode] {
        &[FabricationMode::Cnc]
    }

    fn detect(&self, cx: &Ctx) -> Result<Vec<Suggestion>, String> {
        Ok(cx
            .state
            .bodies
            .iter()
            .flat_map(|b| {
                ["Flaky:1", "Flaky:2"].into_iter().map(|face| Suggestion {
                    instance: b.name.clone(),
                    body: b.definition_name().to_string(),
                    target: vec![face.to_string()],
                    faces: vec![0],
                    variant: "thing".to_string(),
                    at: None,
                    radius_mm: None,
                    data: Arc::new(()),
                })
            })
            .collect())
    }

    fn overlay(&self, _: &Ctx, _: &Entry) -> Vec<OverlayShape> {
        Vec::new()
    }

    fn apply_on_copy(&self, _: &Document, _: &IntentSetup, entries: &[&Entry], _: Format, copy: &mut ExportCopy) {
        for e in entries {
            if e.target.first().is_some_and(|f| f == "Flaky:2") {
                copy.skip("flaky", e, "the body would not stay a valid solid with it".to_string());
            } else {
                copy.warn(format!("flaky applied to {}", e.target.join(",")));
            }
        }
    }
}

static FLAKY: Flaky = Flaky;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

#[test]
fn a_second_kind_registers_without_a_change_to_the_core() {
    super::register_for_test(&DUMMY);
    assert!(super::kind("dummy").is_some() && super::kind("print_bridge").is_some());
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    // In FDM the dummy has nothing to say; in CNC it is found by the generic commands.
    run(&mut s, "intent.setup.add", json!({"name": "Print", "process": "fdm"}));
    assert!(run(&mut s, "intent.detect", json!({}))["items"].as_array().is_some_and(Vec::is_empty));
    run(&mut s, "intent.setup.set", json!({"process": "cnc"}));
    let found = run(&mut s, "intent.detect", json!({"kind": "dummy"}));
    assert_eq!(found["items"][0]["kind"], "dummy", "{found}");
    assert_eq!(found["items"][0]["variant"], "thing", "{found}");
    // The generic set holds it by its face, takes its value for the mode it declared, and refuses
    // a value for a mode it did not.
    let r = run(&mut s, "intent.set", json!({"body": "Block", "face": "Dummy:1", "state": "on", "value": {"mode": "cnc", "number": 3.5}}));
    assert_eq!(r["item"]["state"], "on", "{r}");
    let item = s.doc.manufacturing_intent.items.first().expect("saved");
    assert_eq!((item.kind.as_str(), item.values.get(&FabricationMode::Cnc)), ("dummy", Some(&IntentValue::Number { value: 3.5 })));
    assert!(s.execute("intent.set", &json!({"body": "Block", "face": "Dummy:1", "value": {"mode": "fdm", "number": 1}})).is_err());
    // The overlay and the export hook reach it too.
    let world = s.world_state().expect("state");
    let shown = super::overlays(&s.doc, &world).expect("overlays");
    assert!(shown.items.iter().any(|o| o.kind == "dummy"));
    let mut copy = s.doc.painted(&world);
    let setup = s.doc.active_setup().cloned().expect("a setup");
    let added = super::apply_on_copy(&s.doc, &mut copy, &[], Format::ThreeMf, &setup).expect("applied");
    assert!(added.warnings.iter().any(|w| w.contains("dummy applied to 1")), "{:?}", added.warnings);
    // Not in the design file as geometry: the saved item is data.
    assert!(!serde_json::to_string(&*s.doc).unwrap_or_default().contains("Print bridge"));
}

#[test]
fn an_item_the_kind_refuses_is_left_out_alone_and_reported_and_the_rest_applies() {
    super::register_for_test(&FLAKY);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "intent.setup.add", json!({"name": "Mill", "process": "cnc"}));
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("mill.step");
    let r = run(&mut s, "intent.setup.export", json!({"path": path.to_string_lossy()}));
    assert!(path.exists(), "the file is written");
    let skipped = r["skipped"].as_array().cloned().unwrap_or_default();
    assert_eq!(skipped.len(), 1, "{r}");
    assert!(
        skipped[0]["kind"] == "flaky"
            && skipped[0]["target"][0] == "Flaky:2"
            && skipped[0]["reason"].as_str().is_some_and(|w| w.contains("valid solid")),
        "{r}"
    );
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("flaky applied to Flaky:1"))), "the other item applied: {r}");
    assert!(
        warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("Flaky:2") && w.contains("was not applied"))),
        "the refusal is reported: {r}"
    );
    assert_eq!(r["applied"], 1, "{r}");
}
