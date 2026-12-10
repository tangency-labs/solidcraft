use std::f64::consts::{PI, SQRT_2};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, p: Value) -> Value {
    s.execute("solid.lattice", &p).unwrap_or_else(|e| panic!("solid.lattice: {e}"))
}

/// One cubic cell of edge `a` cut from the lattice, struts of radius `r < a / 2`: twelve quarter
/// cylinders along its edges, less what three of them share at each of the 8 corners. Two overlap
/// there in an eighth of a Steinmetz bicylinder, `(16/3) r³ / 8`, and three in an eighth of a
/// tricylinder, `8 (2 - sqrt 2) r³ / 8`, so inclusion and exclusion take `sqrt 2 r³` twice at
/// each corner.
fn cubic_cell_volume(a: f64, r: f64) -> f64 {
    3.0 * PI * r * r * a - 8.0 * SQRT_2 * r * r * r
}

fn one_cell() -> Value {
    json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [4, 4, 4], "tolerance": 0.25})
}

#[test]
fn a_cubic_cell_makes_one_mesh_body_whose_proved_volume_holds_the_closed_form() {
    let mut s = Session::default();
    let r = run(&mut s, one_cell());
    assert_eq!(r["created_bodies"], json!(["Lattice"]), "{r}");
    let (lo, hi) = (r["volume_min"].as_f64().unwrap(), r["volume_max"].as_f64().unwrap());
    let exact = cubic_cell_volume(4.0, 0.5);
    assert!(lo <= exact && exact <= hi, "{exact} outside [{lo}, {hi}]");
    assert!(r["deviation"].as_f64().unwrap() <= 0.25, "{r}");
    let st = s.model.state();
    let body = st.body("Lattice").unwrap();
    assert!(body.body.is_mesh() && body.body.is_closed_mesh());
    assert!(!body.body.triangle_mesh().unwrap().1.is_empty());
}

/// A gyroid at level 0 fills half of a whole period cube: `p -> (a, a, a) - p` maps the cube to
/// itself and `g` to `-g`, so it swaps the two sides of `g = 0`.
#[test]
fn a_gyroid_period_holds_half_the_cube() {
    let mut s = Session::default();
    let r = run(&mut s, json!({"fill": "gyroid", "size": 4, "min": [0, 0, 0], "max": [4, 4, 4], "tolerance": 0.25}));
    let (lo, hi) = (r["volume_min"].as_f64().unwrap(), r["volume_max"].as_f64().unwrap());
    assert!(lo <= 32.0 && 32.0 <= hi, "32 outside [{lo}, {hi}]");
}

#[test]
fn stl_keeps_every_certified_facet_in_all_three_encodings() {
    let mut s = Session::default();
    run(&mut s, one_cell());
    let state = s.world_state().unwrap();
    let (positions, triangles) = state.body("Lattice").unwrap().body.triangle_mesh().unwrap();
    assert!(positions.iter().all(|p| [p.x, p.y, p.z].iter().all(|c| f64::from(*c as f32) == *c)));
    let expected: Vec<_> = triangles.iter().map(|tri| tri.map(|i| positions[i as usize].to_f32())).collect();
    for format in [solidcraft_io::Format::StlBinary, solidcraft_io::Format::StlAscii] {
        let bytes = solidcraft_io::export(&state, &[], format, "Cell").unwrap();
        assert_eq!(solidcraft_io::read_stl(&bytes).unwrap(), expected);
    }
    let (bytes, _) = solidcraft_io::export_stl_face_solids(&state, &[], solidcraft_io::MeshQuality::default()).unwrap();
    assert_eq!(solidcraft_io::read_stl(&bytes).unwrap(), expected);
}

#[test]
fn a_far_occurrence_cannot_export_an_uncertified_stl() {
    let mut s = Session::default();
    let part = s.execute("component.create", &json!({"name": "Part"})).unwrap();
    s.execute("component.activate", &json!({"component": part["component"]})).unwrap();
    run(&mut s, one_cell());
    s.execute("occurrence.move", &json!({"occurrence": part["occurrence"], "translate": [134217728, 0, 0], "capture": true, "move_grounded": true}))
        .unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
    let state = s.world_state().unwrap();
    let refused = |e| assert!(matches!(e, solidcraft_io::IoError::LatticeMeshDeviation { body: name, format: "STL" } if name == "Lattice"));
    for format in [solidcraft_io::Format::StlBinary, solidcraft_io::Format::StlAscii] {
        refused(solidcraft_io::export(&state, &[], format, "Cell").unwrap_err());
    }
    refused(solidcraft_io::export_stl_face_solids(&state, &[], solidcraft_io::MeshQuality::default()).unwrap_err());
}

