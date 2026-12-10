use std::f64::consts::{PI, SQRT_2};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::record::Vec3;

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

fn small_cell_clip() -> Value {
    json!({"fill": "cubic", "size": 0.01, "radius": 0.004, "min": [1, 0, 0], "max": [1.0001, 0.0001, 0.0001], "tolerance": 0.0001})
}

#[test]
fn reported_deviation_covers_exported_vertices_outside_the_exact_box() {
    let mut s = Session::default();
    let reply = run(&mut s, small_cell_clip());
    let deviation = reply["deviation"].as_f64().unwrap();
    let state = s.world_state().unwrap();
    let bytes = solidcraft_io::export(&state, &[], solidcraft_io::Format::StlBinary, "Clip").unwrap();
    // Every point in the box is within sqrt(2) × 0.0001 mm of the strut on its z edge,
    // inside the 0.004 mm radius, so the exact clipped solid is the whole cuboid.
    let lo = [1.0, 0.0, 0.0];
    let hi = [1.0001, 0.0001, 0.0001];
    let lower_bound = solidcraft_io::read_stl(&bytes)
        .unwrap()
        .into_iter()
        .flatten()
        .map(|vertex| {
            let v = vertex.map(f64::from);
            let outside = |i: usize| (lo[i] - v[i]).max(v[i] - hi[i]).max(0.0);
            outside(0).hypot(outside(1)).hypot(outside(2))
        })
        .fold(0.0, f64::max);
    assert!(lower_bound > 0.0 && deviation >= lower_bound, "box-surface distance is at least {lower_bound}, reported deviation is {deviation}");
}

fn ascii_stl_coordinates(bytes: &[u8], prefix: &str) -> Vec<f64> {
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .filter_map(|line| line.trim().strip_prefix(prefix))
        .flat_map(|vertex| vertex.split_whitespace().map(|coordinate| coordinate.parse::<f64>().unwrap()))
        .collect()
}

fn assert_stl_normals(triangles: &[[[f32; 3]; 3]], normals: &[f64]) {
    assert_eq!(normals.len(), 3 * triangles.len());
    for (facet, (triangle, &[x, y, z])) in triangles.iter().zip(normals.as_chunks::<3>().0).enumerate() {
        let [a, b, c] = triangle.map(|point| Vec3::from(point.map(f64::from)));
        let normal = Vec3::new(x, y, z);
        let winding = (b - a).cross(c - a);
        assert!((normal.len() - 1.0).abs() < 1e-6, "facet {facet} must have a unit normal");
        assert!(normal.dot(winding) > (1.0 - 1e-6) * winding.len(), "facet {facet} normal must follow the winding");
    }
}

