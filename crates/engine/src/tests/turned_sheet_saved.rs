//! A sheet turned part-way and thickened, with a sketch on one of its ends, in a design saved by
//! 0.76.0 (#43236): `F3:blend(F2:side:c1~3)` is the end face there, by where its edge lies.

use super::*;

/// Opened and rebuilt, by the build that numbers a new sheet's edges by its sweep, every face keeps
/// the name 0.76.0 gave it, the sketch keeps its end, and editing the sheet's feature doesn't change
/// how it numbers them.
#[test]
fn a_thickened_turned_sheet_saved_by_0_76_0_keeps_its_face_names() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thickened-turned-sheet-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let names = |s: &Session| {
        let mut names = solidcraft_doc::naming::face_names(s.model.state().body("Wall").unwrap()).to_vec();
        names.sort();
        names
    };
    let saved = ["F2:side:c1", "F3:blend(F2:side:c1~1)", "F3:blend(F2:side:c1~3)", "F3:inner(F2:side:c1)"];
    let on_its_end = |s: &Session, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{when}: {:?}", s.model.results);
        assert_eq!(names(s), saved, "{when}");
        let peg = s.model.state().body("Peg").unwrap().body.exact_bounds().unwrap();
        assert!((peg.min.y + 13.0).abs() < 1e-6 && (peg.max.y + 10.0).abs() < 1e-6, "{when}: {peg:?}");
    };
    on_its_end(&s, "opened");
    let mut rebuilt = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    on_its_end(&rebuilt, "rebuilt");
    run(&mut rebuilt, "parameters.change", json!({"name": "a", "expression": "85 deg"}));
    run(&mut rebuilt, "parameters.change", json!({"name": "a", "expression": "90 deg"}));
    on_its_end(&rebuilt, "turned and turned back");
}
