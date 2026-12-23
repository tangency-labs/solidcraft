use super::*;
use serde_json::json;
use solidcraft_doc::FeatureKind;
use solidcraft_io::{read_design, write_design_container};

const PLATE: &str = include_str!("../../../docs/solidscript/examples/plate.solid");
const RAISE: &str = "@id(20) raised = solid.offset_face(faces: [stock.top], distance: 2mm)";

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
