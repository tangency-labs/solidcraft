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

    // The name is saved on the sketch, by the point's id: 0.69 keeps a field it doesn't know there
    // and drops one inside a point. A design read back publishes the same coordinates.
    let json = doc.to_json();
    let saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    let sketch = saved["features"].as_array().unwrap().iter().find_map(|f| f.get("sketch")).unwrap();
    assert_eq!(sketch["point_names"], serde_json::json!({"p1": "mount"}), "{sketch}");
    assert!(sketch["points"].as_array().unwrap().iter().all(|p| p.get("name").is_none()), "{sketch}");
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
    assert!(w.contains("unknown parameter `mount.w`"), "spelled as a grouped parameter is: {w}");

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

fn construction_point(doc: &mut Document, name: &str, p: Vec3) -> Result<u64> {
    doc.add_feature(FeatureKind::ConstructionPoint { def: PointDef::At { point: GeoRef::Point { p } } }, Some(name))
}

#[test]
fn a_construction_point_never_shares_a_published_name_or_drops_one_that_is_read() {
    let mut doc = Document::new("head");
    doc.set_param("px", "20 mm", Some("mm"), None).unwrap();
    doc.set_param("py", "30 mm", Some("mm"), None).unwrap();
    sketch_with_named_point(&mut doc, "XY", "mount");
    // Two points publishing `mount.x` would leave expressions reading one of them silently.
    let err = construction_point(&mut doc, "mount", Vec3::new(1.0, 2.0, 3.0)).unwrap_err().to_string();
    assert!(err.contains("already a point or datum named `mount`"), "{err}");
    let top = construction_point(&mut doc, "top", Vec3::new(0.0, 0.0, 10.0)).unwrap();
    assert!(doc.construction_point_rename_problem(top, "lid").is_none(), "nothing reads `top` yet");
    assert!(doc.construction_point_rename_problem(top, "mount").unwrap().contains("already a point or datum named `mount`"));
    // A name that publishes nothing can't clash.
    assert!(doc.construction_point_rename_problem(top, "Top point").is_none());
    doc.set_param("lid_z", "top.z + 1 mm", Some("mm"), None).unwrap();
    let why = doc.construction_point_rename_problem(top, "lid").unwrap();
    assert!(why.contains("`top.z`"), "{why}");
    // A coordinate is renamed with its point, never as a parameter.
    let err = doc.rename_param("top.z", "lid").unwrap_err().to_string();
    assert!(err.contains("rename the point"), "{err}");
    assert_eq!(doc.param("lid_z").unwrap().expr, "top.z + 1 mm");
}

#[test]
fn a_coordinate_only_an_evaluation_places_still_has_the_rest_of_its_expression_checked() {
    let mut doc = Document::new("head");
    doc.set_param("px", "20 mm", Some("mm"), None).unwrap();
    doc.set_param("py", "30 mm", Some("mm"), None).unwrap();
    // A sketch on an offset plane is placed by the evaluation, not by the design alone.
    let mut sk = Sketch::new();
    let p = sk.add_point(Vec2::new(5.0, 5.0), None).unwrap();
    let dx = doc.new_model_param("px", "mm").unwrap();
    sk.add_constraint(ConstraintKind::DistanceX { p: 0, q: p, value: 5.0 }, Some(dx)).unwrap();
    let id = sk.points[p].id.clone();
    let plane = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "5 mm".into() };
    let s = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, None).unwrap();
    doc.set_point_name(s, &id, Some("mount")).unwrap();
    // Until then only its coordinates wait on it.
    assert!(doc.param_values().1.keys().all(|k| k.starts_with("mount.")), "{:?}", doc.param_values().1);

    doc.set_param("offset", "mount.z + 1 mm", Some("mm"), None).unwrap();
    let err = doc.set_param("both", "mount.x + nozzle.x", Some("mm"), None).unwrap_err().to_string();
    assert!(err.contains("no named point or datum `nozzle`"), "{err}");
    let err = doc.set_param("mixed", "mount.x + 1 deg", None, None).unwrap_err().to_string();
    assert!(err.contains("angle"), "{err}");
    // A length divided by a length has no unit, as it has for a point the design places.
    doc.set_param("ratio", "mount.x / (1 mm)", None, None).unwrap();
    assert_eq!(doc.param("ratio").unwrap().unit, "");
    // Every way of changing a parameter accepts it.
    doc.set_param("q", "1 mm", Some("mm"), None).unwrap();
    doc.change_params_atomic(&[("q".to_string(), "mount.y".to_string())]).unwrap();
    doc.change_param("q", "mount.x * 2", None, None).unwrap();
    let live = evaluated(&doc).state().driven_params();
    let (vals, errs) = doc.param_values_with(Some(&live));
    assert!(near(vals["offset"].v, 6.0) && near(vals["q"].v, 40.0) && near(vals["ratio"].v, 20.0), "{vals:?} {errs:?}");
}

