//! The snapshot contract: shapes, materials, parameters, determinism, the tagged 3MF, JSON and
//! hostile input.

use solidcraft_math::det::DetMath;

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

use common::*;
use solidcraft_doc::{Document, FeatureKind, Model, Operation, UserMaterial, dir_expr, point_expr};
use solidcraft_exchange::{
    BodyName, Elasticity, Error, FaceName, Grams, MaterialAxes, Mm, Mm2, Mm3, Options, Override, ParameterValue, Point, Property, Quantity, Radians,
    Snapshot, Surface, Tolerance, from_json, open, to_json,
};
use solidcraft_values::Vec3;

fn face_names(s: &Snapshot) -> BTreeSet<FaceName> {
    s.bodies.iter().flat_map(|b| b.faces.iter().map(|f| f.name.clone())).collect()
}

#[test]
fn a_box_is_six_named_outward_planes_closed_with_its_volume() {
    let s = snap(&box_doc("20 mm"));
    assert_eq!((s.schema, s.design.as_str()), (1, "block"));
    let [b] = s.bodies.as_slice() else { panic!("one body: {:?}", s.bodies.len()) };
    assert_eq!(b.name, *"Body1");
    assert!(b.closed && watertight(b));
    assert_eq!(b.faces.len(), 6);
    let centre = [10.0, 5.0, 2.5];
    for (i, f) in b.faces.iter().enumerate() {
        assert_eq!(f.index.index(), i);
        assert!(!f.triangles.is_empty(), "face {} has triangles", f.name);
        let Surface::Plane { point: Point(point), normal } = f.surface else { panic!("face {} is {:?}", f.name, f.surface) };
        let normal = normal.get();
        // An axis direction, pointing away from the centre, and every vertex of the face on it.
        assert!(normal.iter().filter(|x| x.abs() > 1.0 - 1e-12).count() == 1, "{normal:?}");
        let on: Vec<[f64; 3]> = f.triangles.iter().flatten().map(|v| at(b, *v)).collect();
        assert!(dot(sub(on[0], centre), normal) > 0.0, "{} points outward", f.name);
        for p in on {
            assert!(dot(sub(p, point), normal).abs() < 1e-9);
        }
    }
    let names = face_names(&s);
    assert_eq!(names.len(), 6, "unique names: {names:?}");
    assert!((volume(b) - 1000.0).abs() < 1e-9);
    assert_eq!(bbox(b), ([0.0, 0.0, 0.0], [20.0, 10.0, 5.0]));
}

#[test]
fn a_hole_is_a_cylinder_face_with_its_axis_and_radius() {
    let doc = holed_doc();
    // A design container (`.sc`) opens as the JSON does.
    let container = solidcraft_io::write_design_container(&doc).unwrap();
    let s = open(&container).unwrap().snapshot(&Options::default()).unwrap();
    assert_eq!(to_json(&s).unwrap(), to_json(&snap(&doc)).unwrap());
    let [b] = s.bodies.as_slice() else { panic!("one body") };
    assert!(b.closed && watertight(b));
    let mut cylinders = 0;
    for f in &b.faces {
        let Surface::Cylinder { origin: Point(origin), axis, radius: Mm(radius) } = f.surface else { continue };
        cylinders += 1;
        assert!((radius - 3.0).abs() < 1e-9 && (axis.get()[2].abs() - 1.0).abs() < 1e-12);
        assert!((origin[0] - 10.0).abs() < 1e-9 && (origin[1] - 10.0).abs() < 1e-9, "{origin:?}");
        for v in f.triangles.iter().flatten() {
            let p = at(b, *v);
            assert!(((p[0] - 10.0).det_hypot(p[1] - 10.0) - 3.0).abs() < 1e-6);
        }
    }
    assert!(cylinders > 0);
    assert_eq!(b.faces.iter().filter(|f| matches!(f.surface, Surface::Plane { .. })).count(), 6);
    // The chord error removes at most (hole area × tolerance) from the hole.
    let exact = 20.0 * 20.0 * 10.0 - PI * 9.0 * 10.0;
    let tol = 2e-4 * (20f64 * 20.0 + 20.0 * 20.0 + 10.0 * 10.0).sqrt();
    let v = volume(b);
    assert!(v >= exact - 1e-9 && v - exact <= 2.0 * PI * 3.0 * 10.0 * tol, "{v} vs {exact}");
}

