use super::*;
use serde_json::json;
use solidcraft_doc::FeatureKind;
use solidcraft_io::{read_design, write_design_container};

const PLATE: &str = include_str!("../../../docs/solidscript/examples/plate.solid");
const RAISE: &str = "raised = solid.offset_face(faces: [stock.top], distance: 2mm)";

fn reopen(rev: &Revision) -> Session {
    let data = rev.model.as_ref().or(rev.base.as_ref()).unwrap();
    let mut session = Session::new(read_design(data).unwrap());
    session.refresh();
    assert!(session.model.results.iter().all(|r| r.error.is_none()));
    session
}

fn volume(s: &Session, expected: f64) {
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let measure = state.bodies[0].measure().unwrap();
    assert_ne!(measure.measured_by, "mesh");
    assert!((measure.volume - expected).abs() < 1e-6, "{} expected {expected}", measure.volume);
}

#[test]
fn parametric_tracked_frozen_and_resumed() {
    let initial = apply(PLATE, None, Action::Build).unwrap();
    let mut session = reopen(&initial);
    volume(&session, 34560.0);
    session.execute("parameters.change", &json!({"name":"gauge","expression":"9 mm"})).unwrap();
    volume(&session, 38880.0);
    let edited = write_design_container(&session.doc).unwrap();
    let pulled = apply(PLATE, None, Action::Pull(&edited)).unwrap();
    assert_eq!(pulled.source, PLATE.replace("8mm", "9mm"));
    volume(&reopen(&pulled), 38880.0);

    let raised = apply(PLATE, None, Action::Track(RAISE)).unwrap();
    let s = reopen(&raised);
    assert_eq!(s.doc.features.len(), 2);
    assert!(matches!(s.doc.features[1].kind, FeatureKind::OffsetFace { .. }));
    volume(&s, 43200.0);
    let changed = apply(&raised.source, None, Action::Argument("raised", "distance", "3")).unwrap();
    volume(&reopen(&changed), 47520.0);
    assert_eq!(changed.readings[1].passed, Some(false));
    assert!(changed.source.contains("gauge = 8mm"));
    let thinner = apply(&raised.source, None, Action::Set("Plate.gauge", "7")).unwrap();
    volume(&reopen(&thinner), 38880.0);
    assert!(thinner.source.contains(RAISE));

    let collapsed = apply(&raised.source, None, Action::Collapse).unwrap();
    assert!(collapsed.model.is_none());
    assert!(!collapsed.source.contains("raised"));
    assert!(collapsed.source.contains("require minimum:"));
    let base = collapsed.base.as_deref();
    let frozen = reopen(&collapsed);
    volume(&frozen, 43200.0);
    assert_eq!(frozen.doc.features.len(), 1);
    assert!(matches!(frozen.doc.features[0].kind, FeatureKind::Import { .. }));
    assert!(frozen.doc.params.is_empty());
    let direct = apply(&collapsed.source, base, Action::Direct(RAISE)).unwrap();
    assert_ne!(direct.source, collapsed.source);
    assert!(!direct.source.contains("offset_face"));
    let result = reopen(&direct);
    assert_eq!(result.doc.features.len(), 1);
    volume(&result, 51840.0);
    let resumed = apply(&collapsed.source, base, Action::Track(RAISE)).unwrap();
    assert_eq!(resumed.base, collapsed.base);
    let result = reopen(&resumed);
    assert_eq!(result.doc.features.len(), 2);
    volume(&result, 51840.0);
    assert!(apply(&direct.source, base, Action::Build).is_err());
    assert!(apply(&direct.source, None, Action::Build).is_err());
    volume(&reopen(&initial), 34560.0);
}

#[test]
fn translate_face() {
    let moved = apply(PLATE, None, Action::Track("moved = solid.transform_face(face: stock.right, translate: [5mm, 0mm, 0mm])")).unwrap();
    volume(&reopen(&moved), 36000.0);
}