#[test]
fn a_sketch_dimension_reaching_its_own_point_is_refused_whatever_the_names_are() {
    for other in ["a_measure", "z_measure"] {
        let mut doc = Document::new("head");
        let mut sk = Sketch::new();
        let p = sk.add_point(Vec2::new(5.0, 5.0), None).unwrap();
        let dx = doc.new_model_param("5 mm", "mm").unwrap();
        sk.add_constraint(ConstraintKind::DistanceX { p: 0, q: p, value: 5.0 }, Some(dx.clone())).unwrap();
        let a = sk.add_point(Vec2::new(0.0, 10.0), None).unwrap();
        let b = sk.add_point(Vec2::new(8.0, 10.0), None).unwrap();
        let l = sk.add_line_pts(a, b, None).unwrap();
        let c = sk.add_constraint(ConstraintKind::Length { l, value: 8.0 }, None).unwrap();
        sk.constraints.iter_mut().find(|k| k.id == c).unwrap().driven = true;
        let id = sk.points[p].id.clone();
        let s = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.set_driven_dimension_param(s, &c, Some(other)).unwrap();
        doc.set_point_name(s, &id, Some("mount")).unwrap();
        let refused = doc.change_param(&dx, &format!("{other} + mount.y"), None, None);
        let err = refused.map(|()| doc.driven_timeline_violations().0.get(&dx).cloned().unwrap_or_default()).unwrap_or_else(|e| e.to_string());
        assert!(err.contains("circular reference") && err.contains("mount.y"), "{other}: {err}");
    }
}

#[test]
fn a_sketch_points_own_ids_are_not_the_designs_named_points() {
    let mut doc = Document::new("head");
    // A construction point the user named `p2`, after a sketch whose point `p2` another point reads.
    let mut sk = Sketch::new();
    let a = sk.add_point(Vec2::new(4.0, 0.0), None).unwrap();
    let b = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let a_id = sk.points[a].id.clone();
    sk.points[b].exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some(format!("{a_id}.x * 2")), y: None }));
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    construction_point(&mut doc, &a_id, Vec3::new(1.0, 1.0, 1.0)).unwrap();
    assert!(doc.check_driven_timeline().is_ok(), "{:?}", doc.check_driven_timeline());
    assert!(!doc.referenced_names().contains(&format!("{a_id}.x")));
}

#[test]
fn what_a_parameter_drives_includes_the_features_that_read_a_point_it_moves() {
    let mut doc = Document::new("head");
    doc.set_param("px", "20 mm", Some("mm"), None).unwrap();
    doc.set_param("py", "30 mm", Some("mm"), None).unwrap();
    let s = sketch_with_named_point(&mut doc, "XY", "mount");
    // A later sketch with a point placed at the named point.
    let mut sk = Sketch::new();
    let p = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    sk.points[p].exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some("mount.x".into()), y: Some("mount.y".into()) }));
    let reader = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let unrelated = construction_point(&mut doc, "Point 9", Vec3::new(1.0, 1.0, 1.0)).unwrap();
    let drives = doc.features_using_param("px");
    assert!(drives.contains(&s) && drives.contains(&reader) && !drives.contains(&unrelated), "{drives:?}");
}