/// A torus and a cone come out as their analytic surfaces, not `other` (a kernel change that
/// holds them otherwise would otherwise go unseen).
#[test]
fn a_torus_and_a_cone_are_their_analytic_surfaces() {
    let mut doc = Document::new("torus");
    doc.add_feature(
        FeatureKind::Torus { center: point_expr(Vec3::new(0.0, 0.0, 0.0)), major: "20".into(), minor: "5".into(), operation: Operation::NewBody },
        None,
    )
    .unwrap();
    let s = snap(&doc);
    let [b] = s.bodies.as_slice() else { panic!("one body") };
    assert!(!b.faces.is_empty());
    for f in &b.faces {
        let Surface::Torus { center: Point(center), major: Mm(major), minor: Mm(minor), .. } = f.surface else { panic!("{:?}", f.surface) };
        assert!((major - 20.0).abs() < 1e-9 && (minor - 5.0).abs() < 1e-9 && dist(center, [0.0; 3]) < 1e-9);
    }

    let mut doc = Document::new("cone");
    doc.add_feature(
        FeatureKind::Cone {
            base: point_expr(Vec3::new(0.0, 0.0, 0.0)),
            axis: dir_expr(Vec3::Z),
            radius: "10".into(),
            top_radius: "5".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            references: Vec::new(),
        },
        None,
    )
    .unwrap();
    let s = snap(&doc);
    let [b] = s.bodies.as_slice() else { panic!("one body") };
    let cones: Vec<_> = b.faces.iter().filter(|f| matches!(f.surface, Surface::Cone { .. })).collect();
    let planes = b.faces.iter().filter(|f| matches!(f.surface, Surface::Plane { .. })).count();
    assert_eq!((cones.len(), planes, b.faces.len()), (1, 2, 3), "{:?}", b.faces.iter().map(|f| &f.surface).collect::<Vec<_>>());
    let Surface::Cone { apex: Point(apex), half_angle: Radians(half), .. } = cones[0].surface else { unreachable!() };
    // The side narrows 5 mm over 10: its apex is 20 mm up the axis.
    assert!(dist(apex, [0.0, 0.0, 20.0]) < 1e-6 && (half - 0.5f64.det_atan()).abs() < 1e-9, "{apex:?} {half}");
}

#[test]
fn a_sphere_is_a_sphere_face_with_its_centre_and_radius() {
    let s = snap(&sphere_doc());
    let [b] = s.bodies.as_slice() else { panic!("one body") };
    assert!(b.closed && watertight(b));
    for f in &b.faces {
        let Surface::Sphere { center: Point(center), radius: Mm(radius) } = f.surface else { panic!("{:?}", f.surface) };
        assert!((radius - 8.0).abs() < 1e-9 && dist(center, [1.0, 2.0, 3.0]) < 1e-9);
    }
    for Point(p) in &b.positions {
        assert!((dist(*p, [1.0, 2.0, 3.0]) - 8.0).abs() < 1e-6);
    }
    let exact = 4.0 / 3.0 * PI * 512.0;
    let tol = 2e-4 * 16.0 * 3f64.sqrt();
    let v = volume(b);
    assert!(v <= exact && exact - v <= 4.0 * PI * 64.0 * tol, "{v} vs {exact}");
    // A finer tolerance comes closer.
    let fine = open(&bytes(&sphere_doc())).unwrap().snapshot(&Options::default().with_tolerance(Tolerance::Absolute(0.001))).unwrap();
    assert!(exact - volume(&fine.bodies[0]) < exact - v);
}