#[test]
fn checks_use_final_state_and_one_offs_are_read_only() {
    let results = check(PLATE, None, Some("area(stock) >= 10000mm2")).unwrap();
    assert_eq!(results.len(), 4);
    assert_eq!(results[0].passed, None);
    assert_eq!(results[1].passed, Some(true));
    assert_eq!(results[2].passed, Some(true));
    assert_eq!(results[3].passed, Some(true));
    let changed = PLATE.replace("8mm", "5mm");
    assert_eq!(check(&changed, None, None).unwrap()[2].passed, Some(false));
    let Err(e) = apply(&changed, None, Action::Build) else { panic!("failed requirement published") };
    assert!(e.contains("minimum"), "{e}");
    for bad in ["volume(stock) >= 1mm", "missing >= 3mm", "area(bogus)", "volume(stock); let x = 1", "file.save()"] {
        assert!(check(PLATE, None, Some(bad)).is_err(), "{bad}");
    }
    let retained = PLATE.replace("require minimum: volume(stock) >= 25920mm3", "require thickness: gauge >= 6mm");
    assert!(apply(&retained, None, Action::Collapse).is_err());
}

#[test]
fn rejects_unsafe_or_ambiguous_changes() {
    assert!(apply(PLATE, None, Action::Direct(RAISE)).is_err());
    for stmt in [
        "bad = file.save()",
        "bad = solid.offset_face(faces: [other.top], distance: 2mm)",
        "bad = solid.offset_face(faces: [stock.top, stock.top], distance: 2mm)",
        "bad = solid.offset_face(faces: [stock.top], distance: 2mm, ignored: true)",
        "bad = solid.offset_face(faces: [stock.top], distance: 2deg)",
        "bad = solid.transform_face(face: stock.left, translate: [5,2])",
        "bad = box(8mm, 4mm, 1mm)",
    ] {
        assert!(apply(PLATE, None, Action::Track(stmt)).is_err(), "{stmt}");
    }
    assert!(apply(PLATE, None, Action::Argument("stock", "2", "4")).is_err());
    assert!(apply(&format!("{PLATE}\nstudy Extra of Plate {{}}"), None, Action::Build).is_err());
    assert!(apply("solidscript 1\npart A { x = box(1,2,3); require x }", None, Action::Build).is_err());
}

#[test]
fn same_comparison_different_publication_rule() {
    let warning = PLATE.replace("8mm", "11mm");
    let blocking = warning.replace("check economy:", "require economy:");
    let preview = apply(&warning, None, Action::Build).unwrap();
    volume(&reopen(&preview), 47520.0);
    let a = &preview.readings[1];
    let b = &check(&blocking, None, None).unwrap()[1];
    assert_eq!(a.detail, b.detail);
    assert_eq!(a.passed, Some(false));
    assert_eq!(a.passed, b.passed);
    assert!(a.to_string().starts_with("WARN economy"));
    assert!(b.to_string().starts_with("FAIL economy"));
    let Err(e) = apply(&blocking, None, Action::Build) else { panic!("failed requirement published") };
    assert!(e.contains("FAIL economy"), "{e}");
}

#[test]
fn through_hole_survives_collapse() {
    let cut = "bore = solid.cylinder(radius: 3mm, height: 10mm, base: [0mm, 0mm, -1mm], operation: \"cut\")";
    let drilled = apply(PLATE, None, Action::Track(cut)).unwrap();
    let expected = 34560.0 - 72.0 * std::f64::consts::PI;
    volume(&reopen(&drilled), expected);
    let collapsed = apply(&drilled.source, None, Action::Collapse).unwrap();
    volume(&reopen(&collapsed), expected);
    assert_eq!(reopen(&collapsed).doc.features.len(), 1);
}

