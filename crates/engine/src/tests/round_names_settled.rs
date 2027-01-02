use super::*;
use crate::cmd::open_saved_model::Recheck;
use solidcraft_derive::json;

/// #36528: a design whose step has an older build's name for the top of a block, as a piece of the
/// round beside it, is changed while it is still rebuilt beside the window. The step gets the top's
/// name all the same, in the changed design and in the step to undo: the copy is the top of the
/// longer block, 48 x 30 mm², and undone that of the block as it was, 38 x 30 mm².
#[test]
fn a_design_changed_before_its_rebuild_ends_gets_the_names_of_today() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "long", "width": 30, "height": 10, "body_name": "Body1"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2}));
    let copy = json!({"faces": [[20, 15, 10]], "distance": 0, "body": "Body1", "body_name": "Copy", "name": "Copied"});
    run(&mut s, "surface.offset", copy);
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let copied = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Copied").unwrap();
    assert_eq!(copied["face_names"], json!(["F1:+z"]));
    copied["face_names"] = json!(["F2:blend(F1:+x|F1:+z)#3"]);
    doc["rounds_named_before"] = json!(true);

    let mut s = Session::new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    s.refresh();
    let copied = |s: &Session| s.doc.find_feature("Copied").unwrap().clone();
    let fails = |s: &Session| s.model.result(copied(s).id).unwrap().error.is_some();
    assert!(fails(&s), "the name finds nothing now");
    s.recheck = Recheck::start_named(s.doc.clone(), None, s.model.state(), s.validation());
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "50 mm"}));
    assert!(fails(&s) && s.rechecking());
    s.settle_recheck(true);
    let area = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Copy").unwrap().body).unwrap().area;
    assert!(!fails(&s) && copied(&s).face_names == ["F1:+z"], "{:?}", copied(&s).face_names);
    assert!((area(&s) - 48.0 * 30.0).abs() < 1e-6, "{}", area(&s));
    assert!(!s.doc.rounds_named_before && s.undo.iter().all(|step| !step.doc.rounds_named_before));
    run(&mut s, "edit.undo", json!({}));
    assert!(!fails(&s) && copied(&s).face_names == ["F1:+z"], "undone: {:?}", copied(&s).face_names);
    assert!((area(&s) - 38.0 * 30.0).abs() < 1e-6, "undone: {}", area(&s));
}