#[test]
fn materials_carry_density_and_card_properties() {
    let mut doc = box_doc("20 mm");
    for x in [50.0, 80.0] {
        doc.add_feature(FeatureKind::Sphere { center: point_expr(Vec3::new(x, 0.0, 0.0)), radius: "4".into(), operation: Operation::NewBody }, None)
            .unwrap();
    }
    let card = serde_json::json!({
        "schema_version": 2,
        "designation": "Test alloy",
        "family": "metal",
        "sources": [{"id": "s1", "title": "Made up for a test", "kind": "illustrative", "license": null, "reference": null}],
        "properties": [
            {"data": {"kind": "elasticity", "model": {"symmetry": "isotropic", "young_modulus_pa": 2.0e11, "poisson_ratio": 0.3}}, "source_id": "s1",
             "conditions": {"temperature_k": 293.15, "moisture_dry_basis_kg_kg": null, "strain_rate_per_s": null, "state": "annealed"}},
            {"data": {"kind": "thermal_conductivity", "w_m_k": [40.0, 41.0, 42.0], "axes": "material123"}, "source_id": "s1"},
            {"data": {"kind": "tensile_strength", "pa": 5.0e7}, "source_id": "s1", "conditions": {"direction": "z"}},
            {"data": {"kind": "elongation_break", "ratio": 0.1}, "source_id": "s1"}
        ]
    });
    doc.user_materials.push(UserMaterial {
        name: "Alloy X".into(),
        density: 7.5,
        origin: None,
        appearance: None,
        physical_card: Some(solidcraft_doc::physical_material::ValidatedCard::from_value(&card).unwrap()),
    });
    doc.materials.insert("Body1".into(), "steel".into());
    doc.materials.insert("Body2".into(), "Alloy X".into());
    let s = snap(&doc);
    let by_name: BTreeMap<&str, Option<&str>> = s.bodies.iter().map(|b| (b.name.as_str(), b.material.as_ref().map(|m| m.as_str()))).collect();
    assert_eq!(by_name, BTreeMap::from([("Body1", Some("Steel")), ("Body2", Some("Alloy X")), ("Body3", None)]));
    let names: Vec<&str> = s.materials.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Alloy X", "Steel"]);
    assert!((s.materials[1].density_kg_m3.unwrap() - 7850.0).abs() < 1e-9 && s.materials[1].properties.is_empty());
    let alloy = &s.materials[0];
    assert!((alloy.density_kg_m3.unwrap() - 7500.0).abs() < 1e-9);
    let elastic = alloy.properties.iter().find(|p| matches!(p.property, Property::Elasticity { .. })).unwrap();
    assert_eq!(elastic.property, Property::Elasticity { elasticity: Elasticity::Isotropic { young_modulus_pa: 2.0e11, poisson_ratio: 0.3 } });
    assert_eq!(
        (elastic.conditions.temperature_k, elastic.conditions.state.as_deref(), elastic.source.as_str()),
        (Some(293.15), Some("annealed"), "s1")
    );
    let k = alloy.properties.iter().find(|p| matches!(p.property, Property::ThermalConductivity { .. })).unwrap();
    assert_eq!(k.property, Property::ThermalConductivity { w_m_k: [40.0, 41.0, 42.0], axes: MaterialAxes::Material123 });
    // A card schema 2 kind, and a value measured in one direction, are kinds this snapshot doesn't
    // know: never a tensile strength without its direction.
    assert_eq!(alloy.properties[2..].iter().map(|p| &p.property).collect::<Vec<_>>(), [&Property::Other, &Property::Other]);
    // A body filter keeps only the bodies, and the materials, asked for.
    let one = open(&bytes(&doc)).unwrap().snapshot(&Options::default().with_bodies(vec![BodyName::from("Body1")])).unwrap();
    assert_eq!(one.bodies.len(), 1);
    assert_eq!(one.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Steel"]);

    // Pattern copies without their own doc.materials entry inherit their seed's material in exchange snapshots.
    let mut pat_doc = Document::new("pattern-material");
    let box_id = pat_doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    pat_doc.feature_mut(box_id).unwrap().body_names = vec!["Seed".into()];
    let pat_id = pat_doc
        .add_feature(
            FeatureKind::Pattern {
                faces: Vec::new(),
                faces_body: None,
                features: Vec::new(),
                pattern: solidcraft_doc::PatternKind::Rectangular {
                    dir1: solidcraft_doc::Dir(Vec3::X),
                    count1: "3".into(),
                    spacing1: "25".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    reference1: None,
                    reference2: None,
                    extent1: None,
                    extent2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: Default::default(),
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: vec![solidcraft_doc::BodyName("Seed".into())],
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
                body_name_template: None,
                body_name_start: None,
            },
            None,
        )
        .unwrap();
    pat_doc.feature_mut(pat_id).unwrap().body_names = vec!["Seed (2)".into(), "Seed (3)".into()];
    pat_doc.materials.insert("Seed".into(), "Copper".into());
    let pat_snap = snap(&pat_doc);
    let pat_by_name: BTreeMap<&str, Option<&str>> =
        pat_snap.bodies.iter().map(|b| (b.name.as_str(), b.material.as_ref().map(|m| m.as_str()))).collect();
    assert_eq!(pat_by_name, BTreeMap::from([("Seed", Some("Copper")), ("Seed (2)", Some("Copper")), ("Seed (3)", Some("Copper"))]));
}

/// A card schema 3 value that holds for one product form or thickness range exports as a kind the
/// snapshot doesn't know, never as a strength that seems to hold for every form and thickness
/// (#27576). An unqualified value of the same card keeps its typed kind.
#[test]
fn schema_3_values_for_one_form_or_thickness_export_as_other() {
    let card = serde_json::json!({
        "schema_version": 3,
        "designation": "Test sheet",
        "family": "metal",
        "sources": [{"id": "s1", "title": "Made up for a test", "kind": "illustrative", "license": null, "reference": null}],
        "properties": [
            {"data": {"kind": "density", "kg_m3": 2700.0}, "source_id": "s1"},
            {"data": {"kind": "yield_strength", "pa": 2.4e8}, "source_id": "s1", "conditions": {"product_form": "sheet"}},
            {"data": {"kind": "tensile_strength", "pa": 2.9e8}, "source_id": "s1", "conditions": {"thickness_max_m": 0.0063}},
            {"data": {"kind": "bearing_yield_strength", "pa": 3.4e8, "edge_distance_ratio": 1.5}, "source_id": "s1"}
        ]
    });
    let other = [&Property::Density { kg_m3: 2700.0 }, &Property::Other, &Property::Other, &Property::Other];
    assert_eq!(exported(&card).iter().collect::<Vec<_>>(), other);
}

/// A value schema 4 limits to a size, a temperature range or a place in a casting never exports as one
/// that holds everywhere.
#[test]
fn schema_4_values_for_one_size_temperature_range_or_casting_area_export_as_other() {
    let value = |conditions: serde_json::Value| serde_json::json!({"data": {"kind": "yield_strength", "pa": 2.4e8}, "source_id": "s1", "conditions": conditions});
    for conditions in [
        serde_json::json!({"diameter_max_m": 0.05}),
        serde_json::json!({"area_max_m2": 0.01}),
        serde_json::json!({"temperature_k": 293.15, "temperature_max_k": 373.15}),
        serde_json::json!({"casting_class": "10"}),
        serde_json::json!({"casting_location": "other_area"}),
    ] {
        let card = serde_json::json!({
            "schema_version": 4,
            "designation": "Test stock",
            "family": "metal",
            "sources": [{"id": "s1", "title": "Made up for a test", "kind": "illustrative", "license": null, "reference": null}],
            "properties": [value(conditions.clone()), {"data": {"kind": "reduction_of_area", "ratio": 0.25}, "source_id": "s1"}]
        });
        assert_eq!(exported(&card), [Property::Other, Property::Other], "{conditions}");
    }
}

/// The properties a design's material with `card` has in the snapshot.
fn exported(card: &serde_json::Value) -> Vec<Property> {
    let mut doc = box_doc("20 mm");
    doc.user_materials.push(UserMaterial {
        name: "Sheet X".into(),
        density: 2.7,
        origin: None,
        appearance: None,
        physical_card: Some(solidcraft_doc::physical_material::ValidatedCard::from_value(card).unwrap()),
    });
    doc.materials.insert("Body1".into(), "Sheet X".into());
    let s = snap(&doc);
    let sheet = s.materials.iter().find(|m| m.name.as_str() == "Sheet X").unwrap();
    sheet.properties.iter().map(|p| p.property.clone()).collect()
}

#[test]
fn a_parameter_keeps_its_value_in_its_kinds_unit_whatever_unit_it_shows() {
    let mut doc = box_doc("20 mm");
    doc.set_param("M", "2 kg", Some("kg"), None).unwrap();
    doc.set_param("V", "3 cm³", Some("cm³"), None).unwrap();
    doc.set_param("A", "4 cm²", Some("cm²"), None).unwrap();
    doc.set_param("W", "2 cm", Some("cm"), None).unwrap();
    doc.set_param("T", "0.5 rad", Some("rad"), None).unwrap();
    let design = open(&bytes(&doc)).unwrap();
    let value = |snapshot: &Snapshot, name: &str| snapshot.parameters.iter().find(|p| p.name == *name).unwrap().value.clone();
    let before = design.snapshot(&Options::default()).unwrap();
    assert_eq!(value(&before, "M"), ParameterValue::Quantity(Quantity::Mass(Grams(2000.0))));
    assert_eq!(value(&before, "V"), ParameterValue::Quantity(Quantity::Volume(Mm3(3000.0))));
    assert_eq!(value(&before, "A"), ParameterValue::Quantity(Quantity::Area(Mm2(400.0))));
    // A parameter shown in another unit than mm or degrees still has its value in mm or radians.
    assert_eq!(value(&before, "W"), ParameterValue::Quantity(Quantity::Length(Mm(20.0))));
    let ParameterValue::Quantity(Quantity::Angle(t)) = value(&before, "T") else { panic!("an angle") };
    assert!((t.0 - 0.5).abs() < 1e-12, "{t:?}");
    let options = Options::default()
        .with_override("M", Quantity::Mass(Grams(500.0)))
        .with_override("V", Quantity::Volume(Mm3(10.0)))
        .with_override("A", Quantity::Area(Mm2(20.0)));
    let after = design.snapshot(&options).unwrap();
    assert_eq!(value(&after, "M"), ParameterValue::Quantity(Quantity::Mass(Grams(500.0))));
    assert_eq!(value(&after, "V"), ParameterValue::Quantity(Quantity::Volume(Mm3(10.0))));
    assert_eq!(value(&after, "A"), ParameterValue::Quantity(Quantity::Area(Mm2(20.0))));
    let refused = design.snapshot(&Options::default().with_override("M", Quantity::Length(Mm(1.0))));
    assert!(matches!(refused, Err(Error::ParameterValue { .. })), "a length for a mass");
}

#[test]
fn an_override_changes_the_dimension_and_keeps_the_face_names() {
    let design = open(&bytes(&box_doc("20 mm"))).unwrap();
    let l = design.parameters().into_iter().find(|p| p.name == *"L").unwrap();
    assert_eq!((&l.value, l.display_unit.as_str()), (&ParameterValue::Quantity(Quantity::Length(Mm(20.0))), "mm"));
    let before = design.snapshot(&Options::default()).unwrap();
    let after = design.snapshot(&Options::default().with_override("L", Quantity::Length(Mm(30.0)))).unwrap();
    let as_expression = design.snapshot(&Options::default().with_override("L", "3 cm")).unwrap();
    assert_eq!(after.bodies, as_expression.bodies);
    let reported = as_expression.parameters.iter().find(|p| p.name == *"L").unwrap();
    assert_eq!((reported.expression.as_str(), &reported.value), ("3 cm", &ParameterValue::Quantity(Quantity::Length(Mm(30.0)))));
    assert!((volume(&before.bodies[0]) - 1000.0).abs() < 1e-9);
    assert!((volume(&after.bodies[0]) - 1500.0).abs() < 1e-9);
    assert_eq!(bbox(&after.bodies[0]).1, [30.0, 10.0, 5.0]);
    assert_eq!(face_names(&before), face_names(&after));
    // The same face keeps its name and its plane's direction.
    for (f0, f1) in before.bodies[0].faces.iter().zip(&after.bodies[0].faces) {
        assert_eq!(f0.name, f1.name);
        let (Surface::Plane { normal: a, .. }, Surface::Plane { normal: b, .. }) = (&f0.surface, &f1.surface) else { panic!() };
        assert_eq!(a, b);
    }
    // The design itself is unchanged, and going back gives the first snapshot again.
    assert_eq!(design.parameters().into_iter().find(|p| p.name == *"L").unwrap().value, l.value);
    assert_eq!(to_json(&design.snapshot(&Options::default()).unwrap()).unwrap(), to_json(&before).unwrap());
}

#[test]
fn snapshots_are_byte_identical() {
    let doc = holed_doc();
    let a = to_json(&snap(&doc)).unwrap();
    assert_eq!(a, to_json(&snap(&doc)).unwrap());
    let design = open(&bytes(&doc)).unwrap();
    let c = to_json(&design.snapshot(&Options::default()).unwrap()).unwrap();
    let d = to_json(&design.snapshot(&Options::default()).unwrap()).unwrap();
    assert_eq!((&a, &a), (&c, &d));
}

/// The `ft:face` of every triangle, per object, read from the package's model part.
fn face_tags(package: &[u8]) -> Vec<Vec<u32>> {
    use std::io::Read as _;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap();
    let mut xml = String::new();
    zip.by_name("3D/3dmodel.model").unwrap().read_to_string(&mut xml).unwrap();
    xml.split("<object ")
        .skip(1)
        .map(|object| {
            object
                .split("<triangle ")
                .skip(1)
                .map(|t| {
                    let rest = &t[t.find("ft:face=\"").unwrap() + 9..];
                    rest[..rest.find('"').unwrap()].parse().unwrap()
                })
                .collect()
        })
        .collect()
}

#[test]
fn the_tagged_3mf_export_and_the_snapshot_agree_on_faces() {
    for doc in [box_doc("20 mm"), holed_doc(), sphere_doc()] {
        let s = snap(&doc);
        let mut model = Model::new();
        model.evaluate(&doc);
        let world = solidcraft_doc::world_state(&doc, &model.state()).unwrap();
        let bytes = solidcraft_io::export(&world, &[], solidcraft_io::Format::THREE_MF_TAGGED, "x").unwrap();
        let (objects, _) = solidcraft_io::read_3mf(&bytes).unwrap();
        let tagged = face_tags(&bytes);
        assert_eq!(objects.len(), s.bodies.len());
        for ((o, b), tags) in objects.iter().zip(&s.bodies).zip(&tagged) {
            assert_eq!(b.name, *o.name.as_str());
            let positions: Vec<[f64; 3]> = o.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
            assert_eq!(positions, b.positions.iter().map(|p| p.0).collect::<Vec<_>>());
            assert_eq!(tags.len(), o.triangles.len());
            let mut theirs: Vec<(u32, [u32; 3])> = o.triangles.iter().zip(tags).map(|(t, f)| (*f, *t)).collect();
            let mut ours: Vec<(u32, [u32; 3])> = b.faces.iter().flat_map(|f| f.triangles.iter().map(|t| (f.index.0, t.map(|v| v.0)))).collect();
            theirs.sort_unstable();
            ours.sort_unstable();
            assert_eq!(theirs, ours);
        }
    }
}

#[test]
fn json_reads_back_and_tolerates_what_it_does_not_know() {
    let s = snap(&holed_doc());
    let text = to_json(&s).unwrap();
    assert_eq!(from_json(&text).unwrap(), s);
    // Added fields and unknown kinds read; a missing field is its default.
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["future_field"] = serde_json::json!({"x": 1});
    v["bodies"][0]["faces"][0]["surface"] = serde_json::json!({"type": "subdivision", "level": 3});
    v["bodies"][0]["faces"][0]["also_new"] = serde_json::json!(true);
    v["bodies"][0]["edges"][0]["curve"] = serde_json::json!({"type": "clothoid"});
    v["features"][0]["kind"] = serde_json::json!({"type": "lattice", "cell": 4});
    v["parameters"] = serde_json::json!([{"name": "p", "source": "plugin"}]);
    v["bodies"][0].as_object_mut().unwrap().remove("attributes");
    let read = from_json(&v.to_string()).unwrap();
    assert_eq!(read.bodies[0].faces[0].surface, Surface::Other);
    assert_eq!(read.bodies[0].edges[0].curve, solidcraft_exchange::Curve::Other);
    assert_eq!(read.features[0].kind, solidcraft_exchange::FeatureKind::Other);
    assert_eq!(read.parameters[0].source, solidcraft_exchange::ParameterSource::Other);
    assert!(read.bodies[0].attributes.is_empty());
    // A direction must be one.
    v["bodies"][0]["faces"][1]["surface"] = serde_json::json!({"type": "plane", "point": [0, 0, 0], "normal": [0, 0, 0]});
    assert!(from_json(&v.to_string()).is_err());
    // A later, breaking schema is refused.
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["schema"] = serde_json::json!(2);
    assert!(matches!(from_json(&v.to_string()), Err(Error::NotSupported(_))));
    // JSON with no schema is not a snapshot.
    v.as_object_mut().unwrap().remove("schema");
    assert!(matches!(from_json(&v.to_string()), Err(Error::Read(_))));
    assert!(matches!(from_json("{}"), Err(Error::Read(_))));
}

#[test]
fn hostile_input_is_refused_without_panicking() {
    assert!(matches!(open(b"not a design"), Err(Error::Read(_))));
    assert!(matches!(open(&[0xff, 0xfe, 0x00]), Err(Error::Read(_))));
    let mut doc = box_doc("20 mm");
    doc.text_params.push(solidcraft_doc::text_params::TextParam { name: "label".into(), text: "A".into(), comment: String::new(), built: false });
    let design = open(&bytes(&doc)).unwrap();
    let with = |name: &str, value: Override| design.snapshot(&Options::default().with_override(name, value));
    let length = |v: f64| Override::Value(Quantity::Length(Mm(v)));
    for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300] {
        assert!(matches!(with("L", length(bad)), Err(Error::ParameterValue { .. })), "{bad}");
    }
    assert!(matches!(with("nope", length(1.0)), Err(Error::UnknownParameter(_))));
    assert!(matches!(with("label", length(1.0)), Err(Error::ParameterValue { .. })));
    assert!(matches!(with("L", Override::Value(Quantity::Number(2.0))), Err(Error::ParameterValue { .. })), "a number for a length");
    assert!(matches!(with("L", "L * 2".into()), Err(Error::Overrides(_))), "circular");
    assert!(matches!(with("L", "1 +".into()), Err(Error::Overrides(_))));
    assert!(matches!(with("L", "\u{0}".into()), Err(Error::ParameterValue { .. })));
    assert!(matches!(with("L", "1".repeat(5000).as_str().into()), Err(Error::ParameterValue { .. })));
    let twice = Options::default().with_override("L", length(1.0)).with_override("L", length(2.0));
    assert!(matches!(design.snapshot(&twice), Err(Error::Overrides(_))), "duplicate");
    let mut many = Options::default();
    for _ in 0..2000 {
        many = many.with_override("L", length(1.0));
    }
    assert!(matches!(design.snapshot(&many), Err(Error::Limit(_))));
    for t in [Tolerance::Relative(0.0), Tolerance::Relative(f64::NAN), Tolerance::Relative(5.0), Tolerance::Absolute(-1.0), Tolerance::Absolute(1e-9)]
    {
        assert!(matches!(design.snapshot(&Options::default().with_tolerance(t)), Err(Error::Invalid(_))), "{t:?}");
    }
    // The refusal says the value with its unit and the range, not `Absolute(-1.0)`.
    for (t, says) in [
        (Tolerance::Absolute(-1.0), "chord tolerance -1 mm is out of range: 0.001 to 10000 mm"),
        (Tolerance::Absolute(f64::NAN), "chord tolerance NaN mm is out of range: 0.001 to 10000 mm"),
        (Tolerance::Relative(5.0), "relative chord tolerance 5 is out of range: 1e-6 to 0.1 of each body's size"),
    ] {
        let Err(Error::Invalid(text)) = design.snapshot(&Options::default().with_tolerance(t)) else { panic!("{t:?} was accepted") };
        assert_eq!(text, says);
    }
    assert!(matches!(design.snapshot(&Options::default().with_bodies(vec!["Body9".into()])), Err(Error::NoBody(_))));
    // A value the feature cannot take fails the evaluation, naming the feature; the design still
    // snapshots at its own values afterwards.
    match with("L", length(0.0)) {
        Err(Error::Evaluation(failed)) => assert!(!failed.is_empty() && failed[0].id.0 > 0),
        Err(Error::Overrides(_)) => {}
        other => panic!("a zero-length box: {other:?}"),
    }
    assert_eq!(design.snapshot(&Options::default()).unwrap().bodies.len(), 1);
    // A text parameter takes a text.
    assert!(with("label", "\"B\"".into()).is_ok());
}

/// What this crate writes is consistent; what refers to nothing, or is malformed, is refused
/// when read, so a `Snapshot` in hand can be walked safely.
#[test]
fn snapshots_are_checked_when_read() {
    let doc = holed_doc();
    let s = snap(&doc);
    s.validate().unwrap();
    let blob = open(include_bytes!("fixtures/spline-extrude.json")).unwrap().snapshot(&Options::default()).unwrap();
    blob.validate().unwrap();
    let text = to_json(&s).unwrap();
    let broken = |path: &[&str], value: serde_json::Value| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut at = &mut v;
        for k in path {
            at = match k.parse::<usize>() {
                Ok(i) => &mut at[i],
                Err(_) => &mut at[*k],
            };
        }
        *at = value;
        from_json(&v.to_string())
    };
    let cases: [(&[&str], serde_json::Value); 11] = [
        (&["bodies", "0", "faces", "0", "triangles", "0"], serde_json::json!([0, 1, 999_999])),
        (&["bodies", "0", "faces", "1", "index"], serde_json::json!(7)),
        (&["bodies", "0", "edges", "0", "bounds"], serde_json::json!({"between": [0, 99]})),
        (&["bodies", "0", "edges", "0", "bounds"], serde_json::json!({"between": [2, 2]})),
        // A further face that isn't there, and one the edge has already.
        (&["bodies", "0", "edges", "0", "also"], serde_json::json!([99])),
        (&["bodies", "0", "edges", "0", "also"], serde_json::json!([3, 3])),
        (&["bodies", "0", "edges", "0", "path"], serde_json::json!([0, 999_999])),
        (&["bodies", "0", "vertices", "0", "edges"], serde_json::json!([99])),
        (&["bodies", "0", "material"], serde_json::json!("Unobtainium")),
        (
            &["bodies", "0", "faces", "0", "surface"],
            serde_json::json!({"type": "nurbs", "u": {"degree": 1, "knots": [0, 1]}, "v": {"degree": 1, "knots": [0, 0, 1, 1]}, "net": [[{"point": [0, 0, 0], "weight": 1}, {"point": [1, 0, 0], "weight": 1}]]}),
        ),
        // Knots that fit, but a degree as high as the points each way.
        (
            &["bodies", "0", "faces", "0", "surface"],
            serde_json::json!({"type": "nurbs", "u": {"degree": 1, "knots": [0, 0, 1]}, "v": {"degree": 1, "knots": [0, 0, 1]}, "net": [[{"point": [0, 0, 0], "weight": 1}]]}),
        ),
    ];
    for (path, value) in cases {
        assert!(matches!(broken(path, value.clone()), Err(Error::Invalid(_)) | Err(Error::Read(_))), "{path:?} = {value}");
    }
    // Two bodies of one name.
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let first = v["bodies"][0].clone();
    v["bodies"].as_array_mut().unwrap().push(first);
    assert!(matches!(from_json(&v.to_string()), Err(Error::Invalid(_))));
}