#[test]
fn tracked_rename_round_trips_without_source_ids() {
    let original = apply(PLATE, None, Action::Track(RAISE)).unwrap();
    let updated = original.snapshot().apply(Action::Rename("Plate.stock", "slab")).unwrap();
    assert_eq!(updated.source, original.source.replace("stock", "slab"));
    assert!(!updated.source.contains("@id"));
    let from_source = original.snapshot().apply(Action::Pull(updated.model.as_ref().unwrap())).unwrap();
    assert_eq!(from_source.source, updated.source);
    assert_eq!(from_source.identities, updated.identities);
    let mut wrong = reopen(&updated);
    wrong.doc_mut().features[0].body_names = vec!["other".into()];
    assert!(original.snapshot().apply(Action::Pull(&write_design_container(&wrong.doc).unwrap())).is_err());
    let old = reopen(&original);
    let new = reopen(&updated);
    assert_eq!(original.snapshot().faces().unwrap(), updated.snapshot().faces().unwrap());
    for feature in &old.doc.features {
        assert_eq!(feature.param_names, new.doc.feature(feature.id).unwrap().param_names);
    }
    assert_eq!(new.doc.feature(1).unwrap().name, "slab");
    let undo = updated.snapshot().apply(Action::Rename("slab", "stock")).unwrap();
    assert_eq!(undo.source, original.source);
    // The interim name is now retired, but the original feature and its
    // dimensions must still be in their original native slots.
    let restored = reopen(&undo);
    for feature in &old.doc.features {
        let current = restored.doc.feature(feature.id).unwrap();
        assert_eq!(current.name, feature.name);
        assert_eq!(current.param_names, feature.param_names);
    }
    assert!(undo.snapshot().apply(Action::Rename("raised", "slab")).is_err());
    let named = undo.snapshot().apply(Action::Rename("Plate", "Deck")).unwrap();
    assert!(named.source.contains("part Deck"));
    let built = named.snapshot().apply(Action::Build).unwrap();
    volume(&reopen(&built), 43200.0);

    let manual = Snapshot { text: &updated.source, ..original.snapshot() };
    assert!(manual.apply(Action::Build).is_err());
    let rebound = manual.apply(Action::Rebind("stock", "slab")).unwrap();
    assert_eq!(rebound.identities, updated.identities);
    assert!(manual.apply(Action::Rebind("raised", "slab")).is_err());
    assert!(manual.apply(Action::Pull(original.model.as_ref().unwrap())).is_err());
    let modified = original.source.clone() + "// revised\n";
    assert!(Snapshot { text: &modified, ..original.snapshot() }.apply(Action::Pull(original.model.as_ref().unwrap())).is_err());
}

#[test]
fn editor_rename_survives_native_rebuild_and_dependent_edit() {
    let original = apply(PLATE, None, Action::Track(RAISE)).unwrap();
    let mut edit = reopen(&original);
    edit.execute("timeline.rename", &json!({"feature":1,"name":"blank"})).unwrap();
    edit.execute("parameters.change", &json!({"name":"gauge","expression":"7 mm"})).unwrap();
    let bytes = write_design_container(&edit.doc).unwrap();
    let changed = original.snapshot().apply(Action::Pull(&bytes)).unwrap();
    assert_eq!(changed.path_change, Some(("Plate.stock".into(), "blank".into())));
    assert_eq!(changed.source, original.source.replace("stock", "blank").replace("8mm", "7mm"));
    volume(&reopen(&changed), 38880.0);
    let new = changed.snapshot().apply(Action::Argument("raised", "distance", "3")).unwrap();
    volume(&reopen(&new), 43200.0);
    assert_eq!(reopen(&new).doc.feature(1).unwrap().name, "blank");
    assert!(original.snapshot().apply(Action::Rename("stock", "raised")).is_err());
}

const RAIL: &str = include_str!("../../../docs/solidscript/examples/rail.solid");
const CASES: &str = include_str!("../../../docs/solidscript/examples/rail-cases.json");

