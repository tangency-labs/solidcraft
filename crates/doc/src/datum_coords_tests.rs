//! Named points and datums publish their coordinates to expressions (#34665).

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_sketch::{ConstraintKind, Sketch};

use crate::construct::{GeoRef, PointDef};
use crate::*;

/// A sketch on `plane` with a point at (`x`, `y`) held there by dimensions over the parameters
/// `px` and `py`, named `name`.
fn sketch_with_named_point(doc: &mut Document, plane: &str, name: &str) -> u64 {
    let mut sk = Sketch::new();
    let p = sk.add_point(Vec2::new(5.0, 5.0), None).unwrap();
    let dx = doc.new_model_param("px", "mm").unwrap();
    sk.add_constraint(ConstraintKind::DistanceX { p: 0, q: p, value: 5.0 }, Some(dx)).unwrap();
    let dy = doc.new_model_param("py", "mm").unwrap();
    sk.add_constraint(ConstraintKind::DistanceY { p: 0, q: p, value: 5.0 }, Some(dy)).unwrap();
    let id = sk.points[p].id.clone();
    let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: plane.into() }, sketch: sk }, None).unwrap();
    doc.set_point_name(s, &id, Some(name)).unwrap();
    s
}

fn evaluated(doc: &Document) -> Model {
    let mut m = Model::new();
    m.evaluate(doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    m
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn a_named_sketch_point_publishes_its_place_in_the_part_and_parameters_follow_it() {
    let mut doc = Document::new("head");
    doc.set_param("px", "20 mm", Some("mm"), None).unwrap();
    doc.set_param("py", "30 mm", Some("mm"), None).unwrap();
    // On the XZ plane the sketch's y runs along the part's Z.
    sketch_with_named_point(&mut doc, "XZ", "mount");
    doc.set_param("carriage_z", "50 mm + mount.z", Some("mm"), None).unwrap();
    let m = evaluated(&doc);
    let live = m.state().driven_params();
    let plane = Plane::named("XZ").unwrap();
    let want = plane.origin + plane.x * 20.0 + plane.y * 30.0;
    for (axis, v) in [("x", want.x), ("y", want.y), ("z", want.z)] {
        assert!(near(live[&format!("mount.{axis}")].v, v), "mount.{axis}: {live:?}");
    }
    let (vals, errs) = doc.param_values_with(Some(&live));
    assert!(near(vals["carriage_z"].v, 50.0 + want.z), "{vals:?} {errs:?}");

    // Moving the point moves what reads it.
    doc.set_param("py", "45 mm", Some("mm"), None).unwrap();
    let m = evaluated(&doc);
    let live = m.state().driven_params();
    let want = plane.origin + plane.x * 20.0 + plane.y * 45.0;
    assert!(near(doc.param_values_with(Some(&live)).0["carriage_z"].v, 50.0 + want.z));

    // The name is saved with the point, and a design read back publishes the same coordinates.
    let json = doc.to_json();
    assert!(json.contains("\"name\":\"mount\"") || json.contains("\"name\": \"mount\""));
    let back = Document::from_json(&json).unwrap();
    assert_eq!(back.published_points().len(), 1);
    assert!(near(evaluated(&back).state().driven_params()["mount.z"].v, want.z));
}

#[test]
fn a_construction_point_named_like_a_parameter_publishes_its_coordinates() {
    let mut doc = Document::new("head");
    let f = doc
        .add_feature(FeatureKind::ConstructionPoint { def: PointDef::At { point: GeoRef::Point { p: Vec3::new(0.0, 20.0, 30.0) } } }, Some("mount"))
        .unwrap();
    // A name with a space is not a parameter name, and a name the design gave is not the user's:
    // such points publish nothing.
    for name in ["Point 2", "Point3"] {
        doc.add_feature(FeatureKind::ConstructionPoint { def: PointDef::At { point: GeoRef::Point { p: Vec3::new(1.0, 1.0, 1.0) } } }, Some(name))
            .unwrap();
    }
    assert_eq!(doc.published_points().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["mount"]);
    doc.set_param("offset_y", "mount.y", Some("mm"), None).unwrap();
    let m = evaluated(&doc);
    let live = m.state().driven_params();
    assert!(near(live["mount.y"].v, 20.0) && near(live["mount.z"].v, 30.0), "{live:?}");
    assert!(near(doc.param_values_with(Some(&live)).0["offset_y"].v, 20.0));
    assert_eq!(doc.feature(f).unwrap().name, "mount");
}

#[test]
fn reading_a_coordinate_refuses_unknown_names_other_members_and_reads_before_the_point() {
    let mut doc = Document::new("head");
    doc.set_param("px", "20 mm", Some("mm"), None).unwrap();
    doc.set_param("py", "30 mm", Some("mm"), None).unwrap();
    let s = sketch_with_named_point(&mut doc, "XY", "mount");
    let m = evaluated(&doc);
    let live = m.state().driven_params();

    doc.set_param("a", "1 mm", Some("mm"), None).unwrap();
    let (_, errs) = doc.param_values_with(Some(&live));
    let check = |doc: &mut Document, e: &str| -> String {
        let mut d = doc.clone();
        match d.set_param("a", e, Some("mm"), None) {
            Err(e) => e.to_string(),
            Ok(()) => d.param_values_with(Some(&live)).1.get("a").cloned().unwrap_or_default(),
        }
    };
    assert!(!errs.contains_key("a"));
    let unknown = check(&mut doc, "nozzle.y");
    assert!(unknown.contains("no named point or datum `nozzle`"), "{unknown}");
    let w = check(&mut doc, "mount.w");
    assert!(w.contains("`x`, `y` or `z`, not `w`"), "{w}");

    // A name is unique, is a parameter name and is no sketch entity's id.
    assert!(doc.set_point_name(s, "p1", Some("2fast")).unwrap_err().to_string().contains("not a valid"));
    assert!(doc.set_point_name(s, "origin", Some("o")).is_err());
    let s2 = sketch_with_named_point_err(&mut doc);
    assert!(doc.set_point_name(s2, "p1", Some("mount")).unwrap_err().to_string().contains("already a point or datum named `mount`"));
    assert!(
        doc.set_point_name(s2, "p1", Some("l1")).is_err()
            || !doc.features.iter().any(|f| matches!(&f.kind, FeatureKind::Sketch { sketch, .. } if sketch.curves.iter().any(|c| c.id == "l1")))
    );

    // A sketch dimension of an earlier sketch may not read a later point: a forward reference.
    let mut early = Document::new("order");
    early.set_param("px", "20 mm", Some("mm"), None).unwrap();
    early.set_param("py", "30 mm", Some("mm"), None).unwrap();
    let mut sk = Sketch::new();
    let p = sk.add_point(Vec2::new(5.0, 5.0), None).unwrap();
    let d = early.new_model_param("10 mm", "mm").unwrap();
    sk.add_constraint(ConstraintKind::DistanceX { p: 0, q: p, value: 10.0 }, Some(d.clone())).unwrap();
    early.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    sketch_with_named_point(&mut early, "XY", "mount");
    let refused = early.set_param(&d, "mount.x", None, None).and_then(|()| early.check_driven_timeline());
    let err = refused.map(|()| early.param_values().1.get(&d).cloned().unwrap_or_default()).unwrap_or_else(|e| e.to_string());
    assert!(err.contains("forward reference") && err.contains("`mount.x`"), "{err}");
}

/// A second sketch with one unnamed point `p1`.
fn sketch_with_named_point_err(doc: &mut Document) -> u64 {
    let mut sk = Sketch::new();
    sk.add_point(Vec2::new(1.0, 1.0), None).unwrap();
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap()
}