/// The typed accessors walk a body without indices.
#[test]
fn bodies_are_walked_by_reference() {
    let s = snap(&holed_doc());
    let b = &s.bodies[0];
    assert_eq!(b.triangles().count(), b.faces.iter().map(|f| f.triangles.len()).sum::<usize>());
    let area: f64 = b.triangles().map(|(_, [a, c, d])| norm(cross(sub(c.0, a.0), sub(d.0, a.0))) / 2.0).sum();
    // 2 × 400 − 2 × 9π of the faces, 4 × 200 sides and the faceted hole wall (2π·3·10, a little less).
    let exact = 2.0 * 400.0 - 2.0 * 9.0 * PI + 800.0 + 2.0 * PI * 3.0 * 10.0;
    assert!((area - exact).abs() < 0.5, "{area} {exact}");
    let top = b.faces.iter().find(|f| matches!(f.surface, Surface::Plane { normal, .. } if normal.get()[2] > 0.5)).unwrap();
    assert_eq!(b.face_named(top.name.as_str()).map(|f| f.index), Some(top.index));
    // The top is bounded by the box's 4 top edges and the hole's rim circle.
    assert_eq!(b.edges_of(top.index).count(), 5);
    // A map keyed by face name looks up by `&str`.
    let by_name: BTreeMap<FaceName, usize> = b.faces.iter().map(|f| (f.name.clone(), f.triangles.len())).collect();
    assert_eq!(by_name.get(top.name.as_str()), Some(&top.triangles.len()));
}

