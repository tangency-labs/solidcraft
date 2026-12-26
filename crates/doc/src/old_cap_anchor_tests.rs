use crate::Document;
use solidcraft_geom::prelude::*;

/// Sketch1 (a stadium) and Extrude1, Sketch2 on Extrude1's bottom cap and Extrude2 joined from it,
/// then Sketch3 on the same cap, as 0.30.1 saved them (#13323): the attachments carry an
/// `extrude_cap` certificate, which the SMLib kernel's join no longer marks the cap with.
fn old_doc(edit: impl FnOnce(&mut serde_json::Value)) -> Document {
    let mut fixture: serde_json::Value = serde_json::from_str(include_str!("old_cap_anchor_fixture.json")).unwrap();
    edit(&mut fixture["features"]);
    let doc = Document {
        features: serde_json::from_value(fixture["features"].take()).unwrap(),
        params: serde_json::from_value(fixture["params"].take()).unwrap(),
        ..Document::default()
    };
    crate::format::read(&doc.to_json()).unwrap()
}

fn evaluate(doc: &Document) -> crate::Model {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    model
}

fn old_design(edit: impl FnOnce(&mut serde_json::Value)) -> crate::Model {
    evaluate(&old_doc(edit))
}

#[test]
fn the_name_does_not_rescue_a_cap_on_an_offset_body() {
    // Moved 5 mm along the cap's own plane: the plane and the saved point still match the body as
    // built, but the sketch would stay behind at the old place. It stays lost instead.
    let mut doc = old_doc(|_| {});
    let mut offset = crate::IDENTITY;
    offset[3][0] = 5.;
    doc.body_offsets.insert("Body1".into(), offset);
    let model = evaluate(&doc);
    assert!(model.result(5).unwrap().error.is_some(), "{:?}", model.result(5));
}

fn sketch3(features: &mut serde_json::Value) -> &mut serde_json::Value {
    features.as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Sketch3").unwrap()
}

#[test]
fn a_sketch_on_a_cap_that_a_join_left_uncertified_is_found_by_its_name() {
    let model = old_design(|_| {});
    for id in [1, 2, 3, 4, 5] {
        assert!(model.result(id).unwrap().error.is_none(), "feature {id}: {:?}", model.result(id).map(|r| (&r.name, &r.error)));
    }
    let state = model.state();
    let sketch = &state.sketch(5).expect("Sketch3 should be built").plane;
    // The plane the file saved: origin (0, 0, 0), x direction (-1, 0, 0), normal +Y.
    assert!(sketch.origin.len() < 1e-9, "{sketch:?}");
    assert!((sketch.x - cad_values::Vec3::new(-1.0, 0.0, 0.0)).len() < 1e-9, "{sketch:?}");
    assert!((sketch.normal() - cad_values::Vec3::new(0.0, 1.0, 0.0)).len() < 1e-9, "{sketch:?}");
}

#[test]
fn the_name_does_not_rescue_a_cap_that_is_not_where_the_sketch_was() {
    // The plane the sketch was attached in is 1 mm off the face the name finds now.
    let model = old_design(|features| {
        sketch3(features)["plane"]["plane"]["origin"] = serde_json::json!([0.0, 1.0, 0.0]);
    });
    assert!(model.result(5).unwrap().error.is_some(), "{:?}", model.result(5));
    // A name that is no longer a face of the body is not guessed either.
    let model = old_design(|features| {
        sketch3(features)["plane"]["name"] = serde_json::json!("F2:end");
    });
    assert!(model.result(5).unwrap().error.is_some(), "{:?}", model.result(5));
}

#[test]
fn an_uncertified_cap_in_the_same_occurrence_keeps_its_saved_plane() {
    let mut transform = crate::IDENTITY;
    transform[3][0] = 17.;
    same_occurrence_keeps_saved_plane(transform);
}

#[test]
fn an_uncertified_cap_in_a_rotated_occurrence_keeps_its_saved_plane() {
    // A rigid Z rotation by 8 degrees and translation by 17 mm. The rounded cos/sin
    // make inverse(frame) * frame differ from identity, though both paths name one frame.
    let c = 0.9902680687415704;
    let s = 0.13917310096006544;
    same_occurrence_keeps_saved_plane([[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [17., 0., 0., 1.]]);
}

fn same_occurrence_keeps_saved_plane(transform: crate::Mat) {
    let mut doc = old_doc(|_| {});
    let component = doc.add_component(Some("Part"), 0).unwrap();
    let occurrence = doc.occurrences.iter().find(|o| o.component == component).unwrap().id;
    // Put the existing join regression in a part, as in #9050. Both paths resolve to
    // the same frame; the occurrence's rigid placement cancels in source-to-author space.
    doc.occurrences.iter_mut().find(|o| o.id == occurrence).unwrap().transform = transform;
    let mut value = serde_json::to_value(&doc).unwrap();
    for feature in value["features"].as_array_mut().unwrap() {
        feature["component"] = component.into();
        if let Some(anchor) = feature["plane"].get_mut("anchor") {
            anchor["component"] = component.into();
            anchor["path"] = serde_json::json!([occurrence]);
            anchor["author_path"] = serde_json::json!([occurrence]);
        }
    }
    let doc = crate::format::read(&value.to_string()).unwrap();
    let model = evaluate(&doc);
    for id in 1..=5 {
        assert!(model.result(id).unwrap().error.is_none(), "{:?}", model.result(id));
    }
    // Same local plane as the root fixture: placing the occurrence cannot change
    // the sketch within its own part. The saved origin is zero and the normal is +Y.
    let state = model.state();
    let plane = &state.sketch(5).unwrap().plane;
    assert!(plane.origin.len() < 1e-9);
    assert!((plane.normal() - cad_values::Vec3::new(0., 1., 0.)).len() < 1e-9);
    // An in-plane body offset still cannot leave the attached sketch behind.
    let mut moved = doc.clone();
    let mut offset = crate::IDENTITY;
    offset[3][0] = 5.;
    moved.body_offsets.insert("Body1".into(), offset);
    assert!(evaluate(&moved).result(5).unwrap().error.is_some());
    let mut missing = doc.clone();
    missing.occurrences.retain(|o| o.id != occurrence);
    assert!(evaluate(&missing).result(5).unwrap().error.is_some());
}