#[test]
fn stl_keeps_every_certified_facet_in_all_three_encodings() {
    for params in [one_cell(), small_cell_clip()] {
        let mut s = Session::default();
        run(&mut s, params);
        let state = s.world_state().unwrap();
        let body = state.body("Lattice").unwrap();
        let source = body.lattice_certificate().unwrap();
        let expected: Vec<_> = source.indices().iter().map(|tri| tri.map(|i| source.positions()[i as usize])).collect();
        let (positions, triangles) = body.body.triangle_mesh().unwrap();
        assert_eq!(positions, source.points());
        assert_eq!(triangles, source.indices());
        let expected_coordinates: Vec<_> = expected.iter().flatten().flatten().copied().map(f64::from).collect();
        let check_ascii = |bytes: &[u8]| {
            assert_eq!(solidcraft_io::read_stl(bytes).unwrap(), expected);
            assert_eq!(ascii_stl_coordinates(bytes, "vertex "), expected_coordinates);
            assert_stl_normals(&expected, &ascii_stl_coordinates(bytes, "facet normal "));
        };

        let bytes = solidcraft_io::export(&state, &[], solidcraft_io::Format::StlBinary, "Cell").unwrap();
        assert_eq!(solidcraft_io::read_stl(&bytes).unwrap(), expected);
        let normals: Vec<_> = bytes[84..]
            .as_chunks::<50>()
            .0
            .iter()
            .flat_map(|facet| facet[..12].as_chunks::<4>().0.iter().map(|&word| f64::from(f32::from_le_bytes(word))))
            .collect();
        assert_stl_normals(&expected, &normals);
        let bytes = solidcraft_io::export(&state, &[], solidcraft_io::Format::StlAscii, "Cell").unwrap();
        check_ascii(&bytes);
        let (bytes, _) = solidcraft_io::export_stl_face_solids(&state, &[], solidcraft_io::MeshQuality::default()).unwrap();
        check_ascii(&bytes);
    }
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
    assert_ordinary_mesh_exports(&state, "Lattice");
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

fn assert_ordinary_mesh_exports(state: &solidcraft_doc::ModelState, name: &str) {
    let body = state.body(name).unwrap();
    assert!(body.body.is_mesh());
    assert!(body.lattice_certificate().is_none());
    let bodies = [name.to_owned()];
    for format in [solidcraft_io::Format::StlBinary, solidcraft_io::Format::StlAscii] {
        let bytes = solidcraft_io::export(state, &bodies, format, "Lattice").unwrap();
        assert!(!solidcraft_io::read_stl(&bytes).unwrap().is_empty());
    }
    let (bytes, _) = solidcraft_io::export_stl_face_solids(state, &bodies, solidcraft_io::MeshQuality::default()).unwrap();
    assert!(!solidcraft_io::read_stl(&bytes).unwrap().is_empty());
    for format in [solidcraft_io::Format::ThreeMf, solidcraft_io::Format::ThreeMfTagged] {
        let bytes = solidcraft_io::export(state, &bodies, format, "Lattice").unwrap();
        let (objects, _) = solidcraft_io::read_3mf(&bytes).unwrap();
        assert!(!objects[0].triangles.is_empty());
    }
}

#[test]
fn identity_placement_keeps_the_proof_until_move_or_transfer() {
    let mut s = Session::default();
    let part = s.execute("component.create", &json!({"name": "Part"})).unwrap();
    run(&mut s, one_cell());
    assert!(s.model.state().body("Lattice").unwrap().lattice_certificate().is_some());

    let world = s.world_state().unwrap();
    let certificate = world.body("Lattice").unwrap().lattice_certificate().unwrap();
    let (objects, _) = solidcraft_io::read_3mf(&solidcraft_io::export(&world, &[], solidcraft_io::Format::ThreeMf, "Cell").unwrap()).unwrap();
    assert_eq!(objects[0].positions, certificate.points());
    assert_eq!(objects[0].triangles, certificate.indices());
    s.execute("occurrence.move", &json!({"occurrence": part["occurrence"], "translate": [24, 0, 0], "move_grounded": true})).unwrap();
    let moved = s.world_state().unwrap();
    assert_ordinary_mesh_exports(&moved, "Lattice");
    assert!(moved.body("Lattice").unwrap().body.exact_bounds().unwrap().min.x > 23.0);

    s.execute("component.move_bodies", &json!({"component": 0, "bodies": ["Lattice"]})).unwrap();
    assert!(s.model.state().body("Lattice").unwrap().lattice_certificate().is_none());
    assert_ordinary_mesh_exports(&s.world_state().unwrap(), "Lattice");
}

#[test]
fn lattice_authored_in_a_translated_component_exports_as_an_ordinary_mesh() {
    let mut s = Session::default();
    let part = s.execute("component.create", &json!({"name": "Part"})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence": part["occurrence"], "translate": [20, 0, 0], "capture": true, "move_grounded": true}))
        .unwrap();
    s.execute("component.activate", &json!({"component": part["component"]})).unwrap();
    let mut params = one_cell();
    params["name"] = json!("Translated");
    let reply = run(&mut s, params);
    let name = reply["created_bodies"][0].as_str().unwrap();

    let feature = s.doc.find_feature("Translated").unwrap();
    assert_eq!(feature.component, part["component"].as_u64().unwrap());
    assert!(s.model.state().body(name).unwrap().lattice_certificate().is_some());
    assert_ordinary_mesh_exports(&s.world_state().unwrap(), name);
}

#[test]
fn identity_transfer_drops_the_lattice_certificate() {
    let mut s = Session::default();
    s.execute("component.create", &json!({"name": "Part"})).unwrap();
    run(&mut s, one_cell());
    s.execute("component.move_bodies", &json!({"component": 0, "bodies": ["Lattice"]})).unwrap();
    assert!(s.model.state().body("Lattice").unwrap().lattice_certificate().is_none());
    assert_ordinary_mesh_exports(&s.world_state().unwrap(), "Lattice");
}

#[test]
fn both_3mf_writers_round_trip_the_certified_mesh() {
    for params in [one_cell(), small_cell_clip()] {
        let mut s = Session::default();
        run(&mut s, params);
        let state = s.world_state().unwrap();
        let source = state.body("Lattice").unwrap().lattice_certificate().unwrap();
        for format in [solidcraft_io::Format::ThreeMf, solidcraft_io::Format::ThreeMfTagged] {
            let bytes = solidcraft_io::export(&state, &[], format, "Cell").unwrap();
            let (objects, _) = solidcraft_io::read_3mf(&bytes).unwrap();
            assert_eq!(objects[0].positions, source.points());
            assert_eq!(objects[0].triangles, source.indices());
        }
    }
}

#[test]
fn simulator_writers_export_lattices_as_ordinary_meshes() {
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
    let sdf = solidcraft_io::sdf_model(&s.doc, &state, &options).unwrap();
    let urdf = solidcraft_io::urdf(&s.doc, &state, "Lattice", &solidcraft_io::UrdfOptions::default()).unwrap();
    for files in [sdf.files, urdf.meshes] {
        assert!(files.iter().any(|(name, bytes)| name.ends_with(".stl") && !solidcraft_io::read_stl(bytes).unwrap().is_empty()));
    }
}

#[test]
fn parallel_turned_components_accept_lattice_move_and_paste() {
    for composed in [false, true] {
        let mut s = Session::default();
        let a = s.execute("component.create", &json!({"name": "A"})).unwrap();
        let child = composed.then(|| s.execute("component.create", &json!({"name": "Child", "parent": a["component"]})).unwrap());
        let mut p = one_cell();
        p["name"] = json!("Core");
        p["grade"] = json!({"from": [0, 0, 1], "to": [0, 0, 3], "end": 0.6});
        run(&mut s, p);
        let b = s.execute("component.create", &json!({"name": "B", "parent": 0, "activate": false})).unwrap();
        let angle = if composed { "90 deg" } else { "8 deg" };
        let source_angle = if composed { "45 deg" } else { angle };
        let mut rotations = vec![(&a, source_angle, 0), (&b, angle, 20)];
        if let Some(child) = &child {
            rotations.push((child, source_angle, 0));
        }
        for (part, angle, z) in rotations {
            s.execute(
                "occurrence.move",
                &json!({"occurrence": part["occurrence"], "axis": [0, 0, 1], "angle": angle, "translate": [0, 0, z], "move_grounded": true}),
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
            let solidcraft_feature_lattice::Fill::Struts { radius: solidcraft_feature_lattice::Grade::Linear { from, to, .. }, .. } = spec.fill
            else {
                panic!("expected a graded lattice")
            };
            assert!((from.z + 19.0).abs() < 1e-9 && (to.z + 17.0).abs() < 1e-9);
        }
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
    let world = assembly.world_state().unwrap();
    let linked = world.bodies.iter().find(|b| b.body.is_mesh()).unwrap();
    assert!(mesh.lattice_certificate().is_none());
    assert_ordinary_mesh_exports(&world, &linked.name);
    let _ = std::fs::remove_dir_all(&dir);
}