fn norm(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}

#[test]
fn mass_size_shells_and_failures_come_when_asked() {
    let design = open(&bytes(&holed_doc())).unwrap();
    let plain = design.snapshot(&Options::default()).unwrap();
    let b = &plain.bodies[0];
    assert_eq!(b.mass, None);
    assert_eq!(b.shells, 1);
    // The kernel's size: the diagonal of the 20 × 20 × 10 box's corners, as the kernel's box of
    // the body holds them: each entity grown by the body's resolution r (its tolerance), so no
    // shorter than the corners' diagonal and no longer than that of the box 2 r longer each way.
    let r = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap().tolerance();
    let diagonal = |grow: f64| ((20.0 + grow) * (20.0 + grow) * 2.0 + (10.0 + grow) * (10.0 + grow)).sqrt();
    assert!(b.size.0 >= diagonal(0.0) - 1e-9 && b.size.0 <= diagonal(2.0 * r) + 1e-9, "{} (resolution {r})", b.size);
    assert!(b.faces.iter().all(|f| !f.inferred));
    let measured = design.snapshot(&Options::default().with_mass(true)).unwrap();
    let m = measured.bodies[0].mass.unwrap();
    let volume = 20.0 * 20.0 * 10.0 - std::f64::consts::PI * 9.0 * 10.0;
    assert!((m.volume - volume).abs() < 1e-3 * volume, "{} vs {volume}", m.volume);
    assert!((m.centroid.0[0] - 10.0).abs() < 1e-6 && (m.max.0[2] - 10.0).abs() < 1e-9, "{m:?}");
    // A failing feature: refused by default, listed with failures allowed, the rest built.
    let mut doc = holed_doc();
    doc.set_param("L", "0", Some("mm"), None).unwrap();
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::new(30.0, 0.0, 0.0)),
            length: "L".into(),
            width: "1".into(),
            height: "1".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    let design = open(&bytes(&doc)).unwrap();
    assert!(matches!(design.snapshot(&Options::default()), Err(Error::Evaluation(_))));
    let partial = design.snapshot(&Options::default().with_failures_allowed(true)).unwrap();
    assert_eq!(partial.failures.len(), 1, "{:?}", partial.failures);
    assert!(partial.failures[0].feature.0 > 0 && !partial.failures[0].message.is_empty());
    assert_eq!(partial.bodies.len(), 1);
    assert!(plain.failures.is_empty());
}