#[test]
fn rail_fixture_uses_real_hole_axes_and_outer_walls() {
    let cases: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let original = apply(RAIL, None, Action::Build).unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let mut src = RAIL.to_owned();
        for (key, value) in case["params"].as_object().unwrap() {
            let number = solidscript_lab::split_quantity(value.as_str().unwrap()).unwrap().0;
            src = edit::set_literal(&src, &src, key, number).unwrap();
        }
        let snapshot = Snapshot { text: &src, ..original.snapshot() };
        let (input, session) = snapshot.open().unwrap_or_else(|e| panic!("{}: {e}", case["id"]));
        let readings = checks::evaluate(&input, &session, None).unwrap();
        let report = margin::measure(&session).unwrap();
        if case["id"] == "R1" {
            assert_eq!(readings[0].evidence["left"]["witness"]["side"], "right");
            assert_eq!(readings[0].evidence["left"]["witness"]["slot"], 4);
            assert!((readings[0].evidence["left"]["value"].as_f64().unwrap() - 5.0).abs() < 1e-6);
        }
        let persisted = snapshot::encode(&session).unwrap();
        let mut cold = Session::new(read_design(&persisted).unwrap());
        cold.refresh();
        let after = margin::measure(&cold).unwrap();
        assert_eq!(after.centers, report.centers);
        assert_eq!(after.margin, report.margin);
        let expected = case["x_mm"].as_array().unwrap();
        assert!((report.margin - case["margin_mm"].as_f64().unwrap()).abs() < 1e-6, "{}", case["id"]);
        assert!((report.diameter - 6.0).abs() < 1e-6);
        assert_eq!(report.centers.len(), expected.len());
        let mut centers = report.centers;
        centers.sort_by(|a, b| a[0].total_cmp(&b[0]));
        for (center, x) in centers.iter().zip(expected) {
            assert!((center[0] - x.as_f64().unwrap()).abs() < 1e-6 && center[1].abs() < 1e-6);
        }
        let target = case["volume_mm3"].as_f64().unwrap();
        assert!((session.model.state().bodies[0].measure().unwrap().volume - target).abs() < 1e-5);
        assert_eq!(readings[0].passed, Some(case["expected"] == "pass"), "{}: {}", case["id"], readings[0]);
        assert_eq!(readings[0].line, Some(19));
        assert_eq!(checks::enforce(&readings).is_ok(), case["expected"] == "pass");
    }
}

#[test]
fn row_rename_keeps_native_seed_pattern_and_driver() {
    let initial = apply(RAIL, None, Action::Build).unwrap();
    let longer = initial.snapshot().apply(Action::Set("span", "124")).unwrap();
    let report = margin::measure(&reopen(&longer)).unwrap();
    assert!((report.margin - 11.0).abs() < 1e-6);
    assert!((report.centers[0][0] + 48.0).abs() < 1e-6);
    let renamed = initial.snapshot().apply(Action::Rename("GuideRail.ports", "vents")).unwrap();
    assert!(renamed.source.contains("edge_margin(vents, stock)"));
    assert!(!renamed.source.contains("::seed"));
    let from_source = initial.snapshot().apply(Action::Pull(renamed.model.as_ref().unwrap())).unwrap();
    assert_eq!(from_source.source, renamed.source);
    assert_eq!(from_source.identities, renamed.identities);
    let mut wrong = reopen(&renamed);
    wrong.doc_mut().features[1].name = "unrelated::seed".into();
    assert!(initial.snapshot().apply(Action::Pull(&write_design_container(&wrong.doc).unwrap())).is_err());
    let mut edited = reopen(&renamed);
    let seed = &edited.doc.features[1];
    let pattern = &edited.doc.features[2];
    assert_eq!(seed.id, 2);
    assert_eq!(pattern.id, 3);
    assert!(matches!(pattern.kind, FeatureKind::Pattern { .. }));
    assert_eq!(pattern.name, "vents");
    edited.execute("parameters.change", &json!({"name":"bias","expression":"2 mm"})).unwrap();
    let bytes = write_design_container(&edited.doc).unwrap();
    let updated = renamed.snapshot().apply(Action::Pull(&bytes)).unwrap();
    assert!(updated.source.contains("bias = 2mm"));
    assert!((margin::measure(&reopen(&updated)).unwrap().margin - 7.0).abs() < 1e-6);
    let Err(near) = updated.snapshot().apply(Action::Set("bias", "2.0000001")) else { panic!("requirement was relaxed by the fixture tolerance") };
    assert!(near.contains("edge_land"), "{near}");
    let Err(message) = updated.snapshot().apply(Action::Set("bias", "4")) else { panic!("invalid rail published") };
    assert!(message.contains("edge_land") && message.contains("line 19"), "{message}");
    for (param, value) in [("qty", "2.5"), ("qty", "0"), ("pitch", "3"), ("bias", "23")] {
        assert!(updated.snapshot().apply(Action::Set(param, value)).is_err());
    }
    assert!(check(&RAIL.replace("port_d = 6mm", "port_d = -1mm"), None, None).is_err());
    assert!(updated.snapshot().check(Some("edge_margin(ports, stock)")).is_err());
}