#[test]
fn a_saved_lattice_opens_as_the_same_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-lattice-saved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("lattice.sc").to_string_lossy().to_string();
    let mut s = Session::default();
    run(
        &mut s,
        json!({"fill": "octet", "size": 4, "radius": 0.4, "grade": {"from": [0, 0, 0], "to": [0, 0, 4], "end": 0.6}, "min": [0, 0, 0], "max": [4, 4, 4], "tolerance": 0.5, "name": "Core"}),
    );
    let mesh = |session: &Session| {
        let state = session.model.state();
        let (points, triangles) = state.body("Lattice").unwrap().body.triangle_mesh().unwrap();
        (points.to_vec(), triangles.to_vec())
    };
    let authored_mesh = mesh(&s);
    assert!(s.model.saved(&s.doc).is_none());
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
    s.execute("file.revert_saved", &json!({})).unwrap();
    let st = s.model.state();
    let names: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Lattice"]);
    assert_eq!(mesh(&s), authored_mesh);
    assert!(st.body("Lattice").unwrap().lattice_certificate().is_some());
    let feature = s.doc.find_feature("Core").unwrap();
    let solidcraft_doc::FeatureKind::Lattice { spec } = &feature.kind else { panic!("expected the saved lattice") };
    assert_eq!(
        spec.fill,
        solidcraft_feature_lattice::Fill::Struts {
            cell: solidcraft_feature_lattice::CellKind::Octet,
            size: 4.0,
            radius: solidcraft_feature_lattice::Grade::Linear {
                from: solidcraft_feature_lattice::Vec3::ZERO,
                to: solidcraft_feature_lattice::Vec3::new(0.0, 0.0, 4.0),
                start: 0.4,
                end: 0.6,
            },
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refused_lattice_names_its_cause_and_leaves_the_design() {
    let mut s = Session::default();
    for (p, cause) in [
        (json!({"fill": "gyroid", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [4, 4, 4]}), "`radius` is for struts"),
        (json!({"fill": "octet", "size": 4, "level": 0.2, "min": [0, 0, 0], "max": [4, 4, 4]}), "`level` is for a gyroid"),
        (json!({"fill": "octet", "size": 4, "min": [0, 0, 0], "max": [4, 4, 4]}), "need a `radius`"),
        (json!({"fill": "octet", "size": 4, "radius": 2.5, "min": [0, 0, 0], "max": [4, 4, 4]}), "less than half the cell size"),
        (json!({"fill": "gyroid", "size": 4, "level": 2, "min": [0, 0, 0], "max": [4, 4, 4]}), "level must stay between"),
        (json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [4, -4, 4]}), "upper corner"),
        (json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [40, 40, 40], "tolerance": 0.001}), "grid cells"),
    ] {
        let e = s.execute("solid.lattice", &p).unwrap_err().to_string();
        assert!(e.contains(cause), "{p}: {e}");
        assert!(s.doc.features.is_empty(), "{p} changed the design");
    }
}

#[test]
fn modelling_changes_the_lattice_as_an_ordinary_mesh() {
    let mut s = Session::default();
    run(&mut s, one_cell());
    s.execute("solid.scale", &json!({"bodies": ["Lattice"], "factor": 2})).unwrap();
    let state = s.model.state();
    let scaled = state.body("Lattice").unwrap();
    assert!(scaled.body.is_mesh());
    assert!(scaled.lattice_certificate().is_none());
    let bounds = scaled.body.exact_bounds().unwrap();
    assert!((bounds.max.x - 8.0).abs() < 0.5, "the 4 mm cell was not doubled");
    assert!(solidcraft_io::export(&state, &[], solidcraft_io::Format::StlBinary, "Scaled").is_ok());
}

#[test]
fn inactive_lattices_allow_model_cache_reuse() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
    let lattice = run(&mut s, one_cell());
    let base = s.doc.clone();
    for (cmd, params) in
        [("timeline.suppress", json!({"feature": lattice["feature"], "suppressed": true})), ("timeline.rollback", json!({"position": 1}))]
    {
        let mut session = Session { doc: base.clone(), ..Session::default() };
        session.refresh();
        session.execute(cmd, &params).unwrap();
        let saved = session.model.saved(&session.doc).unwrap();
        let adopted = solidcraft_doc::Model::adopt(&session.doc, &saved).unwrap();
        assert_eq!(adopted.state().bodies.len(), 1);
        assert!(Session::provisional_from((*session.doc).clone(), &saved).is_some());
    }
}