/// The exact B-rep comes when asked for, as scx's kernel-neutral model with its faces in the
/// body's face order, and is read back and checked with the snapshot.
/// Test change (round 26, decision 69): the record was scx's text record, read back as a body
/// and compared corner by corner; it is now the neutral model (scx-cadir-model's JSON form). The
/// same outcome is proved from it: as many faces, edges and corners as the body lists, each model
/// vertex at a corner of the body (the writer keeps the B-rep's points bit for bit), the snapshot's
/// JSON reading back to the same record, and a record cut short refused.
#[test]
fn the_record_comes_when_asked_numbered_as_the_body() {
    let design = open(&bytes(&holed_doc())).unwrap();
    assert!(design.snapshot(&Options::default()).unwrap().bodies[0].record.is_none());
    let s = design.snapshot(&Options::default().with_record(true)).unwrap();
    let b = &s.bodies[0];
    let r = b.record.as_ref().unwrap();
    let model = solidcraft_kernel::cadir::json::from_json(r).unwrap();
    assert_eq!((model.faces.len(), model.edges.len(), model.vertices.len()), (b.faces.len(), b.edges.len(), b.vertices.len()));
    for v in &model.vertices {
        assert!(b.vertices.iter().any(|c| c.point.0 == v.point), "model vertex {} at {:?} is no corner of the body", v.id, v.point);
    }
    let back = from_json(&to_json(&s).unwrap()).unwrap();
    assert_eq!(back.bodies[0].record.as_ref(), Some(r));
    // A record that is not a body's is refused.
    let mut v: serde_json::Value = serde_json::from_str(&to_json(&s).unwrap()).unwrap();
    v["bodies"][0]["record"]["faces"] = serde_json::Value::Array(Vec::new());
    assert!(from_json(&v.to_string()).is_err());
}

