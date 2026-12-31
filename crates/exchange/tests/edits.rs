//! The snapshot contract: the feature timeline, and edits (suppress, partition, face split).

mod common;

use std::f64::consts::PI;

use common::*;
use solidcraft_exchange::{
    AppliedEdit, BodyName, Curve, Direction, Edit, Error, FeatureId, FeatureKind, Mm, Operation, Options, Plane, Point, Surface, open, to_json,
};

fn plane(point: [f64; 3], normal: [f64; 3]) -> Plane {
    Plane::new(Point(point), Direction::new(normal).unwrap())
}

/// The timeline: a box that makes the body and a cylinder that cuts it, with their dimensions,
/// and the faces each made.
#[test]
fn features_list_their_kinds_dimensions_and_faces() {
    let s = snap_with(&holed_doc(), Vec::new()).unwrap();
    assert_eq!(s.features.len(), 2);
    let (block, hole) = (&s.features[0], &s.features[1]);
    assert_eq!(
        block.kind,
        FeatureKind::Box { operation: Operation::NewBody, corner: Some(Point([0.0; 3])), size: Some([Mm(20.0), Mm(20.0), Mm(10.0)]) }
    );
    assert_eq!(
        hole.kind,
        FeatureKind::Cylinder {
            operation: Operation::Cut,
            base: Some(Point([10.0, 10.0, -1.0])),
            axis: Some(Direction::Z),
            radius: Some(Mm(3.0)),
            height: Some(Mm(12.0))
        }
    );
    assert_eq!((block.kind_name.as_str(), hole.kind_name.as_str()), ("box", "cylinder"));
    assert!(hole.inputs.iter().any(|i| i.label == "Radius"));
    let body = &s.bodies[0];
    for f in [block, hole] {
        assert_eq!(f.bodies, vec![body.name.clone()]);
        assert!(!f.suppressed);
    }
    let made = |id: FeatureId| body.faces.iter().filter(|f| f.features.first() == Some(&id)).count();
    assert_eq!((made(block.id), made(hole.id)), (6, 1));
}

/// An extrude of a sliver on a spline, picked span by span, after a parameter changed how many
/// pieces of the spline bound it (`fixtures/spline-sliver.json`, built at `cal` = 6.08 mm, saved at
/// 6.83 mm): the snapshot lists the one profile the extrude builds, the sliver, found by the order
/// of its curves as the rebuild finds it, not every profile of the sketch. Its body is 2 mm of it.
#[test]
fn an_extrude_lists_the_profile_its_rebuild_finds() {
    let s = open(include_bytes!("fixtures/spline-sliver.json")).unwrap().snapshot(&Options::default().with_mass(true)).unwrap();
    let extrude = s.features.iter().find(|f| f.name == "E").unwrap();
    let FeatureKind::Extrude { sketch: Some(sketch), distance: Some(Mm(distance)), .. } = &extrude.kind else { panic!("{:?}", extrude.kind) };
    assert_eq!(sketch.profiles.len(), 1, "{:?}", sketch.profiles.iter().map(|p| (p.index, p.area)).collect::<Vec<_>>());
    let sliver = &sketch.profiles[0];
    let volume = s.bodies[0].mass.unwrap().volume;
    assert!((volume - distance * sliver.area).abs() < 1e-3 * volume, "{volume} mm³ from {} mm² by {distance} mm", sliver.area);
}

/// A cylinder's axis is its expressions evaluated and normalized, as the model builds it (#18836).
#[test]
fn a_cylinder_axis_is_its_expressions_evaluated() {
    let mut doc = holed_doc();
    let Some(solidcraft_doc::FeatureKind::Cylinder { base, axis, .. }) = doc.features.get_mut(1).map(|f| &mut f.kind) else { panic!("the cylinder") };
    *base = solidcraft_doc::point_expr(cad_values::Vec3::new(10.0, 10.0, 11.0));
    *axis = ["0".into(), "1 - 1".into(), "-2 * 3".into()];
    let s = snap_with(&doc, Vec::new()).unwrap();
    let FeatureKind::Cylinder { axis, .. } = &s.features[1].kind else { panic!("{:?}", s.features[1].kind) };
    assert_eq!(*axis, Direction::new([0.0, 0.0, -1.0]));
}

