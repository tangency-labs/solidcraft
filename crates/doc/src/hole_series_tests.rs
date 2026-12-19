use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{FeatureKind, HoleSeriesFace, HoleSeriesSource};

fn kind(v: Value) -> FeatureKind {
    serde_json::from_value(v).unwrap()
}

/// A series through a top plate, a spacer and a base block, from the points of a sketch.
fn sketch_series() -> Value {
    json!({
        "type": "hole_series",
        "source": {"type": "sketch_points", "points": {"sketch": 3, "ids": ["a", "b"], "flip": true}},
        "stages": [
            {"body": "TopPlate", "diameter": "6.6 mm", "hole": {"type": "counterbore", "cb_diameter": "11 mm", "cb_depth": "6.5 mm", "tip_angle": null}},
            {"body": "MidSpacer", "diameter": "6.6 mm", "depth": "8 mm"},
            {"body": "BaseBlock", "diameter": "5 mm", "depth": "12 mm", "thread": "M6", "thread_depth": "9 mm", "modeled": true}
        ]
    })
}

/// A series that follows two round holes of a master plate into two bodies below it.
fn faces_series() -> Value {
    json!({
        "type": "hole_series",
        "source": {"type": "cylinder_faces", "faces": [{"face": [5.0, 0.0, 1.0], "body": "LinearRail"}, {"face": [45.0, 0.0, 1.0]}], "flip": true},
        "stages": [
            {"body": "CarriagePlate", "diameter": "4.5 mm"},
            {"body": "BaseBlock", "diameter": "4.5 mm", "depth": "10 mm"}
        ]
    })
}

#[test]
fn a_hole_series_saves_unchanged_without_defaults_being_written() {
    for v in [sketch_series(), faces_series()] {
        let k = kind(v.clone());
        let mut want = v;
        // `tip_angle: null` is the default of a counterbore: it is not written.
        if let Some(h) = want.pointer_mut("/stages/0/hole").and_then(Value::as_object_mut) {
            h.remove("tip_angle");
        }
        // A stage with no hole shape saves the simple hole it reads as.
        for stage in want["stages"].as_array_mut().unwrap() {
            stage.as_object_mut().unwrap().entry("hole").or_insert(json!({"type": "simple"}));
        }
        assert_eq!(serde_json::to_value(&k).unwrap(), want);
    }
}

#[test]
fn a_hole_series_has_its_tags() {
    let k = kind(sketch_series());
    assert_eq!(k.kind_key(), "hole_series");
    assert_eq!(k.type_name(), "HoleSeriesFeature");
    assert_eq!(k.base_name(), "HoleSeries");
    assert_eq!(FeatureKind::type_name_to_kind_key("HoleSeriesFeature"), Some("hole_series"));
}

#[test]
fn a_hole_series_reads_its_source_and_stages() {
    let FeatureKind::HoleSeries { source, stages } = kind(faces_series()) else { panic!("not a hole series") };
    let HoleSeriesSource::CylinderFaces { faces, flip } = source else { panic!("not the round holes of a model") };
    assert!(flip);
    assert_eq!(faces.len(), 2);
    assert_eq!(faces[0].body.as_deref(), Some("LinearRail"));
    assert!(faces[1].body.is_none());
    assert_eq!(stages.iter().map(|s| s.body.0.as_str()).collect::<Vec<_>>(), ["CarriagePlate", "BaseBlock"]);
    assert!(stages[0].depth.is_none() && stages[1].depth.is_some());

    let FeatureKind::HoleSeries { source, stages } = kind(sketch_series()) else { panic!("not a hole series") };
    let HoleSeriesSource::SketchPoints { points } = source else { panic!("not sketch points") };
    assert_eq!(points.sketch.0, 3);
    assert_eq!(points.ids, ["a", "b"]);
    assert!(points.flip);
    assert!(stages[2].modeled && stages[2].thread.as_deref() == Some("M6"));
}

#[test]
fn every_length_of_every_stage_is_an_input_in_order() {
    let labels: Vec<String> = kind(sketch_series()).inputs().into_iter().map(|(label, e, _)| format!("{label} = {e}")).collect();
    assert_eq!(
        labels,
        [
            "Diameter = 6.6 mm",
            "Counterbore diameter = 11 mm",
            "Counterbore depth = 6.5 mm",
            "Diameter = 6.6 mm",
            "Depth = 8 mm",
            "Diameter = 5 mm",
            "Depth = 12 mm",
            "Thread depth = 9 mm",
        ]
    );
}

#[test]
fn the_sketch_is_a_reference_of_the_series() {
    let k = kind(sketch_series());
    assert_eq!(k.input_sketches(), [3]);
    assert!(kind(faces_series()).input_sketches().is_empty());
}

#[test]
fn renamed_bodies_are_followed_in_the_stages_and_the_picked_faces() {
    let renames = BTreeMap::from([
        ("TopPlate".to_string(), "Lid".to_string()),
        ("LinearRail".to_string(), "Rail".to_string()),
        ("BaseBlock".to_string(), "Base".to_string()),
    ]);
    let mut k = kind(sketch_series());
    k.remap_bodies(&renames);
    let FeatureKind::HoleSeries { stages, .. } = &k else { panic!("not a hole series") };
    assert_eq!(stages.iter().map(|s| s.body.0.as_str()).collect::<Vec<_>>(), ["Lid", "MidSpacer", "Base"]);

    let mut k = kind(faces_series());
    k.remap_bodies(&renames);
    let FeatureKind::HoleSeries { source: HoleSeriesSource::CylinderFaces { faces, .. }, stages } = &k else {
        panic!("not the round holes of a model")
    };
    assert_eq!(faces.iter().map(|f: &HoleSeriesFace| f.body.as_deref()).collect::<Vec<_>>(), [Some("Rail"), None]);
    assert_eq!(stages[1].body.0, "Base");
}

#[test]
fn the_picked_faces_are_face_points_and_move_with_the_feature() {
    let mut k = kind(faces_series());
    assert_eq!(k.face_points().len(), 2);
    assert_eq!(k.face_point_fields(), ["source.faces"]);
    // Each pick is looked up on its own body: the first on the rail, the second on any.
    assert_eq!(k.face_slot_body(0), Some("LinearRail"));
    assert_eq!(k.face_slot_body(1), None);
    // x → y → z → x, then (1, 2, 3): both picks move, each as the matrix moves a point.
    let m = [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [1.0, 2.0, 3.0, 1.0]];
    k.transform_geometry(&m);
    let moved = k.face_points();
    assert_eq!(moved[0], crate::apply_point(&m, solidcraft_kernel::api::Vec3::new(5.0, 0.0, 1.0)));
    assert_eq!(moved[1], crate::apply_point(&m, solidcraft_kernel::api::Vec3::new(45.0, 0.0, 1.0)));
    assert_ne!(moved[0], solidcraft_kernel::api::Vec3::new(5.0, 0.0, 1.0));
    // Sketch points pick no face.
    assert!(kind(sketch_series()).face_points().is_empty());
}

#[test]
fn a_design_with_a_hole_series_loads_back_the_same() {
    let mut d = crate::Document::new("Series");
    d.add_feature(kind(faces_series()), None).unwrap();
    let back = crate::format::read(&d.to_json()).unwrap();
    assert_eq!(back.features[0].kind, kind(faces_series()));
}