/// The one-call forms and the helpers give what the longer forms do.
#[test]
fn one_call_forms_and_helpers_match_the_long_forms() {
    let bytes = bytes(&box_doc("20 mm"));
    let options = Options::default().with_overrides([("L", "30 mm")]);
    let long = open(&bytes).unwrap().snapshot(&options).unwrap();
    assert_eq!(solidcraft_exchange::snapshot(&bytes, &options).unwrap(), long);
    assert_eq!(solidcraft_exchange::parameters(&bytes).unwrap(), open(&bytes).unwrap().parameters());
    assert_eq!(options, Options::default().with_override("L", "30 mm"));
    assert_eq!(Options::default().with_override("L", String::from("30 mm")), options);

    let b = &long.bodies[0];
    let (triangles, tags) = b.tagged_triangles();
    assert_eq!((triangles.len(), tags.len()), (b.triangle_count(), b.triangle_count()));
    assert_eq!(long.triangle_count(), long.bodies.iter().map(|b| b.faces.iter().map(|f| f.triangles.len()).sum::<usize>()).sum::<usize>());
    let mut k = 0;
    for f in &b.faces {
        for t in &f.triangles {
            assert_eq!((triangles[k], tags[k]), (t.map(|v| v.0), f.index.0));
            k += 1;
        }
    }
    assert_eq!(Point([1000.0, -2.0, 0.5]).to_metres(), [1.0, -0.002, 0.0005]);
    assert_eq!(Mm(250.0).to_metres(), 0.25);
    for p in solidcraft_exchange::parameters(&bytes).unwrap() {
        match &p.value {
            solidcraft_exchange::ParameterValue::Quantity(q) => assert_eq!(p.quantity(), Some(*q)),
            _ => assert_eq!(p.quantity(), None),
        }
    }
}