#[test]
fn authoring_and_moving_a_graded_lattice_use_the_component_frame() {
    let mut s = Session::default();
    let part = s.execute("component.create", &json!({"name": "Part"})).unwrap();
    let component = &part["component"];
    let occurrence = &part["occurrence"];
    s.execute("occurrence.move", &json!({"occurrence": occurrence, "translate": [20, -8, 12], "capture": true, "move_grounded": true})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    let mut p = one_cell();
    p["name"] = json!("Core");
    p["grade"] = json!({"from": [0, 0, 1], "to": [0, 0, 3], "end": 0.6});
    run(&mut s, p.clone());
    s.execute("component.move_features", &json!({"component": component, "features": ["Core"]})).unwrap();

    let moved = s.doc.find_feature("Core").unwrap();
    assert_eq!(moved.component, component.as_u64().unwrap());
    let solidcraft_doc::FeatureKind::Lattice { spec } = moved.kind else { panic!("expected the moved lattice") };
    let spec_json = serde_json::to_value(spec).unwrap();
    assert_eq!(spec_json["min"], json!([-20.0, 8.0, -12.0]));
    assert_eq!(spec_json["max"], json!([-16.0, 12.0, -8.0]));
    assert_eq!(spec_json["fill"]["radius"]["from"], json!([-20.0, 8.0, -11.0]));
    assert_eq!(spec_json["fill"]["radius"]["to"], json!([-20.0, 8.0, -9.0]));

    s.execute("component.activate", &json!({"component": component})).unwrap();
    p["name"] = json!("Core2");
    run(&mut s, p.clone());
    assert_eq!(s.doc.find_feature("Core2").unwrap().kind, solidcraft_doc::FeatureKind::Lattice { spec });
    s.execute("timeline.copy", &json!({"features": ["Core2"]})).unwrap();
    let pasted = s.execute("timeline.paste", &json!({"translate": [1, 2, 3]})).unwrap();
    let copied = s.doc.feature(pasted["pasted"][0]["id"].as_u64().unwrap()).unwrap();
    let solidcraft_doc::FeatureKind::Lattice { spec } = copied.kind else { panic!("expected the pasted lattice") };
    let spec_json = serde_json::to_value(spec).unwrap();
    assert_eq!(spec_json["min"], json!([-19.0, 10.0, -9.0]));
    assert_eq!(spec_json["max"], json!([-15.0, 14.0, -5.0]));
    assert_eq!(spec_json["fill"]["radius"]["from"], json!([-19.0, 10.0, -8.0]));
    assert_eq!(spec_json["fill"]["radius"]["to"], json!([-19.0, 10.0, -6.0]));

    s.execute("occurrence.move", &json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg", "move_grounded": true})).unwrap();
    p["name"] = json!("Refused");
    let e = s.execute("solid.lattice", &p).unwrap_err().to_string();
    assert!(e.contains("only be reframed by translation"), "{e}");
    assert!(s.doc.find_feature("Refused").is_none());
}

#[test]
fn float_mesh_exports_refuse_to_flatten_a_thin_lattice() {
    let mut s = Session::default();
    let part = s.execute("component.create", &json!({"name": "Part"})).unwrap();
    run(&mut s, json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [0.001, 0.125, 0.125], "tolerance": 0.237}));
    s.execute("occurrence.move", &json!({"occurrence": part["occurrence"], "translate": [524288, 0, 0], "move_grounded": true})).unwrap();
    for transfer in [false, true] {
        if transfer {
            s.execute("component.move_bodies", &json!({"component": 0, "bodies": ["Lattice"]})).unwrap();
        }
        let state = s.world_state().unwrap();
        for format in [solidcraft_io::Format::StlBinary, solidcraft_io::Format::StlAscii] {
            let e = solidcraft_io::export(&state, &[], format, "Thin").unwrap_err();
            assert!(matches!(e, solidcraft_io::IoError::LatticeMeshDeviation { body: name, format: "STL" } if name == "Lattice"));
        }
        assert!(matches!(
            solidcraft_io::export_stl_face_solids(&state, &[], solidcraft_io::MeshQuality::default()),
            Err(solidcraft_io::IoError::LatticeMeshDeviation { body: name, format: "STL" }) if name == "Lattice"
        ));
        assert!(matches!(
            solidcraft_io::export(&state, &[], solidcraft_io::Format::ThreeMf, "Thin"),
            Err(solidcraft_io::IoError::LatticeMeshDeviation { body, format: "3MF" }) if body == "Lattice"
        ));
        let bytes = solidcraft_io::export(&state, &[], solidcraft_io::Format::ThreeMfTagged, "Thin").unwrap();
        let imported = solidcraft_io::mesh_import_feature(&bytes, "thin.3mf").unwrap();
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.kind else { panic!("expected a 3MF mesh") };
        let mesh = &meshes[0];
        let source = state.body("Lattice").unwrap().lattice_certificate().unwrap();
        assert_eq!(mesh.triangles.len(), 3 * source.indices().len());
        let x = || mesh.positions.iter().step_by(3).copied();
        assert!(x().fold(f64::NEG_INFINITY, f64::max) > x().fold(f64::INFINITY, f64::min));
    }
}