/// A mirror across the box's bottom face (a plane through z = 0, normal −Z) gives the reflection
/// with no translation, and the JSON writes that 0 as 0, not -0 (docs/formats/exchange-snapshot.md).
#[test]
fn a_mirror_through_the_origin_writes_no_negative_zero() {
    let mut doc = box_doc("20 mm");
    let bottom = cad_values::Plane { origin: cad_values::Vec3::new(5.0, 5.0, 0.0), x: cad_values::Vec3::X, y: cad_values::Vec3::new(0.0, -1.0, 0.0) };
    doc.add_feature(
        solidcraft_doc::FeatureKind::Mirror {
            features: Vec::new(),
            plane: solidcraft_doc::PlaneRef::Custom { plane: bottom },
            bodies: vec![solidcraft_doc::BodyName("Body1".into())],
            combine: false,
            placements: Vec::new(),
        },
        None,
    )
    .unwrap();
    let s = snap_with(&doc, Vec::new()).unwrap();
    let FeatureKind::Mirror { transform: Some(t), .. } = &s.features[1].kind else { panic!("{:?}", s.features[1].kind) };
    assert_eq!(t.0, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    let json = to_json(&s).unwrap();
    assert!(!json.contains("-0.0"), "a -0 in {}", serde_json::to_string(&s.features[1].kind).unwrap());
}

/// Suppressing the hole fills it: six planes, the full volume; the design itself keeps it.
#[test]
fn suppressing_a_feature_rebuilds_without_it() {
    let doc = holed_doc();
    let hole = snap_with(&doc, Vec::new()).unwrap().features[1].id;
    let s = snap_with(&doc, vec![Edit::Suppress(hole)]).unwrap();
    let b = &s.bodies[0];
    assert_eq!(b.faces.len(), 6);
    assert!((volume(b) - 4000.0).abs() < 1e-6, "{}", volume(b));
    assert!(b.faces.iter().all(|f| matches!(f.surface, Surface::Plane { .. })));
    assert!(s.features[1].suppressed && s.features[1].bodies.is_empty());
    let [AppliedEdit { edit, features, bodies, .. }] = s.edits.as_slice() else { panic!("{:?}", s.edits) };
    assert_eq!((edit, features.as_slice(), bodies.len()), (&Edit::Suppress(hole), &[hole][..], 0));
    // The same design without the edit still has its hole.
    assert_eq!(snap_with(&doc, Vec::new()).unwrap().bodies[0].faces.len(), 7);
    assert!(matches!(snap_with(&doc, vec![Edit::Suppress(FeatureId(999))]), Err(Error::NoFeature(FeatureId(999)))));
}

/// A partition at x = 5 cuts the plate in two (the hole stays whole in the second), each with a
/// cut face naming the partition's feature; a face split at x = 15 splits the top in two pieces
/// named after it and leaves the solid as it was.
#[test]
fn partitions_and_face_splits_are_named_after_their_features() {
    let doc = holed_doc();
    let whole = volume(&snap_with(&doc, Vec::new()).unwrap().bodies[0]);
    let cut = Edit::Partition { name: "Mid".into(), plane: plane([5.0, 0.0, 0.0], [1.0, 0.0, 0.0]), bodies: Vec::new() };
    let s = snap_with(&doc, vec![cut]).unwrap();
    assert_eq!(s.bodies.len(), 2, "{:?}", s.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let [edit] = s.edits.as_slice() else { panic!("{:?}", s.edits) };
    assert_eq!((edit.bodies.len(), edit.features.len()), (1, 1));
    let mut volumes: Vec<f64> = s.bodies.iter().map(volume).collect();
    volumes.sort_by(f64::total_cmp);
    assert!((volumes[0] - 1000.0).abs() < 1e-6, "{volumes:?}");
    // Each piece is meshed on its own, so the hole's facets (and their volume) differ a little.
    assert!((volumes[0] + volumes[1] - whole).abs() < 1.0, "{volumes:?} {whole}");
    assert!((whole - (4000.0 - PI * 9.0 * 10.0)).abs() < 1.0, "{whole}");
    for b in &s.bodies {
        assert!(b.closed);
        assert_eq!(b.faces.iter().filter(|f| f.features.first() == Some(&edit.features[0])).count(), 1, "{}: one cut face", b.name);
    }
    // The top, split at x = 15.
    let plain = snap_with(&doc, Vec::new()).unwrap();
    let top = plain.bodies[0].faces.iter().find(|f| matches!(f.surface, Surface::Plane { normal, .. } if normal.get()[2] > 0.5)).unwrap();
    let split = Edit::SplitFace {
        name: "Strip".into(),
        body: plain.bodies[0].name.clone(),
        face: top.name.clone(),
        plane: plane([15.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    };
    let s = snap_with(&doc, vec![split]).unwrap();
    let b = &s.bodies[0];
    assert_eq!(b.faces.len(), 8);
    let pieces = b.faces.iter().filter(|f| f.name.as_str().starts_with(&format!("{}#", top.name))).count();
    assert_eq!(pieces, 2, "{:?}", b.faces.iter().map(|f| &f.name).collect::<Vec<_>>());
    // The solid as it was, meshed again: the split top meets the hole's facets elsewhere.
    assert!((volume(b) - whole).abs() < 1.0, "{} {whole}", volume(b));
    assert!(
        b.edges.iter().any(|e| matches!(e.curve, Curve::Line { start, end } if (start.0[0] - 15.0).abs() < 1e-9 && (end.0[0] - 15.0).abs() < 1e-9))
    );
}

#[test]
fn hostile_edits_are_refused_without_panicking() {
    let doc = holed_doc();
    let x = plane([5.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    for (e, typed) in [
        (Edit::Partition { name: String::new(), plane: x, bodies: Vec::new() }, false),
        (Edit::Partition { name: "P".into(), plane: Plane::new(Point([f64::NAN, 0.0, 0.0]), Direction::X), bodies: Vec::new() }, false),
        (Edit::Partition { name: "B".into(), plane: x, bodies: vec![BodyName::from("Nope")] }, true),
        (Edit::SplitFace { name: "S".into(), body: "Nope".into(), face: "F1:+z".into(), plane: x }, true),
        (Edit::SplitFace { name: "S".into(), body: "Body1".into(), face: "nope".into(), plane: x }, true),
        (Edit::Suppress(FeatureId(u64::MAX)), true),
    ] {
        let r = snap_with(&doc, vec![e.clone()]);
        assert!(r.is_err(), "{e:?}");
        if typed {
            assert!(matches!(r, Err(Error::NoBody(_) | Error::NoFace { .. } | Error::NoFeature(_))), "{e:?}: {r:?}");
        }
    }
    assert!(matches!(snap_with(&doc, vec![Edit::Suppress(FeatureId(1)); solidcraft_exchange::MAX_EDITS + 1]), Err(Error::Limit(_))));
    // A plane that misses every body cuts nothing.
    let miss = Edit::Partition { name: "Far".into(), plane: plane([500.0, 0.0, 0.0], [1.0, 0.0, 0.0]), bodies: Vec::new() };
    let s = snap_with(&doc, vec![miss]).unwrap();
    assert_eq!((s.bodies.len(), s.edits[0].features.len()), (1, 0));
    // The JSON form; a zero normal is no direction.
    let edits: Vec<Edit> =
        serde_json::from_str(r#"[{"suppress": 2}, {"partition": {"name": "Mid", "plane": {"point": [5, 0, 0], "normal": [2, 0, 0]}}}]"#).unwrap();
    assert_eq!(edits, vec![Edit::Suppress(FeatureId(2)), Edit::Partition { name: "Mid".into(), plane: x, bodies: Vec::new() }]);
    for bad in [
        "{",
        r#"[{"explode": 1}]"#,
        r#"[{"suppress": -1}]"#,
        r#"[{"partition": {"name": "x"}}]"#,
        r#"[{"partition": {"name": "x", "plane": {"point": [0, 0, 0], "normal": [0, 0, 0]}}}]"#,
        r#"[{"suppress": 1, "extra": 2}]"#,
    ] {
        assert!(serde_json::from_str::<Vec<Edit>>(bad).is_err(), "{bad}");
    }
    // Edits give the same bytes every time.
    let cut = Edit::Partition { name: "Mid".into(), plane: x, bodies: Vec::new() };
    let design = open(&bytes(&doc)).unwrap();
    let options = solidcraft_exchange::Options::default().with_edits(vec![cut]);
    assert_eq!(to_json(&design.snapshot(&options).unwrap()).unwrap(), to_json(&design.snapshot(&options).unwrap()).unwrap());
}

/// The hole's diameter, kept as a measurement, is the length of a later box: the numbers are there
/// although nothing but the design is loaded, and they follow the hole when a parameter moves it.
#[test]
fn a_kept_measurement_drives_a_later_feature() {
    let mut doc = holed_doc();
    let hole = doc.features[1].id;
    doc.set_param("Bore", "3", Some("mm"), None).unwrap();
    match &mut doc.features[1].kind {
        solidcraft_doc::FeatureKind::Cylinder { radius, .. } => *radius = "Bore".into(),
        other => panic!("{other:?}"),
    }
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let plate = &state.bodies[0];
    let on_wall = cad_values::Vec3::new(13.0, 10.0, 5.0);
    let (wall, _) = plate.body.nearest_face(on_wall).map(|(d, f)| (f, d)).unwrap();
    let item = solidcraft_doc::measurements::MeasuredItem {
        kind: "face".into(),
        body: plate.name.clone(),
        maker: plate.feature,
        name: solidcraft_doc::naming::face_names(plate)[wall].clone(),
        at: Some(on_wall.into()),
        ..Default::default()
    };
    doc.measurements.push(solidcraft_doc::measurements::KeptMeasurement {
        id: solidcraft_doc::ids::ObjectId::numbered(900),
        name: "Hole".into(),
        value: "diameter".into(),
        items: vec![item],
        about: None,
        param: Some("Hole".into()),
        after: Some(hole),
        show_callout: false,
        callout_position: None,
    });
    doc.add_feature(
        solidcraft_doc::FeatureKind::Box {
            corner: solidcraft_doc::point_expr(cad_values::Vec3::new(50.0, 0.0, 0.0)),
            length: "2 * Hole".into(),
            width: "10".into(),
            height: "5".into(),
            operation: solidcraft_doc::Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    let design = open(&bytes(&doc)).unwrap();
    let length = |options: &Options| {
        let (lo, hi) = bbox(&design.snapshot(options).unwrap().bodies[1]);
        hi[0] - lo[0]
    };
    assert!((length(&Options::default()) - 12.0).abs() < 1e-9);
    let wider = Options::default().with_override("Bore", solidcraft_exchange::Override::Expression("4 mm".into()));
    assert!((length(&wider) - 16.0).abs() < 1e-9);
}

/// The centre of mass and the inertia of an `L` × 10 × 5 mm block of steel, kept as measurements,
/// place a hole and give it its radius, with nothing but the design loaded. The centre is
/// (L/2, 5, 2.5) mm; about it Izz = m (L² + 10²)/12, so a radius of sqrt(12 Izz/m)/10 is
/// sqrt(L² + 10²)/10 mm.
#[test]
fn a_kept_centre_of_mass_and_inertia_place_a_hole() {
    let mut doc = box_doc("24");
    let block = doc.features[0].id;
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(&doc);
    let body = model.state().bodies[0].name.clone();
    doc.materials.insert(body.clone(), "Steel".into());
    let item = solidcraft_doc::measurements::MeasuredItem { kind: "body".into(), body, maker: block, ..Default::default() };
    for (id, name, value) in [(900, "Balance", "center_of_mass"), (901, "Turning", "inertia"), (902, "Weight", "mass")] {
        doc.measurements.push(solidcraft_doc::measurements::KeptMeasurement {
            id: solidcraft_doc::ids::ObjectId::numbered(id),
            name: name.into(),
            value: value.into(),
            items: vec![item.clone()],
            about: None,
            param: Some(name.into()),
            after: Some(block),
            show_callout: false,
            callout_position: None,
        });
    }
    doc.add_feature(
        solidcraft_doc::FeatureKind::Cylinder {
            base: ["Balance.x".into(), "Balance.y".into(), "Balance.z - 5 mm".into()],
            axis: solidcraft_doc::dir_expr(cad_values::Vec3::Z),
            radius: "sqrt(12 * Turning.zz / Weight) / 10".into(),
            height: "10".into(),
            operation: solidcraft_doc::Operation::Cut,
            references: Vec::new(),
        },
        None,
    )
    .unwrap();
    let design = open(&bytes(&doc)).unwrap();
    let hole = |options: &Options| {
        let snapshot = design.snapshot(options).unwrap();
        let round = snapshot.bodies[0].faces.iter().find_map(|f| match f.surface {
            Surface::Cylinder { origin: Point(at), radius: Mm(radius), .. } => Some([at[0], at[1], radius]),
            _ => None,
        });
        round.expect("the hole")
    };
    let near = |got: [f64; 3], want: [f64; 3]| assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?}, not {want:?}");
    near(hole(&Options::default()), [12.0, 5.0, 2.6]);
    // 32² + 10² = 1124
    let longer = Options::default().with_override("L", solidcraft_exchange::Override::Expression("32 mm".into()));
    near(hole(&longer), [16.0, 5.0, 1124f64.sqrt() / 10.0]);
}