/// #36051: a hole's feature gives the diameter it is drilled at, its print allowance included
/// (3 mm + 0.2 mm), as the cylinder face it cuts has it (radius 1.6 mm); its inputs keep the
/// size without the allowance.
#[test]
fn a_holes_feature_gives_the_diameter_it_is_drilled_at() {
    let mut doc = Document::new("plate");
    doc.set_param("print_allowance", "0.2 mm", Some("mm"), None).unwrap();
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "20".into(),
            width: "20".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    let hole = serde_json::json!({"type": "hole", "position": [10, 10, 10], "direction": [0, 0, -1], "diameter": "3", "depth": null,
        "hole": {"type": "simple"}, "allowance": "print_allowance"});
    doc.add_feature(serde_json::from_value(hole).unwrap(), None).unwrap();
    let s = snap(&doc);
    let drilled = s.features.iter().find_map(|f| match &f.kind {
        solidcraft_exchange::FeatureKind::Hole { diameter, .. } => Some(*diameter),
        _ => None,
    });
    assert_eq!(drilled.flatten().map(|Mm(d)| (d * 1e9).round() / 1e9), Some(3.2));
    let [b] = s.bodies.as_slice() else { panic!("one body") };
    let radii: Vec<f64> = b
        .faces
        .iter()
        .filter_map(|f| if let Surface::Cylinder { radius: Mm(r), .. } = f.surface { Some((r * 1e9).round() / 1e9) } else { None })
        .collect();
    assert!(!radii.is_empty() && radii.iter().all(|r| *r == 1.6), "{radii:?}");
}

/// #36051: in an inch design a hole's feature gives the diameter it is drilled at, a bare number in
/// its diameter read in inches as the cut reads it: `base + 0.1` with `base` 5 mm is
/// 5 + 2.54 = 7.54 mm, as the cylinder face it cuts has it (radius 3.77 mm), with no allowance.
#[test]
fn a_holes_feature_in_an_inch_design_gives_the_diameter_it_is_drilled_at() {
    let mut doc = Document::new("plate");
    doc.units = "in".into();
    doc.set_param("base", "5 mm", Some("mm"), None).unwrap();
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "2 in".into(),
            width: "2 in".into(),
            height: "1 in".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    let hole = serde_json::json!({"type": "hole", "position": [25.4, 25.4, 25.4], "direction": [0, 0, -1], "diameter": "base + 0.1", "depth": null,
        "hole": {"type": "simple"}});
    doc.add_feature(serde_json::from_value(hole).unwrap(), None).unwrap();
    let s = snap(&doc);
    let drilled = s.features.iter().find_map(|f| match &f.kind {
        solidcraft_exchange::FeatureKind::Hole { diameter, .. } => Some(*diameter),
        _ => None,
    });
    assert_eq!(drilled.flatten().map(|Mm(d)| (d * 1e9).round() / 1e9), Some(7.54));
    let [b] = s.bodies.as_slice() else { panic!("one body") };
    let radii: Vec<f64> = b
        .faces
        .iter()
        .filter_map(|f| if let Surface::Cylinder { radius: Mm(r), .. } = f.surface { Some((r * 1e9).round() / 1e9) } else { None })
        .collect();
    assert!(!radii.is_empty() && radii.iter().all(|r| *r == 3.77), "{radii:?}");
}