#[test]
fn ordinary_3mf_round_trips_certified_float_coordinates() {
    let mut s = Session::default();
    let part = s.execute("component.create", &json!({"name": "Part"})).unwrap();
    run(&mut s, json!({"fill": "cubic", "size": 128, "radius": 16, "min": [0, 0, 0], "max": [128, 128, 128], "tolerance": 8}));
    let shift = 524_288.0625;
    s.execute("occurrence.move", &json!({"occurrence": part["occurrence"], "translate": [shift, 0, 0], "move_grounded": true})).unwrap();
    let state = s.world_state().unwrap();
    let bytes = solidcraft_io::export(&state, &[], solidcraft_io::Format::ThreeMf, "Cell").unwrap();
    let imported = solidcraft_io::mesh_import_feature(&bytes, "cell.3mf").unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.kind else { panic!("expected a 3MF mesh") };
    let source = state.body("Lattice").unwrap().lattice_certificate().unwrap();
    let expected: Vec<_> = source.points().into_iter().flat_map(|p| [p.x + shift, p.y, p.z].map(|v| f64::from(v as f32))).collect();
    assert_eq!(meshes[0].positions, expected);
    assert_eq!(meshes[0].triangles.len(), 3 * source.indices().len());
}

#[test]
fn simulator_writers_refuse_as_built_certificates() {
    let mut s = Session::default();
    run(&mut s, one_cell());
    let state = s.model.state();
    let options = solidcraft_io::SdfOptions {
        name: "Lattice".into(),
        is_static: true,
        model_uris: false,
        folder: String::new(),
        quality: solidcraft_io::MeshQuality::default(),
        bodies: Vec::new(),
        decals: Vec::new(),
        description: String::new(),
    };
    assert!(matches!(solidcraft_io::sdf_model(&s.doc, &state, &options),
        Err(solidcraft_io::IoError::LatticeSimulatorStl(body)) if body == "Lattice"));
    assert!(matches!(solidcraft_io::urdf(&s.doc, &state, "Lattice", &solidcraft_io::UrdfOptions::default()),
        Err(solidcraft_io::IoError::LatticeSimulatorStl(body)) if body == "Lattice"));
}

#[test]
fn parallel_turned_components_accept_lattice_move_and_paste() {
    let mut s = Session::default();
    let a = s.execute("component.create", &json!({"name": "A"})).unwrap();
    let mut p = one_cell();
    p["name"] = json!("Core");
    p["grade"] = json!({"from": [0, 0, 1], "to": [0, 0, 3], "end": 0.6});
    run(&mut s, p);
    let b = s.execute("component.create", &json!({"name": "B", "parent": 0, "activate": false})).unwrap();
    for (part, z) in [(&a, 0), (&b, 20)] {
        s.execute(
            "occurrence.move",
            &json!({"occurrence": part["occurrence"], "axis": [0, 0, 1], "angle": "8 deg", "translate": [0, 0, z], "move_grounded": true}),
        )
        .unwrap();
    }
    s.execute("timeline.copy", &json!({"features": ["Core"]})).unwrap();
    let pasted = s.execute("timeline.paste", &json!({"component": b["component"]})).unwrap();
    let pasted_id = pasted["pasted"][0]["id"].as_u64().unwrap();
    s.execute("component.move_features", &json!({"features": ["Core"], "component": b["component"]})).unwrap();
    for f in [s.doc.find_feature("Core").unwrap(), s.doc.feature(pasted_id).unwrap()] {
        let solidcraft_doc::FeatureKind::Lattice { spec } = f.kind else { panic!("expected a lattice") };
        assert_eq!(f.component, b["component"].as_u64().unwrap());
        assert!(s.model.result(f.id).unwrap().error.is_none());
        assert!((spec.min.z + 20.0).abs() < 1e-9);
        assert!((spec.max.z + 16.0).abs() < 1e-9);
        let solidcraft_feature_lattice::Fill::Struts { radius: solidcraft_feature_lattice::Grade::Linear { from, to, .. }, .. } = spec.fill else {
            panic!("expected a graded lattice")
        };
        assert!((from.z + 19.0).abs() < 1e-9 && (to.z + 17.0).abs() < 1e-9);
    }
}

#[test]
fn native_component_link_can_carry_a_lattice_as_an_ordinary_mesh() {
    let dir = std::env::temp_dir().join(format!("solidcraft-lattice-link-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.sc").to_string_lossy().to_string();
    let mut part = Session::default();
    part.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
    run(&mut part, one_cell());
    part.execute("file.save_as", &json!({"path": path})).unwrap();

    let mut assembly = Session::default();
    assembly.execute("component.insert_design", &json!({"path": path})).unwrap();
    assert_eq!(assembly.doc.links.len(), 1);
    let state = assembly.model.state();
    let mesh = state.bodies.iter().find(|b| b.body.is_mesh()).unwrap();
    assert!(mesh.lattice_certificate().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
