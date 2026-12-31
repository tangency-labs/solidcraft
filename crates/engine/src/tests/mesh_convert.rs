use super::*;
use cad_values::Vec3;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, MeshData};

// In src/test_helpers.rs, shared with tests/unit/; other modules' tests name them here.
pub(crate) use super::{imported_box, subdivided_box};

#[test]
fn reduction_persists_a_separate_mesh_for_conversion_and_undo() {
    let mut s = subdivided_box();
    s.selection = vec![crate::Sel::Body { name: "Mesh".into() }];
    let recomputed_before = s.model.recomputed;
    let reply = run(&mut s, "mesh.reduce", json!({"percentage": 40, "name": "Reduce"}));
    assert_eq!(s.model.recomputed - recomputed_before, 1, "only the new reduction should recompute geometry");
    let name = reply["created_bodies"][0].as_str().unwrap().to_owned();
    let original = reply["original_triangles"].as_u64().unwrap();
    let target = reply["target_triangles"].as_u64().unwrap();
    let achieved = reply["achieved_triangles"].as_u64().unwrap();
    assert_eq!(target, (original as f64 * 0.4).floor() as u64);
    assert!(achieved < original);
    assert_eq!(reply["warning"].is_string(), achieved > target);
    let check = |s: &Session| {
        let state = s.model.state();
        assert_eq!(state.body("Mesh").unwrap().body.triangle_mesh().unwrap().1.len() as u64, original);
        let reduced = &state.body(&name).unwrap().body;
        assert_eq!(reduced.triangle_mesh().unwrap().1.len() as u64, achieved);
        assert!(reduced.is_closed_mesh());
        assert_eq!(reduced.color(), Some([0.2, 0.5, 0.8]));
    };
    check(&s);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body(&name).is_none());
    run(&mut s, "edit.redo", json!({}));
    check(&s);
    let mut cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&cold);
    run(&mut cold, "mesh.convert", json!({"body": name}));
    assert!(cold.model.state().body("Mesh").unwrap().body.is_mesh());
    assert!(!cold.model.state().body(&name).unwrap().body.is_mesh());
}

/// Replace source mesh: the reduced mesh takes the source body's place and name, as Repair does,
/// so the browser lists one body and no name is freed for a later body to pick up the source's
/// placement. The source stays in the timeline, and undo brings the full mesh back. Without the
/// option the source stays beside the copy.
#[test]
fn reduction_replaces_the_source_body_when_asked() {
    let mut s = subdivided_box();
    let original = s.model.state().body("Mesh").unwrap().body.triangle_mesh().unwrap().1.len();
    run(&mut s, "mesh.reduce", json!({"body": "Mesh", "percentage": 40, "replace_source": true}));
    let check = |s: &Session| {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "the full mesh is left in the timeline only");
        assert!(state.body("Mesh").unwrap().body.triangle_mesh().unwrap().1.len() < original);
    };
    check(&s);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.state().body("Mesh").unwrap().body.triangle_mesh().unwrap().1.len(), original);
    // The default, as before: a copy beside the source, and the feature saves no field.
    let reply = run(&mut s, "mesh.reduce", json!({"body": "Mesh", "percentage": 40}));
    let state = s.model.state();
    assert!(state.body("Mesh").is_some());
    assert!(state.body(reply["created_bodies"][0].as_str().unwrap()).is_some());
    assert!(!s.doc.to_json().contains("replace_source"));
}

/// Convert Mesh replaces the mesh with the solid by default, as before. Unticking Replace source
/// mesh keeps the mesh and adds the solid beside it as `<mesh> Solid`, also after reopening.
#[test]
fn conversion_keeps_the_mesh_when_not_replacing() {
    let mut s = subdivided_box();
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "replace_source": false}));
    let check = |s: &Session| {
        let state = s.model.state();
        assert!(state.body("Mesh").unwrap().body.is_mesh());
        assert!(!state.body("Mesh Solid").unwrap().body.is_mesh());
        assert_eq!(state.bodies.len(), 2);
    };
    check(&s);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "mesh.convert", json!({"body": "Mesh"}));
    let state = s.model.state();
    assert!(!state.body("Mesh").unwrap().body.is_mesh());
    assert_eq!(state.bodies.len(), 1);
    assert!(!s.doc.to_json().contains("keep_mesh"));
}

/// A solid added beside a kept mesh shows where the mesh does: the mesh's placement is carried
/// into it, warm, after reopening and after the mesh is moved again; a placement of the solid's
/// own wins.
#[test]
fn conversion_beside_a_placed_mesh_keeps_its_placement() {
    let path = std::env::temp_dir().join(format!("solidcraft-convert-placed-{}.stl", std::process::id()));
    let mut source = subdivided_box();
    run(&mut source, "file.save_mesh", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": path, "name": "Scan"}));
    let mesh = s.model.state().bodies[0].name.clone();
    let place = |s: &mut Session, name: &str, x: f64| {
        s.doc_mut().body_offsets.insert(name.to_string(), solidcraft_doc::rigid(Vec3::new(x, 3.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        s.refresh();
    };
    place(&mut s, &mesh, 7.0);
    let bounds = |s: &Session, name: &str| {
        let world = s.world_state().unwrap();
        world.bodies.iter().find(|b| b.definition_name() == name).unwrap().mesh().bounds()
    };
    let origin = bounds(&s, &mesh).min.x - 7.0;
    run(&mut s, "mesh.convert", json!({"body": mesh, "replace_source": false}));
    let solid = s.model.state().bodies.iter().find(|b| b.name != mesh).unwrap().name.clone();
    // `dx`: how far the solid is expected to sit along x from the mesh.
    let check = |s: &Session, mesh_x: f64, dx: f64| {
        let (m, b) = (bounds(s, &mesh), bounds(s, &solid));
        assert!((m.min.x - mesh_x).abs() < 1e-6, "mesh at {m:?}");
        for (a, b) in [(m.min, b.min), (m.max, b.max)] {
            assert!((a.x + dx - b.x).abs() < 1e-6, "mesh {a:?}, solid {b:?}");
            assert!((a.y - b.y).abs() < 1e-6 && (a.z - b.z).abs() < 1e-6, "mesh {a:?}, solid {b:?}");
        }
    };
    check(&s, origin + 7.0, 0.0);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), origin + 7.0, 0.0);
    // A warm evaluation follows the mesh when it is moved again.
    place(&mut s, &mesh, 9.0);
    check(&s, origin + 9.0, 0.0);
    // A placement of the solid's own wins, rather than being composed with the mesh's.
    place(&mut s, &solid, 20.0);
    check(&s, origin + 9.0, 11.0);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), origin + 9.0, 11.0);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn reduction_rejects_invalid_and_unreachable_requests_atomically() {
    let mut s = subdivided_box();
    let before = s.doc.to_json();
    for params in [
        json!({"body":"Mesh"}),
        json!({"body":"Mesh","triangle_count":0}),
        json!({"body":"Mesh","triangle_count":1.5}),
        json!({"body":"Mesh","percentage":0}),
        json!({"body":"Mesh","percentage":100}),
        json!({"body":"Mesh","percentage":-1}),
        json!({"body":"Mesh","percentage":50,"triangle_count":10}),
        json!({"body":"Mesh","triangle_count":100000}),
        json!({"body":"Missing","triangle_count":1}),
    ] {
        assert!(s.execute("mesh.reduce", &params).is_err(), "{params}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn reduction_reports_actual_count_for_a_noisy_mesh() {
    let mut s = subdivided_box();
    let FeatureKind::MeshImport { meshes, .. } = &mut s.doc_mut().features[0].kind else { panic!("mesh") };
    let mut positions = meshes[0].positions.to_vec();
    // Perturb the interior of the top face, retaining the watertight boundary.
    for y in 1..4 {
        for x in 1..4 {
            positions[(25 + y * 5 + x) * 3 + 2] += (x * y) as f64 * 0.013;
        }
    }
    meshes[0].positions = positions.into();
    s.refresh();
    let before = s.model.state().body("Mesh").unwrap().body.triangle_mesh().unwrap().1.len();
    let reply = run(&mut s, "mesh.reduce", json!({"body":"Mesh","percentage":50}));
    let name = reply["created_bodies"][0].as_str().unwrap();
    let state = s.model.state();
    assert_eq!(state.body("Mesh").unwrap().body.triangle_mesh().unwrap().1.len(), before);
    let achieved = state.body(name).unwrap().body.triangle_mesh().unwrap().1.len();
    assert_eq!(reply["achieved_triangles"], achieved);
    assert!(achieved < before);
}

#[test]
fn reduction_reports_zero_area_cleanup_without_editing_the_source() {
    let mut s = subdivided_box();
    let FeatureKind::MeshImport { meshes, .. } = &mut s.doc_mut().features[0].kind else { panic!("mesh") };
    let m = &mut meshes[0];
    let mut positions = m.positions.to_vec();
    let extra = (positions.len() / 3) as u32;
    positions.extend([20., 0., 0., 21., 0., 0., 22., 0., 0.]);
    m.positions = positions.into();
    let mut triangles = m.triangles.to_vec();
    triangles.extend([extra, extra + 1, extra + 2]);
    m.triangles = triangles.into();
    s.refresh();
    let reply = run(&mut s, "mesh.reduce", json!({"body":"Mesh","percentage":40}));
    assert!(reply["warning"].as_str().unwrap().contains("removed 1 zero-area triangle"));
    let state = s.model.state();
    let original = state.body("Mesh").unwrap().body.triangle_mesh().unwrap().1.len();
    assert_eq!(original, 6 * 32 + 1);
    assert_eq!(reply["original_triangles"], original);
    let reduced = &state.body(reply["created_bodies"][0].as_str().unwrap()).unwrap().body;
    assert!(reduced.is_closed_mesh());
}

#[test]
fn reduction_refusal_identifies_the_original_uncertain_triangle() {
    let mut s = subdivided_box();
    let FeatureKind::MeshImport { meshes, .. } = &mut s.doc_mut().features[0].kind else { panic!("mesh") };
    let m = &mut meshes[0];
    let mut positions = m.positions.to_vec();
    let extra = (positions.len() / 3) as u32;
    positions.extend([20., 0., 0., 21., 0., 0., 22., 0., 0.]);
    positions.extend([0., 0., 30., 1e-170, 0., 30., 0., 1e-170, 30.]);
    m.positions = positions.into();
    let mut triangles = m.triangles.to_vec();
    triangles.extend([extra, extra + 1, extra + 2]);
    let original_index = triangles.len() / 3;
    let vertices = [extra + 3, extra + 4, extra + 5];
    triangles.extend(vertices);
    m.triangles = triangles.into();
    s.refresh();
    // Mesh import can weld and renumber vertices. Check against the indexed
    // mesh on the body, which is what Reduce Mesh actually receives.
    let state_before = s.model.state();
    let (_, original_triangles) = state_before.body("Mesh").unwrap().body.triangle_mesh().unwrap();
    let original_triangles = original_triangles.to_vec();
    assert_eq!(original_triangles.len(), original_index + 1);
    let original_vertices = original_triangles[original_index];
    let error = s.execute("mesh.reduce", &json!({"body":"Mesh","percentage":40})).unwrap_err();
    let expected = format!("numerically uncertain triangle at input index {original_index} (zero-based), vertices {original_vertices:?}");
    assert!(error.to_string().contains(&expected), "expected {expected}; got {error}");
    let state = s.model.state();
    let triangles_after = state.body("Mesh").unwrap().body.triangle_mesh().unwrap().1;
    assert_eq!(triangles_after, original_triangles.as_slice());
    assert!(state.body("Mesh Reduced").is_none());
}

/// #36617: two cubes that share one edge can't be reduced. The refusal says how many edges are at
/// fault and where, not only that there is one.
#[test]
fn reduction_refused_over_bad_edges_counts_them_and_names_the_first() {
    let mut stl = String::from("solid cubes\n");
    for corner in [[0.0, 0.0, 0.0], [40.0, 40.0, 0.0]] {
        // Each face from its corner and its two directions, outward, as 4 x 4 squares.
        for (at, u, v) in [
            ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
            ([0.0, 0.0, 40.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 40.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ([40.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ] {
            for (i, j) in (0..16).map(|k| (f64::from(k % 4) * 10.0, f64::from(k / 4) * 10.0)) {
                let p = |a: f64, b: f64| -> [f64; 3] { std::array::from_fn(|k| corner[k] + at[k] + u[k] * a + v[k] * b) };
                let [a, b, c, d] = [p(i, j), p(i + 10.0, j), p(i + 10.0, j + 10.0), p(i, j + 10.0)];
                for triangle in [[a, b, c], [a, c, d]] {
                    stl += "facet normal 0 0 0\nouter loop\n";
                    for [x, y, z] in triangle {
                        stl += &format!("vertex {x} {y} {z}\n");
                    }
                    stl += "endloop\nendfacet\n";
                }
            }
        }
    }
    stl += "endsolid cubes\n";
    let path = std::env::temp_dir().join(format!("solidcraft-reduce-bad-edges-{}.stl", std::process::id()));
    std::fs::write(&path, stl).unwrap();
    let mut s = Session::default();
    let inserted = run(&mut s, "file.insert_mesh", json!({"path": path, "name": "Cubes"}));
    std::fs::remove_file(path).unwrap();
    s.active_component = inserted["component"].as_u64().unwrap();
    let body = s.model.state().bodies[0].name.clone();
    let before = s.doc.to_json();
    let error = s.execute("mesh.reduce", &json!({"body": body, "triangle_count": 200})).unwrap_err().to_string();
    assert!(error.contains("4 edges belong to more than two triangles; the first runs from (40, 40, "), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn reduction_uses_source_component_and_its_placements() {
    let path = std::env::temp_dir().join(format!("solidcraft-reduce-placed-{}.stl", std::process::id()));
    let mut source = subdivided_box();
    run(&mut source, "file.save_mesh", json!({"path": path}));
    let mut s = Session::default();
    let inserted = run(&mut s, "file.insert_mesh", json!({"path": path, "name": "Scan"}));
    let owner = inserted["component"].as_u64().unwrap();
    run(&mut s, "occurrence.copy", json!({"component": "Scan", "translate": [0, 40, 0]}));
    let definition = s.model.state().bodies[0].name.clone();
    s.doc_mut().body_offsets.insert(definition.clone(), solidcraft_doc::rigid(Vec3::new(7.0, 3.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    let second = s.world_state().unwrap().bodies.iter().find(|b| b.name != definition).unwrap().name.clone();
    let context = (s.active_component, s.active_occurrence_path.clone());
    let reply = run(&mut s, "mesh.reduce", json!({"body": second, "triangle_count": 1}));
    assert_eq!((s.active_component, s.active_occurrence_path.clone()), context);
    let name = reply["created_bodies"][0].as_str().unwrap();
    assert_eq!(s.doc.model_body_component(s.model.state().body(name).unwrap()), owner);
    let check = |s: &Session, source_x: f64, derived_x: f64| {
        let world = s.world_state().unwrap();
        let bounds = |definition: &str| {
            let mut boxes: Vec<_> = world.bodies.iter().filter(|b| b.definition_name() == definition).map(|b| b.mesh().bounds()).collect();
            boxes.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
            boxes
        };
        let source = bounds(&definition);
        let reduced = bounds(name);
        assert_eq!(source.len(), 2);
        assert_eq!(reduced.len(), 2);
        for (original, result) in source.iter().zip(&reduced) {
            assert!((original.min.x - source_x).abs() < 1e-8);
            assert!((result.min.x - derived_x).abs() < 1e-8);
            assert!((original.min.y - result.min.y).abs() < 1e-8);
            assert!((original.max.y - result.max.y).abs() < 1e-8);
            assert!((original.min.z - result.min.z).abs() < 1e-8);
            assert!((original.max.z - result.max.z).abs() < 1e-8);
        }
    };
    check(&s, 7.0, 7.0);
    let cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&cold, 7.0, 7.0);
    // A warm evaluation must follow subsequent changes to the source offset.
    s.doc_mut().body_offsets.insert(definition.clone(), solidcraft_doc::rigid(Vec3::new(9.0, 3.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    check(&s, 9.0, 9.0);
    // A separately stored derived-body placement wins, rather than being composed twice.
    s.doc_mut().body_offsets.insert(name.to_string(), solidcraft_doc::rigid(Vec3::new(20.0, 3.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    check(&s, 9.0, 20.0);
    let cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&cold, 9.0, 20.0);
    std::fs::remove_file(path).unwrap();
}

/// An edit keeps the design as it was for undo, and an imported mesh's triangles are shared
/// with that copy, not copied (a scan's are hundreds of megabytes): after an edit and its undo
/// the document holds the same arrays. They still save as plain arrays.
#[test]
fn edits_share_an_imported_meshs_triangles_with_undo() {
    let mut s = imported_box();
    let arrays = |s: &Session| match &s.doc.features[0].kind {
        FeatureKind::MeshImport { meshes, .. } => (meshes[0].positions.clone(), meshes[0].triangles.clone()),
        other => panic!("{other:?}"),
    };
    let (positions, triangles) = arrays(&s);
    run(&mut s, "parameters.add", json!({"name":"size","expression":"2","unit":""}));
    let (p, t) = arrays(&s);
    assert!(std::sync::Arc::ptr_eq(&p, &positions) && std::sync::Arc::ptr_eq(&t, &triangles), "shared after an edit");
    run(&mut s, "edit.undo", json!({}));
    let (p, t) = arrays(&s);
    assert!(std::sync::Arc::ptr_eq(&p, &positions) && std::sync::Arc::ptr_eq(&t, &triangles), "shared after undo");
    let saved = serde_json::to_value(MeshData {
        name: "M".into(),
        positions: vec![1.5, 2.0, 3.0].into(),
        triangles: vec![0, 0, 0].into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    })
    .unwrap();
    assert_eq!(saved, json!({"name":"M","positions":[1.5,2.0,3.0],"triangles":[0,0,0]}));
    let back: MeshData = serde_json::from_value(saved).unwrap();
    assert_eq!(&back.positions[..], &[1.5, 2.0, 3.0]);
}

#[test]
fn fan_diagonals_round_trip_and_an_older_design_has_none() {
    // Marks save as plain pairs of vertex indices and come back as they went (#26924).
    let saved = serde_json::to_value(MeshData {
        name: "Quad".into(),
        positions: vec![0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0.].into(),
        triangles: vec![0, 1, 2, 0, 2, 3].into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: vec![0, 2].into(),
    })
    .unwrap();
    assert_eq!(saved["fan_diagonals"], json!([0, 2]));
    let back: MeshData = serde_json::from_value(saved).unwrap();
    assert_eq!(&back.fan_diagonals[..], &[0, 2]);
    // What an older design holds: no key at all, and the mesh loads with no marks.
    let old = json!({"name":"Box","positions":[0.,0.,0.,1.,0.,0.,0.,1.,0.],"triangles":[0,1,2]});
    let back: MeshData = serde_json::from_value(old).unwrap();
    assert!(back.fan_diagonals.is_empty());
}

#[test]
fn mesh_conversion_is_parametric_undoable_and_editable_after_cold_reopen() {
    let mut s = imported_box();
    run(&mut s, "parameters.add", json!({"name":"size","expression":"1","unit":""}));
    run(&mut s, "solid.scale", json!({"bodies":["Mesh"],"factor":"size","name":"Mesh scale"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","tolerance":"0.01 mm","name":"Reconstructed prism"}));
    let check = |s: &Session| {
        let feature = s.doc.features.iter().find(|f| matches!(&f.kind, FeatureKind::MeshConvert { .. })).unwrap();
        assert!(
            serde_json::to_value(feature).unwrap().get("reconstruction").is_none(),
            "the current converter does not persist a legacy reconstruction mode"
        );
        let state = s.model.state();
        let body = &state.body("Mesh").unwrap().body;
        assert!(!body.is_mesh());
        assert_eq!(body.faces(0.01).unwrap().len(), 6);
        assert_eq!(body.color(), Some([0.2, 0.5, 0.8]));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    };
    check(&s);
    assert!((volume(&mut s) - 6000.).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
    run(&mut s, "edit.redo", json!({}));
    check(&s);
    run(&mut s, "parameters.change", json!({"name":"size","expression":"2"}));
    check(&s);
    assert!((volume(&mut s) - 48000.).abs() < 1e-5);
    let mut cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&cold);
    assert!((volume(&mut cold) - 48000.).abs() < 1e-5);
    run(&mut cold, "solid.fillet", json!({"body":"Mesh","edges":[[0,20,60]],"radius":2}));
    assert!(volume(&mut cold) < 48000.);
    assert!(cold.model.results.iter().all(|r| r.error.is_none()));
}

fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

fn assert_no_errors(s: &Session) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// Features before the conversion keep the mesh's name, features after it take the solid's (#31973).
#[test]
fn a_converted_solid_takes_its_new_name_and_every_feature_still_builds() {
    let mut s = imported_box();
    run(&mut s, "solid.scale", json!({"bodies":["Mesh"],"factor":2}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh"}));
    run(&mut s, "solid.fillet", json!({"body":"Mesh","edges":[[0,20,60]],"radius":2}));
    let before = volume(&mut s);
    let renamed = run(&mut s, "body.rename", json!({"body":"Mesh","name":"block"}));
    assert_eq!(renamed["name"], "block");
    let check = |s: &mut Session, name: &str| {
        assert_no_errors(s);
        assert_eq!(body_names(s), [name]);
        assert!((volume(s) - before).abs() < 1e-6);
    };
    check(&mut s, "block");
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut reopened, "block");
    run(&mut reopened, "solid.fillet", json!({"body":"block","edges":[[20,20,60]],"radius":2}));
    assert_no_errors(&reopened);
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, "Mesh");
    run(&mut s, "edit.redo", json!({}));
    check(&mut s, "block");
    run(&mut s, "body.rename", json!({"body":"block","name":"lid"}));
    check(&mut s, "lid");
    run(&mut s, "body.rename", json!({"body":"lid","name":"Mesh"}));
    check(&mut s, "Mesh");
}

/// With the history rolled back to the mesh, a new mesh name reaches a solid still named after
/// it, and leaves a solid with a name of its own alone (#31973).
#[test]
fn a_converted_solid_follows_its_meshs_new_name_until_it_has_its_own() {
    for own in [false, true] {
        let mut s = imported_box();
        run(&mut s, "mesh.convert", json!({"body":"Mesh"}));
        run(&mut s, "solid.fillet", json!({"body":"Mesh","edges":[[0,10,30]],"radius":2}));
        if own {
            run(&mut s, "body.rename", json!({"body":"Mesh","name":"lid"}));
        }
        run(&mut s, "timeline.rollback", json!({"position":1}));
        assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
        run(&mut s, "body.rename", json!({"body":"Mesh","name":"block"}));
        run(&mut s, "timeline.roll_to_end", json!({}));
        assert_no_errors(&s);
        assert_eq!(body_names(&s), [if own { "lid" } else { "block" }]);
    }
}

#[test]
fn a_solid_converted_in_a_component_takes_its_new_name_there() {
    let mut s = Session::default();
    let (body, owner) = insert_box_mesh(&mut s, "rename");
    run(&mut s, "mesh.convert", json!({"body":body}));
    run(&mut s, "body.rename", json!({"body":body,"name":"block"}));
    for s in [&s, &Session::new(Document::from_json(&s.doc.to_json()).unwrap())] {
        assert_no_errors(s);
        let state = s.model.state();
        assert_eq!(s.doc.model_body_component(state.body("block").expect("the new name")), owner);
    }
}

/// Up to 0.64.0 the solid always had its mesh's name and a stored one was ignored: such a design
/// opens as it was, with the features that use the shown name (#31973).
#[test]
fn an_older_design_keeps_its_converted_solids_shown_name() {
    let mut s = imported_box();
    run(&mut s, "mesh.convert", json!({"body":"Mesh"}));
    run(&mut s, "solid.fillet", json!({"body":"Mesh","edges":[[0,10,30]],"radius":2}));
    let mut file: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    file["features"][1]["body_names"] = json!(["block"]);
    let open = |file: &serde_json::Value| Session::new(Document::from_json(&file.to_string()).unwrap());
    assert_eq!(body_names(&open(&file)), ["block"], "a design of this format uses the stored name");
    crate::format_test_util::saved_without(&mut file, "mesh-convert-body-name");
    let older = open(&file);
    assert_no_errors(&older);
    assert_eq!(body_names(&older), ["Mesh"]);
}

#[test]
fn a_closed_nonprismatic_mesh_converts_to_a_faceted_solid() {
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "tetrahedron.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: vec![0., 0., 0., 8., 0., 0., 0., 8., 0., 0., 0., 8.].into(),
                triangles: vec![0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3].into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        None,
    )
    .unwrap();
    let mut s = Session::new(doc);
    run(&mut s, "mesh.convert", json!({"body":"Mesh"}));
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &reopened] {
        let state = session.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        assert_eq!(measurement.merged.face_types.get("plane"), Some(&4));
        assert!((measurement.volume - 512. / 6.).abs() < 1e-6);
    }
}

/// A closed 30 x 20 x 10 mm box whose edge `y = 0, z = 10` the top splits at x = 6 and 12 and the
/// front at x = 18 and 24, the sides joined by four zero-area facets. It converts to the box, 6000
/// mm3 and six planes, with Repair mesh first and without (#38555).
#[test]
fn a_box_with_a_strip_of_zero_area_facets_converts_with_and_without_repair() {
    for repair in [false, true] {
        let mut doc = Document::default();
        // The eight corners, then x = 6, 12, 18 and 24 along the split edge.
        let positions = vec![
            0., 0., 0., 30., 0., 0., 30., 20., 0., 0., 20., 0., 0., 0., 10., 30., 0., 10., 30., 20., 10., 0., 20., 10., 6., 0., 10., 12., 0., 10.,
            18., 0., 10., 24., 0., 10.,
        ];
        let triangles = vec![
            0, 3, 2, 0, 2, 1, 4, 6, 7, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7, 0, 1, 5, 0, 5, 11, 0, 11, 10, 0, 10, 4, 6, 4, 8, 6, 8,
            9, 6, 9, 5, 4, 10, 8, 8, 10, 11, 8, 11, 9, 9, 11, 5,
        ];
        doc.add_feature(
            FeatureKind::MeshImport {
                file: "strip-box.stl".into(),
                meshes: vec![MeshData {
                    name: "Mesh".into(),
                    positions: positions.into(),
                    triangles: triangles.into(),
                    color: None,
                    corner_normals: Default::default(),
                    fan_diagonals: Default::default(),
                }],
            },
            None,
        )
        .unwrap();
        let mut s = Session::new(doc);
        run(&mut s, "mesh.convert", json!({"body": "Mesh", "repair": repair}));
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh(), "repair {repair}");
        assert!(solid.validity().is_empty(), "repair {repair}");
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        assert_eq!(measurement.merged.face_types.get("plane"), Some(&6), "repair {repair}");
        assert!((measurement.volume - 6000.).abs() < 1e-6, "repair {repair}: {}", measurement.volume);
    }
}

/// A mesh body "Mesh" of `facets`, each given by its corners, as an STL file of them reads: the
/// coordinates to single precision, and the corners numbered where they first come.
fn mesh_of_facets(facets: &[[[f64; 3]; 3]]) -> Session {
    let mut corners: Vec<[f64; 3]> = Vec::new();
    let mut triangles = Vec::new();
    for corner in facets.iter().flatten().map(|corner| corner.map(|c| f64::from(c as f32))) {
        let at = corners.iter().position(|c| *c == corner).unwrap_or_else(|| {
            corners.push(corner);
            corners.len() - 1
        });
        triangles.push(u32::try_from(at).unwrap());
    }
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "public-safe-facets.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: corners.into_iter().flatten().collect(),
                triangles: triangles.into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    Session::new(doc)
}

/// A closed 30 x 20 x 10 mm box whose edge `y = 20, z = 10` the top splits at x = 4.35, 13.8,
/// 16.95 and 27.45 and the back at x = 4.35, 4.8 and 13.5: the two sides share the split point at
/// 4.35, so the stretch from 0 to it has four facets, two of them of no area. The repair takes the
/// two with area off it and fills the hole with a notch, the tetrahedron of that stretch,
/// `(15, 10, 10)` and `(30, 20, 0)`. The order of the facets matters.
const BOX_THE_REPAIR_NOTCHES: [[[f64; 3]; 3]; 28] = [
    [[13.8, 20., 10.], [0., 20., 10.], [4.35, 20., 10.]],
    [[30., 20., 10.], [13.5, 20., 10.], [4.8, 20., 10.]],
    [[30., 20., 0.], [0., 20., 0.], [0., 20., 10.]],
    [[0., 0., 0.], [30., 0., 0.], [30., 0., 10.]],
    [[15., 10., 10.], [13.8, 20., 10.], [4.35, 20., 10.]],
    [[30., 20., 0.], [13.5, 20., 10.], [30., 20., 10.]],
    [[16.95, 20., 10.], [0., 20., 10.], [13.8, 20., 10.]],
    [[0., 20., 0.], [0., 0., 10.], [0., 20., 10.]],
    [[27.45, 20., 10.], [0., 20., 10.], [16.95, 20., 10.]],
    [[15., 10., 10.], [0., 20., 10.], [0., 0., 10.]],
    [[30., 0., 0.], [30., 20., 10.], [30., 0., 10.]],
    [[15., 10., 10.], [16.95, 20., 10.], [13.8, 20., 10.]],
    [[15., 10., 10.], [30., 20., 10.], [27.45, 20., 10.]],
    [[15., 10., 10.], [0., 0., 10.], [30., 0., 10.]],
    [[15., 10., 10.], [30., 0., 10.], [30., 20., 10.]],
    [[0., 0., 0.], [30., 0., 10.], [0., 0., 10.]],
    [[30., 0., 0.], [30., 20., 0.], [30., 20., 10.]],
    [[0., 0., 0.], [0., 20., 0.], [30., 20., 0.]],
    [[30., 20., 0.], [0., 20., 10.], [4.35, 20., 10.]],
    [[30., 20., 0.], [4.8, 20., 10.], [13.5, 20., 10.]],
    [[27.45, 20., 10.], [4.35, 20., 10.], [0., 20., 10.]],
    [[0., 20., 0.], [0., 0., 0.], [0., 0., 10.]],
    [[15., 10., 10.], [4.35, 20., 10.], [0., 20., 10.]],
    [[15., 10., 10.], [27.45, 20., 10.], [16.95, 20., 10.]],
    [[30., 20., 10.], [4.8, 20., 10.], [27.45, 20., 10.]],
    [[30., 20., 0.], [4.35, 20., 10.], [4.8, 20., 10.]],
    [[27.45, 20., 10.], [4.8, 20., 10.], [4.35, 20., 10.]],
    [[0., 0., 0.], [30., 20., 0.], [30., 0., 0.]],
];

/// The solid "Mesh" of `s` is the closed 30 x 20 x 10 mm box: 6000 mm3 on six planes.
fn assert_box_of_6000(s: &Session, case: &str) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{case}: {:?}", s.model.results);
    let state = s.model.state();
    let solid = &state.body("Mesh").unwrap().body;
    assert!(!solid.is_mesh(), "{case}");
    assert!(solid.validity().is_empty(), "{case}");
    assert_eq!(solid.face_count(), 6, "{case}");
    let measurement = solidcraft_kernel::measure(solid).unwrap();
    assert_eq!(measurement.merged.face_types.get("plane"), Some(&6), "{case}");
    assert!((measurement.volume - 6000.).abs() < 1e-6, "{case}: {}", measurement.volume);
}

/// #38555: the repair cuts a notch of 1/3 x (4.35 x 10 / 2) x 10 = 72.5 mm3 into this box and the
/// repaired mesh is refused for its open edges, so the mesh is converted as it was given: the
/// whole box, 30 x 20 x 10 = 6000 mm3, as without the repair, never 5927.5 mm3 on nine faces, and
/// the step says that the repair was not used (#40802). Reopened, the saved step gives the same.
#[test]
fn a_box_the_repair_would_notch_converts_whole_with_and_without_repair() {
    for repair in [false, true] {
        let mut s = mesh_of_facets(&BOX_THE_REPAIR_NOTCHES);
        run(&mut s, "mesh.convert", json!({"body": "Mesh", "repair": repair}));
        let cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        for (s, case) in [(&s, "converted"), (&cold, "reopened")] {
            assert_box_of_6000(s, &format!("repair {repair}, {case}"));
            let said = s.model.results.last().unwrap().warning.as_deref();
            let without = "The repaired mesh still had open edges, so the mesh was converted as it is, without the repair.";
            assert_eq!(said, repair.then_some(without), "repair {repair}, {case}");
        }
    }
}

/// The twelve facets of the box from `lo` to `hi`, turned outward.
fn box_facets(lo: [f64; 3], hi: [f64; 3]) -> Vec<[[f64; 3]; 3]> {
    let at = |x: usize, y: usize, z: usize| [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]];
    let [a, b, c, d] = [at(0, 0, 0), at(1, 0, 0), at(1, 1, 0), at(0, 1, 0)];
    let [e, f, g, h] = [at(0, 0, 1), at(1, 0, 1), at(1, 1, 1), at(0, 1, 1)];
    let sides = [[a, d, c, b], [e, f, g, h], [a, b, f, e], [b, c, g, f], [c, d, h, g], [d, a, e, h]];
    sides.iter().flat_map(|[p, q, r, s]| [[*p, *q, *r], [*p, *r, *s]]).collect()
}

/// The box the repair notches with an 8 x 8 mm post through it, 5 mm out of both sides: 6000 mm3
/// and 1280 mm3, which share 640 mm3. The step says that the repair was not used, and with it what
/// became of the overlap: united, 6640 mm3, there is nothing more to say; a design from before
/// parts were united keeps 7280 mm3 and says so; and 256 loose cubes of 1 mm3 are more parts than
/// are united, so 7536 mm3 may be too high.
#[test]
fn a_conversion_without_the_repair_also_says_what_became_of_overlapping_parts() {
    let without = "The repaired mesh still had open edges, so the mesh was converted as it is, without the repair.";
    let kept = "Parts of the mesh may overlap, so the body's volume may be too high. The body is kept as an older version made it; a new Convert Mesh tries to unite the parts.";
    let left = "Parts of the mesh may still overlap and couldn't be united, so the body's volume may be too high.";
    for (older, cubes, volume, said) in
        [(false, 0, 6640., without.to_string()), (true, 0, 7280., format!("{without} {kept}")), (false, 256, 7536., format!("{without} {left}"))]
    {
        let mut facets = BOX_THE_REPAIR_NOTCHES.to_vec();
        facets.extend(box_facets([3., 4., -5.], [11., 12., 15.]));
        for i in 0..cubes {
            let [x, y] = [f64::from(i % 16) * 3., 40. + f64::from(i / 16) * 3.];
            facets.extend(box_facets([x, y, 0.], [x + 1., y + 1., 1.]));
        }
        let mut doc = (*mesh_of_facets(&facets).doc).clone();
        let convert = json!({"type": "mesh_convert", "body": "Mesh", "tolerance": "0.05 mm", "repair": true, "parts_apart": older});
        doc.add_feature(serde_json::from_value(convert).unwrap(), None).unwrap();
        let s = Session::new(doc);
        let result = s.model.results.last().unwrap();
        assert!(result.error.is_none(), "older {older}, {cubes} cubes: {:?}", result.error);
        assert_eq!(result.warning.as_deref(), Some(said.as_str()), "older {older}, {cubes} cubes");
        let got = solidcraft_kernel::measure(&s.model.state().body("Mesh").unwrap().body).unwrap().volume;
        assert!((got - volume).abs() < 1e-6, "older {older}, {cubes} cubes: {got} of {volume}");
    }
}

/// The repaired mesh is still the one converted where it converts: a 30 x 20 x 10 mm box, 6000 mm3
/// on six planes, whose edge `y = 0, z = 10` the top splits at x = 10 and the front at x = 20, with
/// two facets of no area between them and a facet of its bottom given twice. As given it is
/// refused for the doubled facet, so only the repaired mesh can give the box.
#[test]
fn a_repaired_mesh_that_converts_is_the_one_converted() {
    let [a, b, c, d] = [[0., 0., 0.], [30., 0., 0.], [30., 20., 0.], [0., 20., 0.]];
    let [e, f, g, h] = [[0., 0., 10.], [30., 0., 10.], [30., 20., 10.], [0., 20., 10.]];
    let (top, front) = ([10., 0., 10.], [20., 0., 10.]);
    let facets = [
        [a, d, c],
        [a, c, b],
        [e, g, h],
        [g, e, top],
        [g, top, f],
        [b, c, g],
        [b, g, f],
        [c, d, h],
        [c, h, g],
        [d, a, e],
        [d, e, h],
        [a, b, f],
        [a, f, front],
        [a, front, e],
        [e, front, top],
        [top, front, f],
        [a, c, b],
    ];
    let mut s = mesh_of_facets(&facets);
    assert!(s.execute("mesh.convert", &json!({"body": "Mesh"})).is_err(), "the doubled facet is refused as given");
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "repair": true}));
    assert_box_of_6000(&s, "repaired");
    assert_eq!(s.model.results.last().unwrap().warning, None, "the repair was used");
}

/// The box the repair notches, with a facet of its bottom given twice. The repair drops the second
/// copy, which leaves that box, so the repaired mesh is refused for its open edges; the mesh as
/// given is refused too, for the three edges of the doubled facet, which three facets share. The
/// refusal is the repaired mesh's: it counts open edges, and the given mesh has none.
#[test]
fn a_mesh_refused_repaired_and_as_given_keeps_the_repaired_refusal() {
    let mut facets = BOX_THE_REPAIR_NOTCHES.to_vec();
    facets.push(facets[27]);
    let mut s = mesh_of_facets(&facets);
    let before = s.doc.to_json();
    let refused = s.execute("mesh.convert", &json!({"body": "Mesh", "repair": true})).unwrap_err().to_string();
    assert!(refused.contains("mesh must be closed") && refused.contains("open edges"), "{refused}");
    assert!(!refused.contains("found 0 open edges"), "{refused}");
    assert_eq!(s.doc.to_json(), before, "a refused conversion leaves the design as it was");
    let as_given = s.execute("mesh.convert", &json!({"body": "Mesh"})).unwrap_err().to_string();
    assert!(as_given.contains("found 0 open edges, 3 non-manifold edges"), "{as_given}");
}

/// A 10 x 20 x 30 mm box mesh with its top missing, one side facet given twice and a stray
/// facet beside it: what downloaded STL files often look like (#22922).
fn damaged_box() -> Session {
    let mut doc = Document::default();
    let positions = vec![
        0., 0., 0., 10., 0., 0., 10., 20., 0., 0., 20., 0., 0., 0., 30., 10., 0., 30., 10., 20., 30., 0., 20., 30., 40., 0., 0., 41., 0., 0., 40.,
        1., 0.,
    ];
    // The box's facets without the top ([4, 5, 6], [4, 6, 7]), the side [0, 1, 5] twice, and a
    // stray facet at x = 40.
    let triangles = vec![0, 2, 1, 0, 3, 2, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7, 0, 1, 5, 8, 9, 10];
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "public-safe-damaged-box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: positions.into(),
                triangles: triangles.into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    Session::new(doc)
}

/// T-3005: a lone flat sheet (a 10 x 10 mm square of two facets) is refused as open, but Repair
/// mesh cannot close it either, so the refusal does not send the user to that option: it is
/// refused unchanged, and the repair on is refused too.
#[cfg(feature = "mesh-convert")]
#[test]
fn an_open_sheet_the_repair_cannot_close_gets_no_repair_hint() {
    let mut doc = Document::default();
    let positions = vec![0., 0., 0., 10., 0., 0., 10., 10., 0., 0., 10., 0.];
    let triangles = vec![0, 1, 2, 0, 2, 3];
    let mesh = MeshData {
        name: "Sheet".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature(FeatureKind::MeshImport { file: "public-safe-sheet.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    let mut s = Session::new(doc);
    for method in ["standard", "reconstruct"] {
        let refused = s.execute("mesh.convert", &json!({"body": "Sheet", "method": method})).unwrap_err().to_string();
        assert!(!refused.contains("Repair mesh"), "{method}: no hint the repair cannot follow: {refused}");
    }
    assert!(s.execute("mesh.convert", &json!({"body": "Sheet", "repair": true})).is_err(), "the repair leaves the sheet open");
}

/// The `repair` field the Convert Mesh feature is saved with, if any.
fn saved_repair(s: &Session) -> Option<serde_json::Value> {
    let feature = s.doc.features.iter().find(|f| matches!(&f.kind, FeatureKind::MeshConvert { .. })).unwrap();
    let saved = serde_json::to_value(feature).unwrap();
    let mut found = None;
    let mut stack = vec![&saved];
    while let Some(value) = stack.pop() {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(repair) = map.get("repair") {
                    found = Some(repair.clone());
                }
                stack.extend(map.values());
            }
            serde_json::Value::Array(items) => stack.extend(items),
            _ => {}
        }
    }
    found
}

#[test]
fn repair_mesh_first_converts_a_damaged_mesh_that_is_refused_without_it() {
    let mut s = damaged_box();
    let before = s.doc.to_json();
    let refused = s.execute("mesh.convert", &json!({"body": "Mesh"})).unwrap_err().to_string();
    assert!(refused.contains("closed"), "{refused}");
    assert_eq!(s.doc.to_json(), before, "a refused conversion leaves the design as it was");

    run(&mut s, "mesh.convert", json!({"body": "Mesh", "repair": true, "name": "Repaired"}));
    let check = |s: &mut Session| {
        let feature = s.doc.find_feature("Repaired").unwrap();
        assert!(matches!(feature.kind, FeatureKind::MeshConvert { repair: true, .. }));
        {
            let state = s.model.state();
            let solid = &state.body("Mesh").unwrap().body;
            assert!(!solid.is_mesh());
            assert!(solid.validity().is_empty());
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        // The hole is filled in the plane of the top; nothing else moved.
        assert!((volume(s) - 6000.).abs() < 1e-6, "{}", volume(s));
    };
    check(&mut s);
    assert_eq!(saved_repair(&s), Some(serde_json::Value::Bool(true)), "the option is saved with the feature");
    let mut cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut cold);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
}

/// T-3005: an open mesh refused with Repair mesh first off names that option, by either method,
/// since it is what closes the mesh and drops repeated facets; the refusal itself is kept. With the option on
/// the same mesh converts, so the hint points at a step that works.
#[cfg(feature = "mesh-convert")]
#[test]
fn an_open_mesh_refused_without_repair_names_repair_mesh_first() {
    let mut s = damaged_box();
    for method in ["standard", "reconstruct"] {
        let refused = s.execute("mesh.convert", &json!({"body": "Mesh", "method": method})).unwrap_err().to_string();
        let hint =
            "; Repair mesh first (under Options) closes this mesh, filling its holes and dropping repeated facets: turn it on and convert again";
        let why = refused.strip_suffix(hint).unwrap_or_else(|| panic!("{method}: the hint ends the refusal: {refused}"));
        assert!(why.contains("edge"), "the refusal's own reason is kept, {method}: {refused}");
    }
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "repair": true}));
    assert!(!s.model.state().body("Mesh").unwrap().body.is_mesh(), "the hint's step converts the mesh");
}

/// Where finding out whether Repair mesh would close the mesh takes most of the repair's own work,
/// the refusal names the option and promises nothing: a hundred long facets with an open edge each
/// along the open edge of a strip of a thousand facets.
#[cfg(feature = "mesh-convert")]
#[test]
fn an_open_mesh_whose_repair_is_long_work_says_repair_mesh_first_may_close_it() {
    let mut s = cube_mesh(|positions, triangles| {
        positions.clear();
        triangles.clear();
        let strip = 1_000_u32;
        for i in 0..=strip {
            positions.extend([0.1 * f64::from(i), 0., 0.]);
        }
        for i in 0..strip {
            triangles.extend([i + 1, i, strip + 1 + i]);
            positions.extend([0.1 * f64::from(i) + 0.05, 3., 0.]);
        }
        for i in 0..100_u32 {
            let (first, by) = (2 * strip + 1 + 3 * i, f64::from(i));
            let past = 0.005 * (by + 1.);
            positions.extend([-past, 0., 0., 100. + past, 0., 0., 50., -10. - 0.01 * by, 5. + 0.02 * by]);
            triangles.extend([first, first + 1, first + 2]);
        }
    });
    let refused = s.execute("mesh.convert", &json!({"body": "Mesh"})).unwrap_err().to_string();
    assert!(refused.ends_with("; Repair mesh first (under Options) may close this mesh: turn it on and convert again"), "{refused}");
}

/// T-3005: the hint is only for a refusal about the mesh's edges. The same open mesh refused for
/// a zero tolerance, which Repair mesh cannot fix, keeps its message as it was, by either method.
#[cfg(feature = "mesh-convert")]
#[test]
fn an_open_mesh_refused_for_its_tolerance_does_not_name_repair_mesh_first() {
    let mut s = damaged_box();
    for method in ["standard", "reconstruct"] {
        let refused = s.execute("mesh.convert", &json!({"body": "Mesh", "method": method, "tolerance": 0})).unwrap_err().to_string();
        assert!(refused.contains("tolerance"), "refused for the tolerance, {method}: {refused}");
        assert!(!refused.contains("Repair mesh first"), "no hint for a tolerance refusal, {method}: {refused}");
    }
}

/// Repair mesh first and the Reconstruct method together: the damaged box is repaired, then
/// rebuilt on its six planes, and both options are saved and replay after a cold reopen.
#[test]
fn repair_mesh_first_then_reconstruct_rebuilds_a_damaged_box_on_planes() {
    let mut s = damaged_box();
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "tolerance": "0.01 mm", "repair": true, "method": "reconstruct", "name": "Rebuilt"}));
    let check = |s: &Session| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        assert_eq!(measurement.merged.face_types.get("plane"), Some(&6), "{:?}", measurement.merged.face_types);
        // The hole is filled in the plane of the top, so the box keeps its 10 x 20 x 30 mm.
        assert!((measurement.volume - 6000.).abs() < 1e-6, "{}", measurement.volume);
    };
    check(&s);
    assert_eq!(saved_repair(&s), Some(serde_json::Value::Bool(true)));
    assert!(s.doc.to_json().contains("\"method\": \"reconstruct\"") || s.doc.to_json().contains("\"method\":\"reconstruct\""));
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()));
}

/// A 10 mm cube mesh named "Mesh" from `positions` and `triangles` beyond its 8 corners and the
/// 12 facets of its sides, as `damage` leaves them.
fn cube_mesh(damage: impl Fn(&mut Vec<f64>, &mut Vec<u32>)) -> Session {
    let mut positions = vec![0., 0., 0., 10., 0., 0., 10., 10., 0., 0., 10., 0., 0., 0., 10., 10., 0., 10., 10., 10., 10., 0., 10., 10.];
    let mut triangles = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
    damage(&mut positions, &mut triangles);
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "public-safe-cube.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: positions.into(),
                triangles: triangles.into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    Session::new(doc)
}

/// The top's facet [4, 5, 6] replaced, per `top`, after the cube's other facets.
fn replace_top(triangles: &mut Vec<u32>, top: &[u32]) {
    let at = triangles.chunks(3).position(|t| t == [4, 5, 6]).unwrap() * 3;
    triangles.drain(at..at + 3);
    triangles.extend_from_slice(top);
}

#[test]
fn repair_mesh_first_keeps_the_shape_of_meshes_whose_facets_have_no_area_or_fold_over() {
    // The repair takes out a facet of no area and lays a fold flat without moving the surface:
    // these cubes still convert to the exact box. (The faceted path, which shapes that are no
    // box take, fails its checks on such facets without the repair; see #25209.)
    // A facet of no area along the top front edge (#11406, #17885): the top meets a corner
    // half way along that edge, the front does not.
    let flat_facet = |p: &mut Vec<f64>, t: &mut Vec<u32>| {
        p.extend([5., 0., 10.]);
        replace_top(t, &[4, 8, 6, 8, 5, 6, 4, 5, 8]);
    };
    // The top folded back on itself in its plane (#25209): a fan about a corner pushed out past
    // the right edge, so the fan's facet on that edge looks down under the others.
    let folded = |p: &mut Vec<f64>, t: &mut Vec<u32>| {
        p.extend([15., 5., 10.]);
        let at = t.chunks(3).position(|f| f == [4, 6, 7]).unwrap() * 3;
        t.drain(at..at + 3);
        replace_top(t, &[4, 5, 8, 5, 6, 8, 6, 7, 8, 7, 4, 8]);
    };
    for (name, damage) in [("flat facet", &flat_facet as &dyn Fn(&mut Vec<f64>, &mut Vec<u32>)), ("fold", &folded)] {
        let mut s = cube_mesh(damage);
        run(&mut s, "mesh.convert", json!({"body": "Mesh", "repair": true}));
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        assert_eq!(solid.faces(0.01).unwrap().len(), 6, "{name}: the repaired cube is a box again");
        drop(state);
        assert!((volume(&mut s) - 1000.).abs() < 1e-6, "{name}");
    }
}

#[test]
fn a_convert_without_repair_saves_no_repair_field() {
    let mut s = imported_box();
    run(&mut s, "mesh.convert", json!({"body": "Mesh"}));
    assert_eq!(saved_repair(&s), None, "designs keep the format older builds read");
}

#[test]
fn failed_mesh_conversions_leave_the_design_unchanged() {
    let mut s = imported_box();
    let before = s.doc.to_json();
    for params in [
        json!({}),
        json!({"body":"Missing"}),
        json!({"body":"Mesh","tolerance":0}),
        json!({"body":"Mesh","tolerance":"unknown"}),
        json!({"body":"Mesh","tolerance":"2 mm"}),
    ] {
        assert!(s.execute("mesh.convert", &params).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
    }
}

#[test]
fn convert_uses_the_selected_mesh_body_when_body_is_omitted() {
    let mut s = imported_box();
    s.selection = vec![crate::Sel::Body { name: "Mesh".into() }];
    run(&mut s, "mesh.convert", json!({"tolerance":"0.01 mm"}));
    let state = s.model.state();
    let body = &state.body("Mesh").unwrap().body;
    assert!(!body.is_mesh());
    assert_eq!(body.faces(0.01).unwrap().len(), 6);
}

#[test]
fn convert_without_body_or_selection_is_refused() {
    let mut s = imported_box();
    let before = s.doc.to_json();
    assert!(s.execute("mesh.convert", &json!({"tolerance":"0.01 mm"})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
}

/// #34127: Convert Mesh on a body that is not a mesh names it and what it is, and changes
/// nothing: a body it has already converted (which keeps the mesh body's name), a solid, a
/// surface, and a full turn of a closed profile, which closes and is still a surface. Reduce Mesh
/// names it the same way.
#[test]
fn convert_of_a_body_that_is_not_a_mesh_names_it_and_what_it_is() {
    let mut s = imported_box();
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "tolerance": "0.01 mm"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sheet sketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [110, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Sheet sketch", "body_name": "Sheet"}));
    // A full turn of a closed profile: its shells close, and it is still a surface body.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring sketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [210, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "Ring sketch", "axis": "Z", "body_name": "Ring"}));
    assert!(s.model.state().body("Ring").is_some_and(|b| b.is_closed_sheet()), "the full turn is a closed surface body");
    let before = s.doc.to_json();
    for (command, body, says) in [
        ("mesh.convert", "Mesh", "`Mesh` is already a solid body: there is nothing to convert"),
        ("mesh.convert", "Block", "`Block` is already a solid body: there is nothing to convert"),
        ("mesh.convert", "Sheet", "`Sheet` is already a surface body: there is nothing to convert"),
        ("mesh.convert", "Ring", "`Ring` is already a surface body: there is nothing to convert"),
        ("mesh.reduce", "Block", "`Block` is a solid body, not a mesh body"),
        ("mesh.reduce", "Ring", "`Ring` is a surface body, not a mesh body"),
    ] {
        let params = if command == "mesh.reduce" { json!({"body": body, "percentage": 50}) } else { json!({"body": body}) };
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains(says), "{command} {body}: {error}");
        assert_eq!(s.doc.to_json(), before, "{command} {body}");
    }
}

#[test]
fn an_explicit_body_wins_over_the_selection() {
    let mut s = imported_box();
    s.selection = vec![crate::Sel::Body { name: "Missing".into() }];
    run(&mut s, "mesh.convert", json!({"body":"Mesh","tolerance":"0.01 mm"}));
    assert!(!s.model.state().body("Mesh").unwrap().body.is_mesh());
}

#[test]
fn exported_binary_stl_with_a_bore_reconstructs_analytic_faces() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Section"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[40,0],[40,20],[20,20],[20,30],[0,30]],"closed":true}));
    run(&mut s, "sketch.circle.center", json!({"center":[10,10],"radius":4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Section","profiles":[{"point":[30,10]}],"distance":15,"body_name":"Bracket"}));
    let path = std::env::temp_dir().join(format!("solidcraft-mesh-convert-{}.stl", std::process::id()));
    run(&mut s, "file.save_mesh", json!({"path":path}));
    run(&mut s, "doc.open", json!({"path":path}));
    let name = s.model.state().bodies[0].name.clone();
    run(&mut s, "mesh.convert", json!({"body":name,"tolerance":"0.05 mm"}));
    let state = s.model.state();
    let body = &state.bodies[0].body;
    assert!(!body.is_mesh());
    assert!(body.validity().is_empty());
    assert_eq!(solidcraft_kernel::measure(body).unwrap().merged.face_types.get("cylinder"), Some(&1));
    // The L's six sides, the two caps and the bore, one full-turn wall.
    assert_eq!(body.faces(0.01).unwrap().len(), 9);
    std::fs::remove_file(path).unwrap();
}

/// Convert Mesh's Reconstruct method fits primitives the standard method has none of: a cone
/// saved as STL comes back as a cone and two planes, with the cone's volume. The method is
/// saved, reopens the same, and the standard method still writes no `method`.
#[test]
fn reconstruct_rebuilds_a_meshed_cone_on_a_cone() {
    let mut s = Session::default();
    run(&mut s, "solid.cone", json!({"base":[0,0,0],"axis":[0,0,1],"radius":10,"top_radius":5,"height":12,"operation":"new","body_name":"Cone"}));
    let path = std::env::temp_dir().join(format!("solidcraft-mesh-reconstruct-{}.stl", std::process::id()));
    run(&mut s, "file.save_mesh", json!({"path":path}));
    run(&mut s, "doc.open", json!({"path":path}));
    std::fs::remove_file(&path).unwrap();
    let name = s.model.state().bodies[0].name.clone();
    let before = s.doc.to_json();
    let mut standard = Session::new(Document::from_json(&before).unwrap());
    run(&mut standard, "mesh.convert", json!({"body":name,"tolerance":"0.01 mm"}));
    let feature = standard.doc.features.iter().find(|f| matches!(&f.kind, FeatureKind::MeshConvert { .. })).unwrap();
    assert!(serde_json::to_value(feature).unwrap().to_string().find("\"method\"").is_none(), "the standard method is not written");
    assert!(s.execute("mesh.convert", &json!({"body":name,"method":"nonsense"})).is_err());
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "mesh.convert", json!({"body":name,"tolerance":"0.01 mm","method":"reconstruct"}));
    assert!(s.doc.to_json().contains("\"method\": \"reconstruct\"") || s.doc.to_json().contains("\"method\":\"reconstruct\""));
    let exact = std::f64::consts::PI * 12. / 3. * (100. + 50. + 25.);
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &reopened] {
        assert!(session.model.results.iter().all(|r| r.error.is_none()), "{:?}", session.model.results);
        let state = session.model.state();
        let solid = &state.bodies[0].body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        assert_eq!(measurement.merged.face_types.get("cone"), Some(&1), "{:?}", measurement.merged.face_types);
        assert_eq!(measurement.merged.face_types.get("plane"), Some(&2), "{:?}", measurement.merged.face_types);
        assert!((measurement.volume - exact).abs() < 2e-3 * exact, "volume {}, the cone's {exact}", measurement.volume);
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().bodies[0].body.is_mesh());
}

/// #38298: two balls joined, or one cut out of the other, come back from their STL as the part, whichever way the
/// balls lie from each other. About x each ball came back as the small cap on the other side of its rim, the part the
/// balls share, 421.95 mm³ of 3159.47.
///
/// Balls of radius R and r whose centres are d apart meet in a circle a = (d² + R² - r²) / 2d from the first centre.
/// They share the first one's cap past it, R - a high, and the second one's, r - (d - a) high; a cap h high of a ball
/// of radius q is π h² (3q - h) / 3.
/// - R 8, r 7, d 8.5: a = 87.25/17 = 5.13235, caps 2.86765 and 3.63235 high, 181.98 + 239.96 = 421.95 shared, and
///   the balls' 2144.66 + 1436.76 less that is 3159.47.
/// - R 10, r 6, d 12: a = 208/24 = 8.66667, caps 4/3 and 8/3 high, 53.37 + 114.19 = 167.55 shared, so 4926.02 joined
///   and 4021.24 with the small ball cut out.
///
/// The mesh's corners are on the balls, so the balls fitted to them are the part's own: the solid is nearer the
/// formula than the mesh, whose facets cut the balls' bulge off.
#[test]
fn reconstruct_keeps_each_balls_side_of_the_rim_two_balls_share() {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let (along_x, along_z, slanted) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [h, 0.0, h]);
    let cases = [
        ("joined along x", 8.0, 7.0, 8.5, along_x, "join", 3159.47),
        ("joined along z", 8.0, 7.0, 8.5, along_z, "join", 3159.47),
        ("joined on a slant", 10.0, 6.0, 12.0, slanted, "join", 4926.02),
        ("cut along x", 10.0, 6.0, 12.0, along_x, "cut", 4021.24),
        ("cut along z", 10.0, 6.0, 12.0, along_z, "cut", 4021.24),
    ];
    for (k, (case, big, small, apart, way, operation, by_hand)) in cases.into_iter().enumerate() {
        let cap = |q: f64, h: f64| PI * h * h * (3.0 * q - h) / 3.0;
        let ball = |q: f64| 4.0 / 3.0 * PI * q * q * q;
        let a = (apart * apart + big * big - small * small) / (2.0 * apart);
        let shared = cap(big, big - a) + cap(small, small - (apart - a));
        let exact = ball(big) - shared + if operation == "join" { ball(small) } else { 0.0 };
        assert!((exact - by_hand).abs() < 0.01, "{case}: {exact}");

        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": big, "operation": "new", "body_name": "Balls"}));
        run(&mut s, "solid.sphere", json!({"center": way.map(|c| c * apart), "radius": small, "operation": operation}));
        let path = std::env::temp_dir().join(format!("solidcraft-mesh-two-balls-{}-{k}.stl", std::process::id()));
        run(&mut s, "file.save_mesh", json!({"path": path}));
        run(&mut s, "doc.open", json!({"path": path}));
        std::fs::remove_file(&path).unwrap();
        let name = s.model.state().bodies[0].name.clone();
        let mesh = volume(&mut s);
        assert!((mesh - exact).abs() < 0.02 * exact, "{case}: the mesh has {mesh} of {exact}");
        run(&mut s, "mesh.convert", json!({"body": name, "tolerance": "0.01 mm", "method": "reconstruct"}));
        assert_no_errors(&s);
        {
            let state = s.model.state();
            let solid = &state.bodies[0].body;
            assert!(!solid.is_mesh() && solid.validity().is_empty(), "{case}");
            assert_eq!(solidcraft_kernel::measure(solid).unwrap().merged.face_types.get("sphere"), Some(&2), "{case}");
        }
        let got = volume(&mut s);
        assert!((got - exact).abs() < (mesh - exact).abs(), "{case}: {got} against {exact}, the mesh {mesh}");
    }
}

/// `n` points round z at `radius` and height `z`, the first along x.
#[cfg(feature = "mesh-convert")]
fn ring(n: usize, radius: f64, z: f64) -> Vec<[f64; 3]> {
    (0..n)
        .map(|i| {
            let (sin, cos) = (std::f64::consts::TAU * i as f64 / n as f64).det_sin_cos();
            [radius * cos, radius * sin, z]
        })
        .collect()
}

/// The facets of the side between two rings of as many points, facing out, or in for a hole.
#[cfg(feature = "mesh-convert")]
fn side(low: &[[f64; 3]], high: &[[f64; 3]], hole: bool) -> Vec<[[f64; 3]; 3]> {
    let n = low.len();
    let quads = (0..n).map(|i| (i, (i + 1) % n));
    let facets = quads.flat_map(|(i, j)| [[low[i], low[j], high[j]], [low[i], high[j], high[i]]]);
    facets.map(|[a, b, c]| if hole { [a, c, b] } else { [a, b, c] }).collect()
}

/// The facets of the flat face between two rings at one height, or inside `outer` alone, facing up or down.
#[cfg(feature = "mesh-convert")]
fn flat(outer: &[[f64; 3]], inner: &[[f64; 3]], up: bool) -> Vec<[[f64; 3]; 3]> {
    let (n, m) = (outer.len(), inner.len());
    let (mut i, mut j) = (0, 0);
    let mut facets = Vec::new();
    while i < n || j < m {
        // on along the ring that is behind
        if j < m && (i == n || (j + 1) * n <= (i + 1) * m) {
            facets.push([outer[i % n], inner[(j + 1) % m], inner[j]]);
            j += 1;
        } else {
            let from = inner.get(j % m.max(1)).copied().unwrap_or([0.0, 0.0, outer[0][2]]);
            facets.push([outer[i], outer[(i + 1) % n], from]);
            i += 1;
        }
    }
    facets.into_iter().map(|[a, b, c]| if up { [a, b, c] } else { [a, c, b] }).collect()
}

/// The solid Reconstruct makes of `facets` at 0.05 mm: its planes, its cylinders, all its faces and its volume. It is
/// valid, and nothing is said.
#[cfg(feature = "mesh-convert")]
fn reconstructed(facets: &[[[f64; 3]; 3]], case: &str) -> (usize, usize, usize, f64) {
    let mut points: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<u32> = Vec::new();
    for p in facets.iter().flatten() {
        let at = points.iter().position(|q| q == p).unwrap_or(points.len());
        if at == points.len() {
            points.push(*p);
        }
        triangles.push(at as u32);
    }
    let mesh = MeshData {
        name: "Mesh".into(),
        positions: points.concat().into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = Document::default();
    doc.add_feature(FeatureKind::MeshImport { file: "part.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    let mut s = Session::new(doc);
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
    assert_no_errors(&s);
    let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    assert!(notes.is_empty(), "{case}: {notes:?}");
    let faces = {
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh() && solid.validity().is_empty(), "{case}");
        solidcraft_kernel::measure(solid).unwrap().merged.face_types
    };
    let of = |kind: &str| faces.get(kind).copied().unwrap_or(0);
    (of("plane"), of("cylinder"), faces.values().sum(), volume(&mut s))
}

/// #28876: a plate with a boss lower than the tolerance was refused ("an edge is used by one face only"): the
/// plate's top and the boss's end came on one plane. The solid has both, and the volume of the boss, round or square.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_a_boss_lower_than_the_tolerance() {
    for (n, height) in [(64, 0.01), (64, 0.025), (64, 0.04), (4, 0.025), (4, 0.04)] {
        let (low, high) = (ring(4, 14.0, 0.0), ring(4, 14.0, 3.0));
        let (foot, end) = (ring(n, 4.0, 3.0), ring(n, 4.0, 3.0 + height));
        let facets = [flat(&low, &[], false), side(&low, &high, false), flat(&high, &foot, true), side(&foot, &end, false), flat(&end, &[], true)];
        let (planes, cylinders, faces, volume) = reconstructed(&facets.concat(), &format!("boss {n} {height}"));
        let (made, base) = if n == 4 { ((11, 0, 11), 32.0) } else { ((7, 1, 8), std::f64::consts::PI * 16.0) };
        assert_eq!((planes, cylinders, faces), made, "boss {n} {height}");
        let want = 2.0 * 14.0 * 14.0 * 3.0 + base * height;
        assert!((volume - want).abs() < 1e-3, "boss {n} {height}: {volume}, not {want}");
    }
}

/// #39246: the corners of a nut's flats are on a cylinder about its bore, which was made of them: a washer. The same
/// of a square plate under a round shaft, and of a hexagon socket in a round body.
///
/// A regular prism of `k` flats, `r` from its axis to its corners, has an end of `k r² sin(2π / k) / 2`.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_the_flats_round_a_bore_or_a_shaft() {
    let prism = |k: usize, r: f64| 0.5 * k as f64 * r * r * (std::f64::consts::TAU / k as f64).det_sin_cos().0;
    let circle = |r: f64| PI * r * r;
    for k in [3, 4, 6, 8] {
        // corners 10 from the axis, 8 high, and a bore or a shaft (12 high) of radius 4 in 24 steps
        let (low, high) = (ring(k, 10.0, 0.0), ring(k, 10.0, 8.0));
        let (bore, top) = (ring(24, 4.0, 0.0), ring(24, 4.0, 8.0));
        let nut = [side(&low, &high, false), side(&bore, &top, true), flat(&low, &bore, false), flat(&high, &top, true)].concat();
        let (planes, cylinders, faces, got) = reconstructed(&nut, &format!("nut of {k}"));
        assert_eq!((planes, cylinders, faces), (k + 2, 1, k + 3), "nut of {k}");
        let exact = (prism(k, 10.0) - circle(4.0)) * 8.0;
        assert!((got - exact).abs() < 0.01, "nut of {k}: {got} against {exact}");

        let end = ring(24, 4.0, 20.0);
        let shaft = [side(&low, &high, false), flat(&low, &[], false), flat(&high, &top, true), side(&top, &end, false), flat(&end, &[], true)];
        let (planes, cylinders, faces, got) = reconstructed(&shaft.concat(), &format!("shaft on {k}"));
        assert_eq!((planes, cylinders, faces), (k + 3, 1, k + 4), "shaft on {k}");
        let exact = prism(k, 10.0) * 8.0 + circle(4.0) * 12.0;
        assert!((got - exact).abs() < 0.01, "shaft on {k}: {got} against {exact}");
    }
    // a square plate 10 thick under a shaft with a chamfer at its end, which is one patch with the shaft for a while:
    // no cylinder tells yet how finely the part is meshed, only its circles do
    let (low, high) = (ring(4, 18.76 * 2f64.sqrt(), 0.0), ring(4, 18.76 * 2f64.sqrt(), 10.0));
    let [foot, rim, end] = [(14.4317, 10.0), (14.4317, 69.2775), (12.5507, 71.1585)].map(|(r, z)| ring(32, r, z));
    let sides = [side(&low, &high, false), side(&foot, &rim, false), side(&rim, &end, false)].concat();
    let part = [sides, flat(&low, &[], false), flat(&high, &foot, true), flat(&end, &[], true)].concat();
    let (planes, cylinders, faces, got) = reconstructed(&part, "chamfered shaft on a plate");
    assert_eq!((planes, cylinders, faces), (7, 1, 9), "chamfered shaft on a plate");
    let (r, q) = (14.4317, 12.5507);
    let exact = 4.0 * 18.76 * 18.76 * 10.0 + circle(r) * 59.2775 + PI * 1.881 * (r * r + r * q + q * q) / 3.0;
    assert!((got - exact).abs() < 0.5, "chamfered shaft on a plate: {got} against {exact}");
    let (low, high) = (ring(48, 10.0, 0.0), ring(48, 10.0, 8.0));
    let (socket, top) = (ring(6, 4.0, 0.0), ring(6, 4.0, 8.0));
    let body = [side(&low, &high, false), side(&socket, &top, true), flat(&low, &socket, false), flat(&high, &top, true)].concat();
    let (planes, cylinders, faces, got) = reconstructed(&body, "socket");
    assert_eq!((planes, cylinders, faces), (8, 1, 9), "socket");
    let exact = (circle(10.0) - prism(6, 4.0)) * 8.0;
    assert!((got - exact).abs() < 0.01, "socket: {got} against {exact}");
}

/// A washer meshed coarsely is still a washer: 12 steps round both its circles, or one chord height for both, which
/// gives the smaller one fewer steps (0.137 mm at 24 of radius 16, 0.152 at 8 of radius 2), or a least chord length, as
/// OpenSCAD's own settings have it (12 degrees, 2 mm): 30 steps of radius 14.4, 3.01 mm each, and 8 of radius 2.5, 1.91
/// mm each, which stand 0.190 mm off where the outer ones stand 0.079 off.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_reads_a_coarse_washer_as_round() {
    for (n, outer, m, inner) in [(12, 10.0, 12, 4.0), (24, 16.0, 8, 2.0), (30, 14.4, 8, 2.5)] {
        let (low, high) = (ring(n, outer, 0.0), ring(n, outer, 8.0));
        let (bore, top) = (ring(m, inner, 0.0), ring(m, inner, 8.0));
        let washer = [side(&low, &high, false), side(&bore, &top, true), flat(&low, &bore, false), flat(&high, &top, true)].concat();
        let (planes, cylinders, faces, got) = reconstructed(&washer, &format!("{n} and {m} steps"));
        assert_eq!((planes, cylinders, faces), (2, 2, 4), "{n} and {m} steps");
        let exact = PI * (outer * outer - inner * inner) * 8.0;
        assert!((got - exact).abs() < 0.01, "{n} and {m} steps: {got} against {exact}");
    }
}

/// `reconstruct-nut-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): the hexagon nut above converted
/// with Reconstruct. 0.70.0 made it a washer, `π (10² - 4²) 8` = 2111.15 mm³ where the nut has 1676.34. Opened, it is
/// shown as saved and said to come out differently; undo shows the rebuild, with its flats.
#[test]
fn a_nut_0_70_0_converted_to_a_washer_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reconstruct-nut-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 2111.15).abs() < 0.01, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 2111.15).abs() < 0.01, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 1676.34).abs() < 0.01, "rebuilt: {got}");
}

/// `reconstruct-two-balls-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): the STL of balls of
/// radius 8 and 7 joined 8.5 apart along x, converted with Reconstruct. 0.70.0 kept the part the balls share, 421.95
/// mm³ where the joined balls have 3159.47 (worked out above). Opened, it is shown as saved and said to come out
/// differently; undo shows the rebuild, with both balls.
#[test]
fn a_reconstruct_0_70_0_saved_as_the_small_part_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reconstruct-two-balls-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 421.95).abs() < 0.01, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Balls") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 421.95).abs() < 0.01, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 3159.47).abs() < 0.01, "rebuilt: {got}");
}

/// `reconstruct-ball-and-round-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`): the STL of the shaft
/// with a ball's zone and a round that
/// `the_edge_of_a_ball_and_a_round_is_on_the_right_one_of_their_two_circles` (mesh fit) describes, converted with
/// Reconstruct at 0.05 mm. By hand it has 11032.89 mm³. 0.73.0 put the edge between ball and round on the smaller of the
/// two circles they meet in, 1.28 % too little (#35873). Opened, it is shown as saved and said to come out differently;
/// undo shows the rebuild, with the edge where the mesh has it.
#[test]
fn a_reconstruct_0_73_0_saved_with_the_edge_on_the_smaller_circle_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reconstruct-ball-and-round-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 10891.465).abs() < 0.01, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Shaft") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 10891.465).abs() < 0.01, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 11035.131).abs() < 0.01, "rebuilt: {got}");
}

/// The mesh body "Mesh" of `parts`, each a body's mesh or, where `true`, that mesh turned round: a
/// hollow of its shape. The parts are written one after another, as an STL of a whole plate is.
#[cfg(feature = "mesh-convert")]
fn mesh_of_parts(parts: &[(solidcraft_kernel::Body, bool)]) -> Session {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    for (body, hollow) in parts {
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.002)).unwrap();
        let from = (positions.len() / 3) as u32;
        positions.extend(mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]));
        triangles.extend(mesh.triangles.iter().flat_map(|&[a, b, c]| if *hollow { [a, c, b] } else { [a, b, c] }).map(|i| i + from));
    }
    mesh_named("Mesh", positions, triangles)
}

/// The mesh body "Mesh" of `count` blocks of 10 mm, 20 mm apart along x from the origin.
#[cfg(feature = "mesh-convert")]
fn mesh_of_blocks(count: u32) -> Session {
    let from = |k: u32| Vec3::new(30. * f64::from(k), 0., 0.);
    let blocks: Vec<_> = (0..count).map(|k| (solidcraft_kernel::box_solid(from(k), from(k) + Vec3::new(10., 10., 10.)).unwrap(), false)).collect();
    mesh_of_parts(&blocks)
}

/// A design with one mesh body `name` of `triangles` over `positions`.
#[cfg(feature = "mesh-convert")]
fn mesh_named(name: &str, positions: Vec<f64>, triangles: Vec<u32>) -> Session {
    let mesh = MeshData {
        name: name.into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: Some([0.2, 0.5, 0.8]),
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = Document::default();
    doc.add_feature(FeatureKind::MeshImport { file: "public-safe-plate.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    Session::new(doc)
}

/// #36008: Reconstruct makes a body of every separate part of a mesh, each on its own fitted
/// surfaces, where it refused the mesh before. The plate holds a block with a closed cylindrical
/// hollow, a block standing loose in that hollow, a leaning cone, a box that touches the first
/// block along a whole edge, and a rod through that box's wall, which stay five bodies: nothing
/// is joined, filled or left out. The bodies keep the mesh's name and colour, undo gives the mesh
/// back, and a new name of a part past the first survives a cold reopen.
#[test]
#[cfg(feature = "mesh-convert")]
fn reconstruct_makes_a_body_of_every_separate_part_of_a_mesh() {
    use std::f64::consts::PI;
    let block = |lo: [f64; 3], hi: [f64; 3]| solidcraft_kernel::box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
    let rod = |base: [f64; 3], axis: Vec3, r, h| solidcraft_kernel::cylinder(Vec3::from(base), axis, r, h).unwrap();
    let mut cone = Session::default();
    run(&mut cone, "solid.cone", json!({"base":[80,0,0],"axis":[1,2,3],"radius":10,"top_radius":5,"height":12,"operation":"new"}));
    let cone = cone.model.state().bodies[0].body.clone();
    let mut s = mesh_of_parts(&[
        (block([0., 0., 0.], [40., 30., 20.]), false),
        (rod([12., 15., 6.], Vec3::Z, 5., 8.), true),
        (block([11., 14., 9.], [13., 16., 11.]), false),
        (cone, false),
        (block([40., 30., 0.], [50., 40., 20.]), false),
        (rod([45., 35., 10.], Vec3::X, 3., 25.), false),
    ]);
    let tolerance = json!({"body":"Mesh","tolerance":"0.01 mm","method":"reconstruct"});
    run(&mut s, "mesh.convert", tolerance);
    // Name, volume, faces by kind: worked out from the shapes above.
    let expected = [
        ("Mesh", 40. * 30. * 20. - PI * 25. * 8., vec![("cylinder", 1), ("plane", 8)]),
        ("Mesh (2)", 8., vec![("plane", 6)]),
        ("Mesh (3)", PI * 12. / 3. * (100. + 50. + 25.), vec![("cone", 1), ("plane", 2)]),
        ("Mesh (4)", 2000., vec![("plane", 6)]),
        ("Mesh (5)", PI * 9. * 25., vec![("cylinder", 1), ("plane", 2)]),
    ];
    let check = |s: &Session, names: &[&str]| {
        assert_no_errors(s);
        assert_eq!(body_names(s), names);
        for (body, (_, exact, kinds)) in s.model.state().bodies.iter().zip(&expected) {
            assert!(!body.body.is_mesh());
            assert!(body.body.validity().is_empty(), "{}", body.name);
            assert_eq!(body.body.color(), Some([0.2, 0.5, 0.8]));
            let m = solidcraft_kernel::measure(&body.body).unwrap();
            let found: Vec<(&str, usize)> = m.merged.face_types.iter().map(|(kind, n)| (kind.as_str(), *n)).collect();
            assert_eq!(&found, kinds, "{}", body.name);
            assert!((m.volume - exact).abs() < 1e-3 * exact, "{}: volume {}, exactly {exact}", body.name, m.volume);
        }
    };
    let names = expected.each_ref().map(|e| e.0);
    check(&s, &names);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(body_names(&s), ["Mesh"]);
    assert!(s.model.state().bodies[0].body.is_mesh());
    run(&mut s, "edit.redo", json!({}));
    check(&s, &names);
    run(&mut s, "body.rename", json!({"body":"Mesh (3)","name":"Funnel"}));
    let names = ["Mesh", "Mesh (2)", "Funnel", "Mesh (4)", "Mesh (5)"];
    check(&s, &names);
    let mut cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&cold, &names);
    // A part past the first is a body like any other: a later feature finds its edges.
    run(&mut cold, "solid.fillet", json!({"body":"Mesh (4)","edges":[[50,40,10]],"radius":2}));
    assert_no_errors(&cold);
}

/// Two blocks converted beside their kept mesh: the mesh stays, and both solids are new bodies
/// that stand where the mesh shows them, also after the mesh is moved and the design reopened.
#[test]
#[cfg(feature = "mesh-convert")]
fn reconstruct_beside_a_kept_mesh_adds_a_body_for_every_part() {
    let mut s = mesh_of_blocks(2);
    let place = |s: &mut Session, x: f64| {
        s.doc_mut().body_offsets.insert("Mesh".into(), solidcraft_doc::rigid(Vec3::new(x, 3., 0.), Vec3::ZERO, Vec3::Z, 0.));
        s.refresh();
    };
    place(&mut s, 7.);
    let convert = json!({"body":"Mesh","tolerance":"0.01 mm","method":"reconstruct","replace_source":false});
    let made = run(&mut s, "mesh.convert", convert);
    assert_eq!(made["created_bodies"], json!(["Mesh Solid", "Mesh Solid (2)"]));
    let check = |s: &Session, x: f64| {
        assert_no_errors(s);
        assert_eq!(body_names(s), ["Mesh", "Mesh Solid", "Mesh Solid (2)"]);
        assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
        let world = s.world_state().unwrap();
        for (name, from) in [("Mesh Solid", x), ("Mesh Solid (2)", x + 30.)] {
            let body = world.bodies.iter().find(|b| b.definition_name() == name).unwrap();
            let b = body.mesh().bounds();
            for (found, exact) in [(b.min.x, from), (b.max.x, from + 10.), (b.min.y, 3.), (b.max.y, 13.), (b.min.z, 0.), (b.max.z, 10.)] {
                assert!((found - exact).abs() < 1e-6, "{name}: {b:?}, from {from}");
            }
            let volume = solidcraft_kernel::measure(&body.body).unwrap().volume;
            assert!((volume - 1000.).abs() < 1e-6, "{name}: volume {volume}");
        }
    };
    check(&s, 7.);
    place(&mut s, 19.);
    check(&s, 19.);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), 19.);

    // A placement stored for a later part places it, and the mesh's is not added to it. Stored ones
    // place bodies in a design with components.
    run(&mut s, "component.create", json!({"name":"Beside"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    s.doc_mut().body_offsets.insert("Mesh Solid (2)".into(), solidcraft_doc::rigid(Vec3::new(100., 0., 0.), Vec3::ZERO, Vec3::Z, 0.));
    s.refresh();
    assert_no_errors(&s);
    let world = s.world_state().unwrap();
    for (name, at) in [("Mesh Solid", [19., 3.]), ("Mesh Solid (2)", [130., 0.])] {
        let b = world.bodies.iter().find(|b| b.definition_name() == name).unwrap().mesh().bounds();
        assert!((b.min.x - at[0]).abs() < 1e-6 && (b.min.y - at[1]).abs() < 1e-6, "{name}: {b:?}");
    }
}

/// #38132 review: in place of the mesh too, a placement stored for a later part places it alone. The
/// mesh's was added to it, so the part stood 7 mm too far. The other parts lie where the mesh does.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_later_part_with_a_place_of_its_own_is_not_moved_by_the_meshs_too() {
    let mut s = mesh_of_blocks(3);
    // Stored placements place bodies in a design with components.
    run(&mut s, "component.create", json!({"name":"Beside"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let at = |x: f64| solidcraft_doc::rigid(Vec3::new(x, 3., 0.), Vec3::ZERO, Vec3::Z, 0.);
    s.doc_mut().body_offsets.insert("Mesh".into(), at(7.));
    s.refresh();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    s.doc_mut().body_offsets.insert("Mesh (2)".into(), at(100.));
    s.refresh();
    for s in [&s, &Session::new(Document::from_json(&s.doc.to_json()).unwrap())] {
        assert_no_errors(s);
        let world = s.world_state().unwrap();
        for (name, x) in [("Mesh", 7.), ("Mesh (2)", 130.), ("Mesh (3)", 67.)] {
            let b = world.bodies.iter().find(|b| b.definition_name() == name).unwrap().mesh().bounds();
            assert!((b.min.x - x).abs() < 1e-6 && (b.min.y - 3.).abs() < 1e-6, "{name}: {b:?}");
        }
    }
}

/// #38132 review: a solid of the Standard method that has a name of its own takes the mesh's
/// placement into its geometry, until one is stored under that name. The solid was not built again
/// for it, so both moved it: 27 mm instead of 20, until the design was opened again.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_standard_solid_follows_a_place_stored_for_it_later() {
    let mut s = mesh_of_blocks(1);
    run(&mut s, "component.create", json!({"name":"Beside"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let at = |x: f64| solidcraft_doc::rigid(Vec3::new(x, 3., 0.), Vec3::ZERO, Vec3::Z, 0.);
    s.doc_mut().body_offsets.insert("Mesh".into(), at(7.));
    s.refresh();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"standard"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Lid"]}}));
    let stands = |s: &Session, x: f64| {
        for s in [s, &Session::new(Document::from_json(&s.doc.to_json()).unwrap())] {
            assert_no_errors(s);
            let world = s.world_state().unwrap();
            let b = world.bodies.iter().find(|b| b.definition_name() == "Lid").unwrap().mesh().bounds();
            assert!((b.min.x - x).abs() < 1e-6 && (b.min.y - 3.).abs() < 1e-6, "at {x}: {b:?}");
        }
    };
    s.doc_mut().body_offsets.remove("Lid");
    s.refresh();
    stands(&s, 7.);
    s.doc_mut().body_offsets.insert("Lid".into(), at(20.));
    s.refresh();
    stands(&s, 20.);
}

/// #38132 review: a part asks for a name another body has and gets a numbered one. The place it was
/// moved to goes along under that name, and the other body keeps its own: the part stood at the mesh.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_that_asks_for_a_taken_name_stays_where_it_was_moved_to() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "component.create", json!({"name":"Beside"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "solid.box", json!({"corner":[0,200,0],"length":10,"width":10,"height":10,"operation":"new_body","body_name":"X"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B"]}}));
    let at = |x: f64| solidcraft_doc::rigid(Vec3::new(x, 0., 0.), Vec3::ZERO, Vec3::Z, 0.);
    s.doc_mut().body_offsets.insert("B".into(), at(500.));
    s.doc_mut().body_offsets.insert("X".into(), at(-40.));
    s.refresh();
    let boxes = |s: &Session| -> Vec<_> {
        let world = s.world_state().unwrap();
        world.bodies.iter().map(|b| b.mesh().bounds()).map(|b| [b.min.x, b.min.y, b.max.x, b.max.y].map(|c| c.round())).collect()
    };
    let before = boxes(&s);
    assert!(before.iter().any(|b| b[0] >= 500.) && before.iter().any(|b| b[0] == -40.), "{before:?}");
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","X"]}}));
    assert_no_errors(&s);
    let mut names = body_names(&s);
    names.sort();
    assert_eq!(names, ["A", "X", "X (2)"]);
    assert_eq!(boxes(&s), before);
    assert!(!s.doc.body_offsets.contains_key("B"), "the name given up keeps no place");
}

/// #38132 review: each part stands where it did whatever name an edit gives it, or gives another part.
/// The first part's new name took the mesh's place along, which the parts with none of their own lie at;
/// one asked for a name twice lost the second part's; a cleared name lost its own.
#[test]
#[cfg(feature = "mesh-convert")]
fn parts_stand_where_they_did_whatever_names_an_edit_gives_them() {
    let at = |x: f64| solidcraft_doc::rigid(Vec3::new(x, 3., 0.), Vec3::ZERO, Vec3::Z, 0.);
    let edits = [
        json!(["A", "Mesh (2)", "Mesh (3)"]),
        json!(["Mesh (2)", "Mesh (2)", "Mesh (3)"]),
        json!(["Mesh (3)", "Mesh (2)", "Mesh"]),
        json!(["Mesh (2)", "Mesh", ""]),
        json!(["A", "", "Mesh"]),
    ];
    for names in edits {
        for suppressed in [false, true] {
            let mut s = mesh_of_blocks(3);
            run(&mut s, "component.create", json!({"name":"Beside"}));
            run(&mut s, "component.activate", json!({"component":"root"}));
            s.doc_mut().body_offsets.insert("Mesh".into(), at(7.));
            s.refresh();
            run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
            let id = s.doc.features.last().unwrap().id;
            run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","Mesh (2)","Mesh (3)"]}}));
            s.doc_mut().body_offsets.insert("Mesh (2)".into(), at(100.));
            s.refresh();
            if suppressed {
                run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
            }
            run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names": names}}));
            if suppressed {
                run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
            }
            for s in [&s, &Session::new(Document::from_json(&s.doc.to_json()).unwrap())] {
                assert_no_errors(s);
                let world = s.world_state().unwrap();
                let state = s.model.state();
                let parts = state.bodies.iter().filter(|b| b.feature == id).map(|b| &b.name);
                let low = |name: &String| world.bodies.iter().find(|b| b.definition_name() == *name).unwrap().mesh().bounds().min.x.round();
                assert_eq!(parts.map(low).collect::<Vec<_>>(), [7., 130., 67.], "{names}, suppressed {suppressed}: {:?}", body_names(s));
            }
        }
    }
}

/// #38132 review: the file a mesh came from is called as one of its parts. That names no body, so the
/// mesh renamed while the conversion is not built still takes its part along.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_file_called_as_a_part_does_not_keep_the_part_from_its_new_name() {
    let mut s = mesh_of_blocks(2);
    let import = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::MeshImport { .. })).unwrap().id;
    let Some(FeatureKind::MeshImport { file, .. }) = s.doc_mut().feature_mut(import).map(|f| &mut f.kind) else { panic!("the import") };
    *file = "Mesh (2).stl".into();
    s.refresh();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    for (part, material) in [("Mesh", "Steel"), ("Mesh (2)", "Aluminum")] {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
    }
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "body.rename", json!({"body":"Mesh","name":"Mesh (2)"}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_no_errors(&s);
    let state = s.model.state();
    let parts: Vec<&String> = state.bodies.iter().filter(|b| b.feature == id).map(|b| &b.name).collect();
    let of = |part: &&String| s.doc.materials.get(*part).map(String::as_str);
    assert_eq!(parts.iter().map(of).collect::<Vec<_>>(), [Some("Steel"), Some("Aluminum")], "{parts:?}");
}

/// #38132 review: the edit that adds a part is left to be evaluated later, and the command that
/// evaluates it fails. The added part stays, with the first one's looks: it had none.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_added_by_a_deferred_edit_takes_its_looks_also_when_the_next_edit_fails() {
    let mut s = mesh_of_blocks(2);
    let three = mesh_of_blocks(3);
    let import = |s: &Session| s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::MeshImport { .. })).cloned().unwrap();
    run(&mut s, "solid.box", json!({"corner":[0,200,0],"length":10,"width":10,"height":10,"operation":"new_body","body_name":"X"}));
    let other = s.doc.features.last().unwrap().id;
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    let FeatureKind::MeshImport { meshes, .. } = import(&three).kind else { panic!("the import of the mesh") };
    let id = import(&s).id;
    s.set_defer_edit_refreshes(true);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"meshes": serde_json::to_value(&meshes).unwrap()}}));
    s.set_defer_edit_refreshes(false);
    assert!(s.execute("timeline.edit", &json!({"feature": other, "set": {"height": "0"}})).is_err());
    assert!(body_names(&s).contains(&"Mesh (3)".to_string()), "{:?}", body_names(&s));
    assert_eq!(s.doc.materials.get("Mesh (3)").map(String::as_str), Some("Steel"));
}

/// #38132 review: the name of a part is cleared while the conversion is not built. The part comes back
/// under a name made for it, with the material and appearance it had: it took the first one's.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_whose_name_is_cleared_while_it_is_not_built_keeps_its_looks() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B","C"]}}));
    for (part, material) in [("A", "Aluminum"), ("B", "Brass"), ("C", "Steel")] {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
    }
    run(&mut s, "appearance.assign", json!({"bodies":["B"],"color":"#ff0000","name":"red"}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","",""]}}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_no_errors(&s);
    let parts = body_names(&s);
    assert_eq!(parts, ["A", "Mesh (2)", "Mesh (3)"]);
    let of = |part: &String| s.doc.materials.get(part).map(String::as_str);
    assert_eq!(parts.iter().map(of).collect::<Vec<_>>(), [Some("Aluminum"), Some("Brass"), Some("Steel")]);
    assert_eq!(s.doc.appearances.bodies.get("Mesh (2)").map(|l| l.name.as_str()), Some("red"));
    assert!(!s.doc.materials.contains_key("B") && !s.doc.materials.contains_key("C"), "the names given up keep nothing");
}

/// #38132 review: the mesh takes the name kept for its own second part while the conversion is not
/// built. Each has what it had, under its new name: both lost it.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_mesh_renamed_to_the_name_of_its_own_part_leaves_both_their_looks() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    let looks = [("Mesh", "Steel", "#ffffff", "white"), ("Mesh (2)", "Aluminum", "#ff0000", "red")];
    for (part, material, color, look) in looks {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
        run(&mut s, "appearance.assign", json!({"bodies":[part],"color":color,"name":look}));
    }
    let of = |s: &Session, part: &str| (s.doc.materials.get(part).cloned(), s.doc.appearances.bodies.get(part).map(|l| l.name.clone()));
    let before = ["Mesh", "Mesh (2)"].map(|part| of(&s, part));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "body.rename", json!({"body":"Mesh","name":"Mesh (2)"}));
    assert_eq!(of(&s, "Mesh (2)"), before[0], "the mesh's own");
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_no_errors(&s);
    let parts: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
    assert_eq!(parts.iter().map(|part| of(&s, part)).collect::<Vec<_>>(), before, "{parts:?}");
}

/// #38132 review: a configuration that builds the conversion decides what its parts are made of and
/// look like where it has a column for them, also where its cell is the default: such a part takes
/// nothing from the first one, and a part without a column does.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_configuration_that_builds_the_conversion_keeps_its_parts_default_looks() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let feature = s.doc.features.last().unwrap().clone();
    let part = "Mesh (2)";
    run(&mut s, "config.configure", json!({"features":[feature.name.clone()],"materials":[part],"appearances":[part]}));
    let suppress = format!("suppress:{}", feature.name);
    let (material, look) = (format!("material:{part}"), format!("appearance:{part}"));
    let default = s.doc.config_current(&solidcraft_doc::config::Column::Material(part.into())).unwrap();
    for (row, off) in [("Without", true), ("With", false)] {
        run(&mut s, "config.row", json!({"name":row,"values":{suppress.clone():off,material.clone():default,look.clone():""}}));
    }
    run(&mut s, "config.activate", json!({"row":"Without"}));
    assert_eq!(body_names(&s), ["Mesh"]);
    // Without their names the parts are new ones when they are built, not those made before.
    s.doc_mut().feature_mut(feature.id).unwrap().body_names = vec!["Mesh".into(), String::new(), String::new()];
    s.refresh();
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    run(&mut s, "config.activate", json!({"row":"With"}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Mesh", "Mesh (2)", "Mesh (3)"]);
    let found: Vec<_> =
        ["Mesh (2)", "Mesh (3)"].map(|b| (s.doc.materials.get(b).cloned(), s.doc.appearances.bodies.get(b).map(|l| l.name.clone()))).into();
    assert_eq!(found, [(None, None), (Some("Steel".into()), Some("white".into()))]);
}

/// #36008: a part that cannot be rebuilt refuses the whole conversion, naming the part and where
/// it stands, and the design stays as it was: a part left out would be lost without a word. The
/// second part here is two blocks made one surface by a tunnel between them, turned into each
/// other round the edge they share.
#[test]
#[cfg(feature = "mesh-convert")]
fn reconstruct_names_the_part_it_cannot_rebuild_and_changes_nothing() {
    let good = mesh_of_parts(&[(solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap(), false)]);
    let FeatureKind::MeshImport { meshes, .. } = &good.doc.features[0].kind else { panic!("mesh") };
    let (mut positions, mut triangles) = (meshes[0].positions.to_vec(), meshes[0].triangles.to_vec());
    // Two upright blocks on the outlines `a` and `b`, which share their first corner.
    let (a, b) = ([[0., 0.], [10., 0.], [10., 10.], [0., 10.]], [[0., 0.], [7., 7.], [0., 14.], [-7., 7.]]);
    let mut walls = Vec::new();
    for outline in [a, b] {
        let from = (positions.len() / 3) as u32;
        for z in [0., 10.] {
            positions.extend(outline.iter().flat_map(|[x, y]| [x + 100., *y, z]));
        }
        let v = |k: u32, top: u32| from + k % 4 + 4 * top;
        triangles.extend([v(0, 0), v(2, 0), v(1, 0), v(0, 0), v(3, 0), v(2, 0), v(0, 1), v(1, 1), v(2, 1), v(0, 1), v(2, 1), v(3, 1)]);
        for k in 0..4 {
            let lower = [v(k, 0), v(k + 1, 0), v(k + 1, 1)];
            // The wall away from the shared edge opens into the tunnel.
            if k == 1 {
                walls.push(lower)
            } else {
                triangles.extend(lower)
            }
            triangles.extend([v(k, 0), v(k + 1, 1), v(k, 1)]);
        }
    }
    // The tunnel's three sides, from the first opening round to the second.
    let [[a0, a1, a2], [b0, b1, b2]] = walls[..] else { panic!("two openings") };
    let (from, to) = ([a0, a1, a2], [b0, b2, b1]);
    for k in 0..3 {
        let next = (k + 1) % 3;
        triangles.extend([from[k], from[next], to[next], from[k], to[next], to[k]]);
    }
    let mut s = mesh_named("Mesh", positions, triangles);
    let before = s.doc.to_json();
    let error = s.execute("mesh.convert", &json!({"body":"Mesh","method":"reconstruct"})).unwrap_err().to_string();
    assert!(error.contains("part 2 of 2, around (101.5, 7.0, 5.0) mm: "), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
}

/// #36008: every part stands where the mesh showed it. A mesh moved into its component the older
/// way is shown through an offset saved under its name: the first part keeps that name and its
/// offset, the others take the offset into their shape, and moving the offset moves them all.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_of_a_moved_mesh_stand_where_the_mesh_was_shown() {
    let mut s = mesh_of_blocks(2);
    for by in [5., 9.] {
        s.doc_mut().body_offsets.insert("Mesh".into(), solidcraft_doc::rigid(Vec3::new(0., 0., by), Vec3::ZERO, Vec3::Z, 0.));
        s.refresh();
        if by == 5. {
            run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        }
        assert_no_errors(&s);
        let state = s.model.state();
        let lowest: Vec<_> = state
            .bodies
            .iter()
            .map(|b| {
                let min = solidcraft_kernel::measure(&b.body).unwrap().bbox.min;
                let shown = s.doc.model_body_offset(b).map_or(0., |m| m[3][2]);
                (b.name.as_str(), (min.x * 1e6).round() / 1e6, ((min.z + shown) * 1e6).round() / 1e6)
            })
            .collect();
        assert_eq!(lowest, [("Mesh", 0., by), ("Mesh (2)", 30., by)]);
    }
}

/// #36008: blocks that stand wall to wall, each side of the shared wall written for both, are bodies of
/// their own. Such a mesh was refused as "2 separate bodies", which says nothing of what is wrong with it.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_of_a_mesh_that_share_a_whole_wall_are_a_body_each() {
    let block = |x: f64, length: f64| (solidcraft_kernel::box_solid(Vec3::new(x, 0., 0.), Vec3::new(x + length, 30., 20.)).unwrap(), false);
    let mut s = mesh_of_parts(&[block(0., 40.), block(40., 25.), block(65., 10.)]);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","tolerance":"0.01 mm","method":"reconstruct"}));
    assert_no_errors(&s);
    let state = s.model.state();
    let made = state.bodies.iter().map(|b| {
        let of = solidcraft_kernel::measure(&b.body).unwrap();
        assert!(!b.body.is_mesh() && b.body.validity().is_empty(), "{}", b.name);
        (b.name.as_str(), of.volume.round(), of.merged.face_types.get("plane").copied())
    });
    assert_eq!(made.collect::<Vec<_>>(), [("Mesh", 24_000., Some(6)), ("Mesh (2)", 15_000., Some(6)), ("Mesh (3)", 6_000., Some(6))]);
}

/// #36008: every part is made of what the mesh was, as the pieces of a split body are (#30359):
/// the physical material and the appearance given to the mesh go to each of them. Left with the
/// first alone, the others would be weighed as the default material. Undo takes them back.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_of_a_mesh_take_its_material_and_appearance() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    assert_no_errors(&s);
    let look = s.doc.appearances.bodies.get("Mesh").cloned();
    assert_eq!(look.as_ref().map(|l| l.name.as_str()), Some("white"));
    let parts = body_names(&s);
    assert_eq!(parts, ["Mesh", "Mesh (2)", "Mesh (3)"]);
    for part in &parts {
        assert_eq!(s.doc.materials.get(part).map(String::as_str), Some("Steel"), "{part}");
        assert_eq!(s.doc.appearances.bodies.get(part), look.as_ref(), "{part}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.materials.keys().collect::<Vec<_>>(), ["Mesh"]);
    assert_eq!(s.doc.appearances.bodies.keys().collect::<Vec<_>>(), ["Mesh"]);
}

/// #36008: a conversion changed to Reconstruct by an edit tells the parts apart only then, and the
/// new bodies take the material and the appearance the one body had, as they do in a first
/// conversion. A look given to one of the parts afterwards stays through a later edit.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_an_edit_tells_apart_take_the_bodys_material_and_appearance() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"standard"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"method":"reconstruct"}}));
    assert_no_errors(&s);
    let parts = body_names(&s);
    assert_eq!(parts, ["Mesh", "Mesh (2)", "Mesh (3)"]);
    let names = |s: &Session| -> Vec<_> { parts.iter().map(|p| s.doc.appearances.bodies.get(p).map(|l| l.name.clone())).collect() };
    assert_eq!(names(&s), vec![Some("white".to_string()); 3]);
    for part in &parts {
        assert_eq!(s.doc.materials.get(part).map(String::as_str), Some("Steel"), "{part}");
    }
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh (2)"],"color":"#ff0000","name":"red"}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"tolerance":"0.02 mm"}}));
    assert_no_errors(&s);
    assert_eq!(names(&s), ["white", "red", "white"].map(|n| Some(n.to_string())));
}

/// #38132 review: a conversion changed to Reconstruct while it is suppressed makes its parts only when
/// it is built again, and they take the material and the appearance then, whether it was suppressed
/// or the history was rolled back before it. A material a part has of its own stays when the
/// conversion is suppressed and built again.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_a_suppressed_conversion_makes_later_take_the_bodys_material() {
    for rolled_back in [false, true] {
        let mut s = mesh_of_blocks(3);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"standard"}));
        let id = s.doc.features.last().unwrap().id;
        run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
        run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
        let build = |s: &mut Session, on: bool| {
            if rolled_back {
                let at = if on { json!("end") } else { json!(s.doc.features.len() - 1) };
                run(s, "timeline.rollback", json!({"position": at}));
            } else {
                run(s, "timeline.suppress", json!({"feature": id, "suppressed": !on}));
            }
        };
        build(&mut s, false);
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"method":"reconstruct"}}));
        build(&mut s, true);
        assert_no_errors(&s);
        let parts = body_names(&s);
        assert_eq!(parts, ["Mesh", "Mesh (2)", "Mesh (3)"]);
        for part in &parts {
            assert_eq!(s.doc.materials.get(part).map(String::as_str), Some("Steel"), "{part}, rolled back: {rolled_back}");
            assert_eq!(s.doc.appearances.bodies.get(part).map(|l| l.name.as_str()), Some("white"), "{part}");
        }
        run(&mut s, "material.assign", json!({"bodies":["Mesh (2)"],"material":"Aluminum"}));
        let own = s.doc.materials.get("Mesh (2)").cloned();
        assert!(own.is_some() && own.as_deref() != Some("Steel"));
        build(&mut s, false);
        build(&mut s, true);
        assert_eq!(s.doc.materials.get("Mesh (2)"), own.as_ref(), "rolled back: {rolled_back}");
        assert_eq!(s.doc.materials.get("Mesh (3)").map(String::as_str), Some("Steel"));
    }
}

/// #38132 review: names given to a suppressed conversion for parts it never made are no sign that it
/// made them: the parts take the mesh's material and appearance.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_named_while_the_conversion_is_suppressed_take_the_bodys_material() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"standard"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"method":"reconstruct","body_names":["Mesh","B","C"]}}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Mesh", "B", "C"]);
    for part in ["Mesh", "B", "C"] {
        assert_eq!(s.doc.materials.get(part).map(String::as_str), Some("Steel"), "{part}");
        assert_eq!(s.doc.appearances.bodies.get(part).map(|l| l.name.as_str()), Some("white"), "{part}");
    }
}

/// #38132 review: a name given to a suppressed conversion that another body already has gives that
/// body neither the mesh's material nor its appearance.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_named_as_another_body_while_suppressed_leaves_that_body_alone() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[0,50,0],"body_name":"B","operation":"new"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","B"]}}));
    assert_eq!((s.doc.materials.get("B"), s.doc.appearances.bodies.get("B").map(|l| &l.name)), (None, None));
    assert_eq!(s.doc.materials.get("Mesh").map(String::as_str), Some("Steel"));
}

/// #38132 review: a part of a suppressed conversion takes nothing from another body whose name it was
/// first given, and a name it gives up keeps nothing for a body renamed to it later.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_renamed_while_suppressed_takes_and_leaves_no_looks() {
    let mut s = mesh_of_blocks(2);
    for (name, y) in [("B", 50), ("D", 80)] {
        run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[0,y,0],"body_name":name,"operation":"new"}));
    }
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    for (body, material, color, look) in [("Mesh", "Steel", "#ffffff", "white"), ("B", "Aluminum", "#ff0000", "red")] {
        run(&mut s, "material.assign", json!({"bodies":[body],"material":material}));
        run(&mut s, "appearance.assign", json!({"bodies":[body],"color":color,"name":look}));
    }
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    let of = |s: &Session, part: &str| (s.doc.materials.get(part).cloned(), s.doc.appearances.bodies.get(part).map(|l| l.name.clone()));
    let mesh = of(&s, "Mesh");
    assert_eq!(mesh, (Some("Steel".to_string()), Some("white".to_string())));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","B"]}}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","C"]}}));
    assert_eq!(of(&s, "C"), mesh, "the mesh's, not B's");
    assert_eq!(of(&s, "B"), (Some("Aluminum".to_string()), Some("red".to_string())), "B keeps its own");
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","E"]}}));
    assert_eq!(of(&s, "E"), mesh);
    run(&mut s, "body.rename", json!({"body":"D","name":"C"}));
    assert_eq!(of(&s, "C"), (None, None), "D was never of the mesh");
}

/// #38132 review: one edit that mends a conversion that failed and gives its parts new names leaves
/// each part what it had under its old name, and a name given up keeps nothing.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_renamed_by_the_edit_that_mends_the_conversion_keep_their_looks() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B","E"]}}));
    for (part, material, color, name) in [("A", "Steel", "#ffffff", "white"), ("B", "Aluminum", "#ff0000", "red")] {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
        run(&mut s, "appearance.assign", json!({"bodies":[part],"color":color,"name":name}));
    }
    let of = |s: &Session, part: &str| (s.doc.materials.get(part).cloned(), s.doc.appearances.bodies.get(part).map(|l| l.name.clone()));
    let before = ["A", "B", "E"].map(|part| of(&s, part));
    assert!(before[0] != before[1] && before[1] != before[2]);
    let Some(solidcraft_doc::FeatureKind::MeshConvert { tolerance, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) else { panic!() };
    *tolerance = "0 mm".into();
    s.refresh();
    assert!(s.model.result(id).unwrap().error.is_some(), "no tolerance, no conversion");
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"tolerance":"0.01 mm","body_names":["C","D","F"]}}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["C", "D", "F"]);
    assert_eq!(["C", "D", "F"].map(|part| of(&s, part)), before, "F had none as E and has none");
    assert_eq!((of(&s, "A"), of(&s, "B")), ((None, None), (None, None)));
}

/// #38132 review: an edit that only mends a conversion gives its parts nothing: one that had neither a
/// material nor an appearance before has none after.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_conversion_mended_under_its_names_leaves_a_bare_part_bare() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    let Some(solidcraft_doc::FeatureKind::MeshConvert { tolerance, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) else { panic!() };
    *tolerance = "0 mm".into();
    s.refresh();
    assert!(s.model.result(id).unwrap().error.is_some(), "no tolerance, no conversion");
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"tolerance":"0.01 mm"}}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Mesh", "Mesh (2)"]);
    assert_eq!(s.doc.materials.get("Mesh").map(String::as_str), Some("Steel"));
    assert_eq!(s.doc.materials.get("Mesh (2)"), None);
}

/// #38132 review: a part that had the converted mesh's own name keeps what it has when the edit that
/// mends the conversion renames it. The import keeps that name too, but no other body has it.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_with_the_meshs_name_keeps_its_material_when_mended_and_renamed() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","Mesh"]}}));
    for (part, material) in [("A", "Steel"), ("Mesh", "Aluminum")] {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
    }
    let Some(solidcraft_doc::FeatureKind::MeshConvert { tolerance, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) else { panic!() };
    *tolerance = "0 mm".into();
    s.refresh();
    assert!(s.model.result(id).unwrap().error.is_some(), "no tolerance, no conversion");
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"tolerance":"0.01 mm","body_names":["C","D"]}}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["C", "D"]);
    assert_eq!(["C", "D"].map(|part| s.doc.materials.get(part).map(String::as_str)), [Some("Steel"), Some("Aluminum")]);
}

/// #38132 review: where an edit moves the first part's name to another and tells one more part apart,
/// the added part takes what the first one has after the edit, not what its new name stood for before.
#[test]
#[cfg(feature = "mesh-convert")]
fn an_added_part_takes_what_the_renamed_first_part_keeps() {
    let mut s = mesh_of_blocks(2);
    let mut grown = mesh_of_blocks(3).doc.features[0].kind.clone();
    let FeatureKind::MeshImport { meshes, .. } = &mut grown else { panic!() };
    meshes[0].name = "Grown".into();
    s.doc_mut().add_feature(grown, None).unwrap();
    s.refresh();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B"]}}));
    for (part, material) in [("A", "Steel"), ("B", "Aluminum")] {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body":"Grown","body_names":["B","C","D"]}}));
    assert_no_errors(&s);
    let of = |part: &str| s.doc.materials.get(part).map(String::as_str);
    assert_eq!(["B", "C", "D"].map(of), [Some("Steel"), Some("Aluminum"), Some("Steel")]);
}

/// #38132 review: a part an edit adds is new also where it gets the name another one had: that one
/// takes its material along, and the added part takes the first one's.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_added_under_the_name_of_another_takes_the_first_ones_material() {
    let mut s = mesh_of_blocks(2);
    let mut grown = mesh_of_blocks(3).doc.features[0].kind.clone();
    let FeatureKind::MeshImport { meshes, .. } = &mut grown else { panic!() };
    meshes[0].name = "Grown".into();
    s.doc_mut().add_feature(grown, None).unwrap();
    s.refresh();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B"]}}));
    for (part, material) in [("A", "Steel"), ("B", "Aluminum")] {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body":"Grown","body_names":["C","A","B"]}}));
    assert_no_errors(&s);
    let of = |part: &str| s.doc.materials.get(part).map(String::as_str);
    assert_eq!(["C", "A", "B"].map(of), [Some("Steel"), Some("Aluminum"), Some("Steel")]);
}

/// #38132 review: an added part that gets the converted mesh's own name takes the first one's material,
/// not the mesh's that is still kept under the name.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_added_under_the_meshs_name_takes_the_first_ones_material() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"standard"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A"]}}));
    run(&mut s, "material.assign", json!({"bodies":["A"],"material":"Aluminum"}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"method":"reconstruct","body_names":["A","Mesh"]}}));
    assert_no_errors(&s);
    let of = |part: &str| s.doc.materials.get(part).map(String::as_str);
    assert_eq!(["A", "Mesh"].map(of), [Some("Aluminum"), Some("Aluminum")], "{:?}", body_names(&s));
}

/// #38132 review: a name asked for twice while the conversion is suppressed stays the first part's, with
/// its material; two names exchanged still take theirs along.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_name_given_twice_while_suppressed_keeps_the_first_parts_material() {
    for (names, want) in
        [(["A", "B", "B"], [Some("Steel"), Some("Aluminum"), None]), (["A", "C", "B"], [Some("Steel"), Some("Aluminum"), Some("Brass")])]
    {
        let mut s = mesh_of_blocks(3);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        let id = s.doc.features.last().unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B","C"]}}));
        for (part, material) in [("A", "Steel"), ("B", "Aluminum"), ("C", "Brass")] {
            run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
        }
        run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names": names}}));
        for (name, want) in names.iter().zip(want).filter(|(_, want)| want.is_some()) {
            assert_eq!(s.doc.materials.get(*name).map(String::as_str), want, "{names:?}: {name}");
        }
    }
}

/// #38132 review: a body that takes the name of a part whose conversion is suppressed stays where it is:
/// the place that part was moved to is not the body's.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_body_named_as_a_moved_part_while_suppressed_stays_where_it_is() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Block"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    let away = solidcraft_doc::rigid(Vec3::new(0.0, 30.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert("Mesh (2)".into(), away);
    s.refresh();
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    let place = |s: &Session, name: &str| s.world_state().unwrap().body(name).unwrap().mesh().bounds();
    let before = place(&s, "Block");
    run(&mut s, "body.rename", json!({"body":"Block","name":"Mesh (2)"}));
    assert!(!s.doc.body_offsets.contains_key("Mesh (2)"), "the part's place is left to the body");
    assert_eq!(format!("{:?}", place(&s, "Mesh (2)")), format!("{before:?}"));
}

/// #38132 review: two parts that exchange names in the History stay where they are, one of them
/// moved away in a design of an earlier version.
#[test]
#[cfg(feature = "mesh-convert")]
fn parts_that_exchange_names_stay_where_they_are() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct","replace_source":false}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B"]}}));
    let away = solidcraft_doc::rigid(Vec3::new(0.0, 30.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert("B".into(), away);
    s.refresh();
    let place = |s: &Session, name: &str| format!("{:?}", s.world_state().unwrap().body(name).unwrap().mesh().bounds());
    let before = [place(&s, "A"), place(&s, "B")];
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["B","A"]}}));
    assert_no_errors(&s);
    assert_eq!([place(&s, "B"), place(&s, "A")], before);
}

/// #38132 review: a suppressed conversion beside its kept mesh is given a name for its second part
/// that the first one's default takes. Built again, the part gets another name, and its material
/// with it; nothing stays under the name it asked for.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_built_under_another_name_than_it_asked_for_keeps_its_material() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct","replace_source":false}));
    let id = s.doc.features.last().unwrap().id;
    let made = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect() };
    let parts = made(&s);
    assert_eq!(parts, ["Mesh Solid", "Mesh Solid (2)"]);
    for (part, material) in parts.iter().zip(["Steel", "Aluminum"]) {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
    }
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","Mesh Solid"]}}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_no_errors(&s);
    let parts = made(&s);
    let of = |part: &String| s.doc.materials.get(part).map(String::as_str);
    assert_eq!(parts.iter().map(of).collect::<Vec<_>>(), [Some("Steel"), Some("Aluminum")], "{parts:?}: {:?}", s.doc.materials);
    let kept: Vec<&String> = s.doc.materials.keys().filter(|name| !parts.contains(name) && *name != "Mesh").collect();
    assert!(kept.is_empty(), "a material is left under {kept:?}");
}

/// #38132 review: an edit that gives the parts other names moves nothing between them: each keeps
/// the material and appearance it had under the name before.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_an_edit_renames_keep_their_own_material_and_appearance() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    for (part, material, color, name) in [("Mesh", "Steel", "#ffffff", "white"), ("Mesh (2)", "Aluminum", "#ff0000", "red")] {
        run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
        run(&mut s, "appearance.assign", json!({"bodies":[part],"color":color,"name":name}));
    }
    let of = |s: &Session, part: &str| (s.doc.materials.get(part).cloned(), s.doc.appearances.bodies.get(part).map(|l| l.name.clone()));
    let before = ["Mesh", "Mesh (2)", "Mesh (3)"].map(|part| of(&s, part));
    assert_ne!(before[0], before[1]);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B","C"]}}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["A", "B", "C"]);
    assert_eq!(["A", "B", "C"].map(|part| of(&s, part)), before);
}

/// #38132 review: a part keeps the material it has now when it gets a former name back. What was kept
/// under that name is gone with it.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_that_gets_a_former_name_back_keeps_what_it_has_now() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    let named = |s: &mut Session, name: &str| run(s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh",name]}}));
    let of = |s: &Session, part: &str| (s.doc.materials.get(part).cloned(), s.doc.appearances.bodies.get(part).map(|l| l.name.clone()));
    let looks = |s: &mut Session, part: &str, material: &str, color: &str, look: &str| {
        run(s, "material.assign", json!({"bodies":[part],"material":material}));
        run(s, "appearance.assign", json!({"bodies":[part],"color":color,"name":look}));
        (Some(material.to_string()), Some(look.to_string()))
    };
    named(&mut s, "B");
    let first = looks(&mut s, "B", "Steel", "#ffffff", "white");
    named(&mut s, "C");
    assert_eq!((of(&s, "C"), of(&s, "B")), (first, (None, None)), "the look goes with the part");
    let second = looks(&mut s, "C", "Aluminum", "#ff0000", "red");
    named(&mut s, "B");
    assert_no_errors(&s);
    assert_eq!((of(&s, "B"), of(&s, "C")), (second, (None, None)));
}

/// #38132 review: a part that gets the mesh's name back, the first one or another, keeps what it has
/// now. Steel and white, kept under that name since it was the first part's, came back with it.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_that_gets_the_name_of_the_mesh_back_keeps_what_it_has_now() {
    for names in [["Mesh", "B"], ["A", "Mesh"]] {
        let mut s = mesh_of_blocks(2);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        let id = s.doc.features.last().unwrap().id;
        let of = |s: &Session, part: &str| (s.doc.materials.get(part).cloned(), s.doc.appearances.bodies.get(part).map(|l| l.name.clone()));
        let looks = |s: &mut Session, part: &str, material: &str, color: &str, look: &str| {
            run(s, "material.assign", json!({"bodies":[part],"material":material}));
            run(s, "appearance.assign", json!({"bodies":[part],"color":color,"name":look}));
        };
        looks(&mut s, "Mesh", "Steel", "#ffffff", "white");
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B"]}}));
        looks(&mut s, "A", "Aluminum", "#ff0000", "red");
        looks(&mut s, "B", "Brass", "#00ff00", "green");
        let before = ["A", "B"].map(|part| of(&s, part));
        assert_ne!(before[0], before[1]);
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names": names}}));
        assert_no_errors(&s);
        assert_eq!(body_names(&s), names);
        assert_eq!(names.map(|part| of(&s, part)), before, "{names:?}");
    }
}

/// #38132 review: the mesh goes when it is converted, so a part past the first can have its name, where
/// it lies as before also on a moved mesh. The parts without a name of their own are numbered after it.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_past_the_first_can_have_the_name_of_the_mesh() {
    let mut s = mesh_of_blocks(3);
    // Stored placements place bodies in a design with components.
    run(&mut s, "component.create", json!({"name":"Beside"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    s.doc_mut().body_offsets.insert("Mesh".into(), solidcraft_doc::rigid(Vec3::new(7., 3., 0.), Vec3::ZERO, Vec3::Z, 0.));
    s.refresh();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    let boxes = |s: &Session| -> Vec<[f64; 6]> {
        let bounds = |b: &solidcraft_doc::ModelBody| b.mesh().bounds();
        let world = s.world_state().unwrap();
        world.bodies.iter().map(bounds).map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::round)).collect()
    };
    let before = boxes(&s);
    assert_eq!(before, [0., 30., 60.].map(|x| [7. + x, 3., 0., 17. + x, 13., 10.]));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Lid","","Mesh"]}}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Lid", "Mesh (2)", "Mesh"]);
    assert_eq!(boxes(&s), before, "every part stays where the mesh is");
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","","Mesh"]}}));
    assert_eq!(body_names(&s), ["Mesh", "Mesh (2)", "Mesh (3)"], "the first part has it here");
}

/// #38132 review: a body that takes the name of a part that is not built now has its own looks, and
/// keeps them as the mesh gets a new name. The part, built again, is made of what the mesh is.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_body_with_the_name_of_a_part_not_built_keeps_its_own_looks() {
    for own in [true, false] {
        let mut s = mesh_of_blocks(2);
        run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[0,50,0],"body_name":"Box","operation":"new"}));
        run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        let id = s.doc.features.last().unwrap().id;
        assert_eq!(s.doc.materials.get("Mesh (2)").map(String::as_str), Some("Steel"));
        run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
        run(&mut s, "body.rename", json!({"body":"Box","name":"Mesh (2)"}));
        assert_eq!(s.doc.materials.get("Mesh (2)"), None, "the box was never of the mesh");
        if own {
            run(&mut s, "material.assign", json!({"bodies":["Mesh (2)"],"material":"Aluminum"}));
        }
        let box_has = s.doc.materials.get("Mesh (2)").cloned();
        assert_eq!(box_has.as_deref(), own.then_some("Aluminum"));
        run(&mut s, "body.rename", json!({"body":"Mesh","name":"Stand"}));
        assert_eq!(s.doc.materials.get("Mesh (2)").cloned(), box_has, "renaming the mesh leaves the box alone");
        run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
        assert_no_errors(&s);
        let parts = body_names(&s);
        assert_eq!(parts.len(), 3, "{parts:?}");
        for part in &parts {
            let expected = if part == "Mesh (2)" { box_has.as_deref() } else { Some("Steel") };
            assert_eq!(s.doc.materials.get(part).map(String::as_str), expected, "{part} of {parts:?}");
        }
    }
}

/// #38132 review: the mesh and another body get one name in one command, while the conversion is not
/// built. The part waiting under `Mesh (2)` takes none of the names the command gives, so what is kept
/// for it is not lost to the other body, and it comes back with it.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_not_built_takes_no_name_the_same_rename_gives_to_a_body() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[0,50,0],"body_name":"Box","operation":"new"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "material.assign", json!({"bodies":["Mesh (2)"],"material":"Aluminum"}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "body.rename", json!({"bodies":["Mesh","Box"],"name":"Stand"}));
    let has = |s: &Session, part: &str| s.doc.materials.get(part).cloned();
    assert_eq!(body_names(&s).iter().filter(|n| n.starts_with("Stand")).count(), 2);
    assert_eq!(has(&s, "Stand (2)"), None, "the box was never of the mesh");
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_no_errors(&s);
    let parts: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert_eq!(has(&s, &parts[1]).as_deref(), Some("Aluminum"), "{parts:?}");
}

/// #38132 review: an edit of the import adds a block to the mesh. The conversion, built all along,
/// makes one part more, of what the first is made of. A part with a material of its own keeps it.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_that_an_edit_of_the_import_adds_takes_the_first_ones_looks() {
    let mut s = mesh_of_blocks(2);
    let three = mesh_of_blocks(3);
    let import =
        |s: &Session| s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::MeshImport { .. })).map(|f| (f.id, f.kind.clone())).unwrap();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    run(&mut s, "material.assign", json!({"bodies":["Mesh (2)"],"material":"Aluminum"}));
    let (FeatureKind::MeshImport { meshes, .. }, id) = (import(&three).1, import(&s).0) else { panic!("the import of the mesh") };
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"meshes": serde_json::to_value(&meshes).unwrap()}}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Mesh", "Mesh (2)", "Mesh (3)"]);
    let has = |part: &str| s.doc.materials.get(part).map(String::as_str);
    assert_eq!(["Mesh", "Mesh (2)", "Mesh (3)"].map(has), [Some("Steel"), Some("Aluminum"), Some("Steel")]);
    assert_eq!(s.doc.appearances.bodies.get("Mesh (3)").map(|l| l.name.as_str()), Some("white"));
}

/// #38132 review: the edit that adds the part is left to be evaluated later, and another command
/// evaluates it. The part takes the first one's looks all the same, and undo takes both back.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_that_a_deferred_edit_adds_takes_the_first_ones_looks() {
    let mut s = mesh_of_blocks(2);
    let three = mesh_of_blocks(3);
    let import = |s: &Session| s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::MeshImport { .. })).cloned().unwrap();
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    let FeatureKind::MeshImport { meshes, .. } = import(&three).kind else { panic!("the import of the mesh") };
    let id = import(&s).id;
    s.set_defer_edit_refreshes(true);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"meshes": serde_json::to_value(&meshes).unwrap()}}));
    s.set_defer_edit_refreshes(false);
    assert_eq!(body_names(&s).len(), 2, "not evaluated yet");
    run(&mut s, "select.clear", json!({}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Mesh", "Mesh (2)", "Mesh (3)"]);
    assert_eq!(s.doc.materials.get("Mesh (3)").map(String::as_str), Some("Steel"));
    assert_eq!(s.doc.appearances.bodies.get("Mesh (3)").map(|l| l.name.as_str()), Some("white"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(body_names(&s).len(), 2);
    assert_eq!(s.doc.materials.get("Mesh (3)"), None);
}

/// #38132 review: a run of deferred edits whose last one changes nothing evaluates the ones before it,
/// and the part they add has the first one's looks. So it has after an undo that goes back only part
/// of the run, to a design stored before the part was built.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_of_a_deferred_run_has_its_looks_at_every_step_of_the_run() {
    for unchanged in [true, false] {
        let mut s = mesh_of_blocks(2);
        let three = mesh_of_blocks(3);
        let import = |s: &Session| s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::MeshImport { .. })).cloned().unwrap();
        run(&mut s, "solid.box", json!({"corner":[0,200,0],"length":10,"width":10,"height":10,"operation":"new_body","body_name":"X"}));
        let other = s.doc.features.last().unwrap().id;
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
        run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
        let FeatureKind::MeshImport { meshes, .. } = import(&three).kind else { panic!("the import of the mesh") };
        let id = import(&s).id;
        let steps = s.undo.len();
        s.set_defer_edit_refreshes(true);
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"meshes": serde_json::to_value(&meshes).unwrap()}}));
        s.set_defer_edit_refreshes(false);
        run(&mut s, "timeline.edit", json!({"feature": other, "set": {"height": if unchanged { 10 } else { 12 }}}));
        assert_no_errors(&s);
        let has = |s: &Session| {
            let look = s.doc.appearances.bodies.get("Mesh (3)").map(|l| l.name.clone());
            (body_names(s).contains(&"Mesh (3)".to_string()), s.doc.materials.get("Mesh (3)").cloned(), look)
        };
        let built = (true, Some("Steel".to_string()), Some("white".to_string()));
        assert_eq!(has(&s), built, "unchanged {unchanged}");
        assert_eq!(s.undo.len(), steps + if unchanged { 1 } else { 2 });
        if !unchanged {
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(has(&s), built, "between the two edits");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(has(&s), built, "the whole run again");
            run(&mut s, "edit.undo", json!({}));
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(has(&s), (false, None, None), "before the run");
    }
}

/// #38132 review: a body that takes the name of a part that is not built now keeps its own place in the
/// mass, collision shape and edges: the part was left out of the mass, or had one given, and was without
/// a collision shape or edges.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_body_that_takes_a_waiting_parts_name_keeps_its_own_settings() {
    for given in [None, Some(2.5)] {
        let mut s = mesh_of_blocks(2);
        run(&mut s, "solid.box", json!({"corner":[0,200,0],"length":10,"width":10,"height":10,"operation":"new_body","body_name":"Block"}));
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        let id = s.doc.features.last().unwrap().id;
        match given {
            None => drop(s.doc_mut().massless_bodies.insert("Mesh (2)".into())),
            Some(kg) => drop(s.doc_mut().body_masses.insert("Mesh (2)".into(), kg)),
        }
        s.doc_mut().collision_shapes.insert("Mesh (2)".into(), solidcraft_doc::CollisionShape::Box);
        s.doc_mut().edgeless_bodies.insert("Mesh (2)".into());
        run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
        run(&mut s, "body.rename", json!({"body":"Block","name":"Mesh (2)"}));
        assert!(body_names(&s).contains(&"Mesh (2)".to_string()));
        assert!(!s.doc.massless_bodies.contains("Mesh (2)"), "in the mass as before");
        assert_eq!(s.doc.body_masses.get("Mesh (2)"), None);
        assert!(!s.doc.collision_shapes.contains_key("Mesh (2)") && !s.doc.edgeless_bodies.contains("Mesh (2)"));
    }
}

/// #38132 review: a part without a name is not given the one a part after it asks for, built or not.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_without_a_name_leaves_the_names_that_later_parts_ask_for() {
    for suppressed in [false, true] {
        let mut s = mesh_of_blocks(3);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        let id = s.doc.features.last().unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","B","C"]}}));
        run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": suppressed}));
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["Mesh","","Mesh (2)"]}}));
        run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
        assert_no_errors(&s);
        assert_eq!(body_names(&s), ["Mesh", "Mesh (3)", "Mesh (2)"], "suppressed {suppressed}");
    }
}

/// #38132 review: the first part asks for a taken name of 121 characters and gets its number after the
/// whole of it. A new place stored under that name moves the part at once, as in the design opened anew.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_place_stored_under_a_long_numbered_name_moves_the_part() {
    let mut s = mesh_of_blocks(2);
    run(&mut s, "component.create", json!({"name":"Beside"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let long = "L".repeat(121);
    run(&mut s, "solid.box", json!({"corner":[0,200,0],"length":10,"width":10,"height":10,"operation":"new_body","body_name":long}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":[long]}}));
    let part = format!("{long} (2)");
    assert!(body_names(&s).contains(&part), "{:?}", body_names(&s));
    let left = |s: &Session| {
        let world = s.world_state().unwrap();
        world.bodies.iter().find(|b| b.definition_name() == part).unwrap().mesh().bounds().min.x.round()
    };
    for x in [50., 90.] {
        s.doc_mut().body_offsets.insert(part.clone(), solidcraft_doc::rigid(Vec3::new(x, 0., 0.), Vec3::ZERO, Vec3::Z, 0.));
        s.refresh();
        assert_no_errors(&s);
        assert_eq!(left(&s), left(&Session::new(Document::from_json(&s.doc.to_json()).unwrap())), "{x}");
        assert_eq!(left(&s), x);
    }
}

/// #38132 review: names exchanged between parts, in one edit, take nothing along: the material and
/// appearance stay with the geometry, also where one name goes to a part after it and one is new, and
/// where the conversion is suppressed as the names change.
#[test]
#[cfg(feature = "mesh-convert")]
fn parts_that_exchange_names_keep_their_own_material_and_appearance() {
    for suppressed in [false, true] {
        let mut s = mesh_of_blocks(3);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        let id = s.doc.features.last().unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names":["A","B","C"]}}));
        for (part, material, color, name) in [("A", "Steel", "#ffffff", "white"), ("B", "Aluminum", "#ff0000", "red")] {
            run(&mut s, "material.assign", json!({"bodies":[part],"material":material}));
            run(&mut s, "appearance.assign", json!({"bodies":[part],"color":color,"name":name}));
        }
        let of = |s: &Session, part: &str| (s.doc.materials.get(part).cloned(), s.doc.appearances.bodies.get(part).map(|l| l.name.clone()));
        let before = ["A", "B", "C"].map(|part| of(&s, part));
        assert!(before[0] != before[1] && before[1] != before[2] && before[0] != before[2], "{before:?}");
        if suppressed {
            run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
        }
        for names in [["C", "A", "B"], ["A", "C", "B"], ["C", "D", "A"]] {
            run(&mut s, "timeline.edit", json!({"feature": id, "set": {"body_names": names}}));
            assert_eq!(names.map(|part| of(&s, part)), before, "{names:?}, suppressed {suppressed}");
        }
        if suppressed {
            run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
        }
        assert_no_errors(&s);
        assert_eq!(body_names(&s), ["C", "D", "A"]);
        assert_eq!(["C", "D", "A"].map(|part| of(&s, part)), before, "suppressed {suppressed}");
    }
}

/// #38132 review: an edit that keeps the mesh beside its solids gives the first solid a new name. It
/// takes the mesh's material and appearance with the others.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_beside_a_mesh_an_edit_keeps_take_its_material() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"standard"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Mesh"],"color":"#ffffff","name":"white"}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"method":"reconstruct","keep_mesh":true}}));
    assert_no_errors(&s);
    let parts = body_names(&s);
    assert_eq!(parts.len(), 4, "{parts:?}");
    for part in &parts {
        assert_eq!(s.doc.materials.get(part).map(String::as_str), Some("Steel"), "{part} of {parts:?}");
        assert_eq!(s.doc.appearances.bodies.get(part).map(|l| l.name.as_str()), Some("white"), "{part} of {parts:?}");
    }
}

/// #38132 review: opening a design while a conversion of the last one is suppressed changes nothing in
/// the opened design: its conversion has the same id, and its parts keep having no material.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_design_opened_over_a_suppressed_conversion_keeps_its_parts_without_a_material() {
    let path = std::env::temp_dir().join(format!("solidcraft-parts-{}.sc", std::process::id()));
    let mut saved = mesh_of_blocks(3);
    run(&mut saved, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = saved.doc.features.last().unwrap().id;
    run(&mut saved, "material.assign", json!({"bodies":["Mesh"],"material":"Steel"}));
    run(&mut saved, "file.save", json!({"path": path}));

    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"standard"}));
    assert_eq!(s.doc.features.last().unwrap().id, id);
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "doc.open", json!({"path": path}));
    let _ = std::fs::remove_file(&path);
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Mesh", "Mesh (2)", "Mesh (3)"]);
    assert_eq!(s.doc.materials, saved.doc.materials);
}

/// #38132 review: the parts of a mesh whose name leaves no room for a number are numbered after its
/// start, and follow the mesh's new name as those of a short name do.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_of_a_mesh_with_a_long_name_follow_its_new_name() {
    let mut s = mesh_of_blocks(3);
    let long = "L".repeat(124);
    run(&mut s, "body.rename", json!({"body":"Mesh","name":long}));
    run(&mut s, "mesh.convert", json!({"body":long,"method":"reconstruct"}));
    let start = "L".repeat(120);
    assert_eq!(body_names(&s), [long.clone(), format!("{start} (2)"), format!("{start} (3)")]);
    run(&mut s, "timeline.rollback", json!({"position":1}));
    run(&mut s, "body.rename", json!({"body":long,"name":"Stand"}));
    run(&mut s, "timeline.roll_to_end", json!({}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Stand", "Stand (2)", "Stand (3)"]);
}

/// #38132 review: the parts of a suppressed conversion follow the mesh's new name as those of one
/// behind the history marker do; the one with a name of its own keeps it.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_of_a_suppressed_conversion_follow_its_meshs_new_name() {
    let mut s = mesh_of_blocks(4);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "body.rename", json!({"body":"Mesh (3)","name":"Foot"}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "body.rename", json!({"body":"Mesh","name":"Stand"}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Stand", "Stand (2)", "Foot", "Stand (4)"]);
}

/// #36008: a part named by hand as a numbered one (`Mesh (9)`) keeps that name when the mesh gets
/// another, while the one beside it, still named after the mesh, follows.
#[test]
#[cfg(feature = "mesh-convert")]
fn a_part_named_by_hand_with_a_number_keeps_its_name() {
    let mut s = mesh_of_blocks(3);
    run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
    run(&mut s, "body.rename", json!({"body":"Mesh (2)","name":"Mesh (9)"}));
    run(&mut s, "timeline.rollback", json!({"position":1}));
    run(&mut s, "body.rename", json!({"body":"Mesh","name":"Stand"}));
    run(&mut s, "timeline.roll_to_end", json!({}));
    assert_no_errors(&s);
    assert_eq!(body_names(&s), ["Stand", "Mesh (9)", "Stand (3)"]);
}

/// #36008: with the history rolled back to the mesh, its new name reaches every solid still named
/// after it, not the first alone (#31973). A part with a name of its own keeps it, and so do those
/// named after the mesh once a later feature names one, which would lose its body.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_of_a_mesh_follow_its_new_name_until_they_have_their_own() {
    for used in [false, true] {
        let mut s = mesh_of_blocks(4);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        run(&mut s, "body.rename", json!({"body":"Mesh (3)","name":"Foot"}));
        if used {
            run(&mut s, "solid.fillet", json!({"body":"Mesh (2)","edges":[[30,0,5]],"radius":1}));
        }
        run(&mut s, "timeline.rollback", json!({"position":1}));
        assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
        run(&mut s, "body.rename", json!({"body":"Mesh","name":"Stand"}));
        run(&mut s, "timeline.roll_to_end", json!({}));
        assert_no_errors(&s);
        let expected = if used { ["Stand", "Mesh (2)", "Foot", "Mesh (4)"] } else { ["Stand", "Stand (2)", "Foot", "Stand (4)"] };
        assert_eq!(body_names(&s), expected, "a later feature names one: {used}");
        assert_eq!(body_names(&Session::new(Document::from_json(&s.doc.to_json()).unwrap())), expected);
    }
}

/// #38132 review: a mesh renamed to a name of 126 characters gives it to its first solid alone. The
/// others would be named 130 characters long, more than a name may have, so they keep theirs. One of
/// 124 leaves room for the number.
#[test]
#[cfg(feature = "mesh-convert")]
fn the_parts_of_a_mesh_take_no_name_longer_than_one_may_be() {
    for (long, room) in [(124, true), (126, false)] {
        let mut s = mesh_of_blocks(3);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","method":"reconstruct"}));
        run(&mut s, "timeline.rollback", json!({"position":1}));
        let name = "S".repeat(long);
        run(&mut s, "body.rename", json!({"body":"Mesh","name":name}));
        run(&mut s, "timeline.roll_to_end", json!({}));
        assert_no_errors(&s);
        let rest = if room { name.as_str() } else { "Mesh" };
        assert_eq!(body_names(&s), [name.clone(), format!("{rest} (2)"), format!("{rest} (3)")], "{long}");
    }
}

/// #784: STL is closed as written where faces meet (a fillet, a bored hole): every edge of the
/// file, keyed by its exact f32 ends, is shared by exactly two triangles, as in 3MF.
#[test]
fn stl_export_is_closed_where_faces_meet() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "BoxFillet"}));
    run(&mut s, "solid.fillet", json!({"body": "BoxFillet", "edges": [[15, 0, 10]], "radius": 2}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 12, "base": [60, 0, 0], "operation": "new", "body_name": "CylHole"}));
    run(&mut s, "solid.hole", json!({"position": [60, 0, 12], "diameter": 6}));
    let state = s.model.state();
    for name in ["BoxFillet", "CylHole"] {
        let body = &state.bodies.iter().find(|b| b.name == name).unwrap().body;
        let expected = solidcraft_kernel::measure(body).unwrap().volume;
        for format in [solidcraft_io::Format::STL_BINARY, solidcraft_io::Format::STL_ASCII] {
            let bytes = solidcraft_io::export(&state, &[name.to_string()], format, name).unwrap();
            let tris = solidcraft_io::read_stl(&bytes).unwrap();
            let key = |p: [f32; 3]| p.map(f32::to_bits);
            let mut edges = std::collections::HashMap::new();
            for t in &tris {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    let (a, b) = (key(a), key(b));
                    *edges.entry(if a < b { (a, b) } else { (b, a) }).or_insert(0) += 1;
                }
            }
            let open = edges.values().filter(|n| **n != 2).count();
            assert_eq!(open, 0, "{name} {format:?}: {open} edges not shared by exactly two triangles");
            let p = |v: [f32; 3]| Vec3::new(v[0] as f64, v[1] as f64, v[2] as f64);
            let v: f64 = tris.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
            assert!((v - expected).abs() <= expected * 1e-3, "{name} {format:?}: STL volume {v}, body {expected}");
            let mf = solidcraft_io::export(&state, &[name.to_string()], solidcraft_io::Format::THREE_MF, name).unwrap();
            let (objs, _) = solidcraft_io::read_3mf(&mf).unwrap();
            assert_eq!(tris.len(), objs.iter().map(|o| o.triangles.len()).sum::<usize>(), "{name} {format:?}: STL and 3MF triangles");
        }
    }
}

#[test]
fn save_mesh_rejects_unknown_format_and_slicer_without_writing() {
    let mut s = imported_box();
    // Its own file name: `save_mesh_writes_stl_and_3mf` writes `solidcraft-save-mesh-<pid>.stl`, and
    // sharing it made this one fail when the two ran together.
    let path = std::env::temp_dir().join(format!("solidcraft-save-mesh-rejected-{}.stl", std::process::id()));
    let _ = std::fs::remove_file(&path);
    for params in
        [json!({"path":path,"format":"nope"}), json!({"path":path,"slicer":"no such slicer anywhere"}), json!({"path":path,"slicer":"/bin/sh"})]
    {
        assert!(s.execute("file.save_mesh", &params).is_err());
        assert!(!path.exists());
    }
}

#[test]
fn save_mesh_writes_stl_and_3mf() {
    let mut s = imported_box();
    let dir = std::env::temp_dir();
    for (ext, format) in [("stl", None), ("3mf", None), ("dat", Some("3mf"))] {
        let path = dir.join(format!("solidcraft-save-mesh-{}.{ext}", std::process::id()));
        let mut params = json!({"path": path});
        if let Some(f) = format {
            params["format"] = json!(f);
        }
        s.execute("file.save_mesh", &params).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        // A 3MF file is a zip archive; a binary STL starts with its 80-byte header.
        assert_eq!(bytes.starts_with(b"PK"), ext == "3mf" || format == Some("3mf"), "{ext}");
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn installed_slicers_are_listed() {
    let mut s = imported_box();
    let r = s.execute("file.slicers", &json!({})).unwrap();
    assert!(r["slicers"].is_array());
}

#[test]
fn send_to_slicer_needs_a_slicer_and_bodies() {
    let mut s = imported_box();
    assert!(s.execute("file.send_to_slicer", &json!({"bodies":["Mesh"]})).is_err());
    assert!(s.execute("file.send_to_slicer", &json!({"slicer":"no such slicer anywhere","bodies":["Mesh"]})).is_err());
    // Nothing selected and nothing named.
    assert!(s.execute("file.send_to_slicer", &json!({"slicer":"no such slicer anywhere"})).is_err());
}

/// The chosen-programs list and the made-up slicers are process-wide: tests that set them take
/// turns.
pub(crate) static CHOSEN_PROGRAMS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `file.save_mesh` with a `slicer` writes where the caller said and hands that file over, by the
/// same steps as `file.send_to_slicer`.
#[cfg(unix)]
#[test]
fn save_mesh_with_a_chosen_program_writes_the_file_where_asked_and_sends_it_there() {
    use std::os::unix::fs::PermissionsExt;
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = std::env::temp_dir().join(format!("solidcraft-save-mesh-send-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (script, seen, out) = (dir.join("fake-slicer"), dir.join("seen"), dir.join("part.stl"));
    std::fs::write(&script, format!("#!/bin/sh\necho \"$@\" >> {}\n", seen.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = script.to_string_lossy().into_owned();
    crate::slicers::set_chosen_programs(std::slice::from_ref(&spec));
    let mut s = imported_box();
    let r = s.execute("file.save_mesh", &json!({"path": out, "slicer": spec, "single_instance": false}));
    crate::slicers::set_chosen_programs(&[]);
    let r = r.unwrap();
    assert_eq!(r["path"].as_str(), out.to_str());
    assert!(out.exists(), "written where it was asked");
    assert!(r.get("slicer").is_some() && r.get("slicer_error").is_none(), "{r}");
    for _ in 0..100 {
        if seen.exists() && std::fs::metadata(&seen).unwrap().len() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert_eq!(std::fs::read_to_string(&seen).unwrap().trim(), out.to_str().unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Puts back what the tests of the slicer commands make up, even when one fails.
pub(crate) struct MadeUp;

impl Drop for MadeUp {
    fn drop(&mut self) {
        *crate::slicers::TEST_DETECTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        *crate::slicers::TEST_BUSCTL.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        *crate::slicers::TEST_READY_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        crate::slicers::set_chosen_programs(&[]);
    }
}

/// The entry point of the first reported failure: a path that `file.slicers` lists is accepted by
/// `file.save_mesh`, the file is written where asked, the result keeps its contract, and a path that
/// is not listed, or that several entries share, is refused without writing anything.
#[cfg(unix)]
#[test]
fn save_mesh_accepts_the_path_of_a_listed_appimage_and_refuses_the_others() {
    use crate::slicers::{Slicer, TEST_DETECTED, test_support::fake_program};
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _reset = MadeUp;
    let dir = std::env::temp_dir().join(format!("solidcraft-save-mesh-listed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let seen = dir.join("seen");
    let image = fake_program(&dir, "PrusaSlicer-2.9.AppImage", &format!("echo \"$@\" >> {}", seen.display()));
    let other = fake_program(&dir, "other", "exit 0");
    let launcher = fake_program(&dir, "shared-launcher", "exit 0");
    let entry = |name: &str, command: Vec<String>| Slicer { id: name.into(), name: name.into(), command, icon: None, prusa_major: None };
    *TEST_DETECTED.lock().unwrap() = Some(vec![
        entry("prusa", vec![image.clone()]),
        entry("one", vec![launcher.clone(), "run".into(), "--branch=a".into()]),
        entry("two", vec![launcher.clone(), "run".into(), "--branch=b".into()]),
    ]);
    let mut s = imported_box();
    let plain = dir.join("plain.stl");
    let plain_result = s.execute("file.save_mesh", &json!({"path": plain})).unwrap();
    // Listed: accepted, written where asked, the same export as without a slicer, then handed over.
    let out = dir.join("part.stl");
    let r = s.execute("file.save_mesh", &json!({"path": out, "slicer": image, "single_instance": false})).unwrap();
    assert_eq!((&r["bytes"], &r["format"]), (&plain_result["bytes"], &plain_result["format"]), "the export's result is as before");
    assert_eq!(r["path"].as_str(), out.to_str());
    // The same STL; its 80-byte header carries the file's name, which differs.
    assert_eq!(std::fs::read(&out).unwrap()[80..], std::fs::read(&plain).unwrap()[80..]);
    assert!(r.get("slicer").is_some() && r.get("slicer_error").is_none(), "{r}");
    for _ in 0..100 {
        if std::fs::metadata(&seen).map(|m| m.len() > 0).unwrap_or(false) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(std::fs::read_to_string(&seen).unwrap().trim().ends_with(out.to_str().unwrap()));
    // Not listed, and shared by two entries: refused, and nothing is written.
    for (spec, name) in [(other.as_str(), "other.stl"), (launcher.as_str(), "ambiguous.stl"), ("/bin/sh", "sh.stl")] {
        let path = dir.join(name);
        assert!(s.execute("file.save_mesh", &json!({"path": path, "slicer": spec})).is_err(), "{spec}");
        assert!(!path.exists(), "{spec}: nothing written");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// The entry point of the second: a PrusaSlicer 3 that is not running is started on its own, waited
/// for, and only then sent the file `file.save_mesh` wrote.
#[cfg(unix)]
#[test]
fn save_mesh_with_a_cold_prusaslicer_3_waits_for_it_before_sending() {
    save_mesh_to_a_cold_prusaslicer_3("cold", 0.0, 0.0);
}

/// The same on a slow machine: the slicer takes a second to start and to take the file, and each
/// look at the bus takes a second. Whether the file waits must not depend on how fast that is.
#[cfg(unix)]
#[test]
fn save_mesh_with_a_slow_cold_prusaslicer_3_still_waits_for_it_before_sending() {
    save_mesh_to_a_cold_prusaslicer_3("slow", 1.0, 1.0);
}

/// The same where the temporary folder's name has a space and a quote in it: the made-up
/// slicer and bus still write inside the test's own folder.
#[cfg(unix)]
#[test]
fn save_mesh_with_a_cold_prusaslicer_3_in_a_folder_with_a_space_waits_for_it_before_sending() {
    save_mesh_to_a_cold_prusaslicer_3("in a folder with a space and a ' quote", 0.0, 0.0);
}

/// `file.save_mesh` to a made-up PrusaSlicer 3 that is not running: its launcher takes `start`
/// seconds before it logs what it was started with, and each look at the bus takes `look` seconds.
///
/// Nothing here depends on how fast the machine is. The slicer is on the bus only once it has
/// started (it has logged its start) and has been looked for twice, so the file can only follow the
/// start; the log is read once both lines are in; and the slicer is waited for longer than
/// [`crate::slicers::READY_LIMIT`], which is there for a slicer that hangs, not one that is slow.
/// The limits below are for a hang only.
#[cfg(unix)]
fn save_mesh_to_a_cold_prusaslicer_3(tag: &str, start: f64, look: f64) {
    use crate::slicers::test_support::{fake_program, sh_quote};
    use crate::slicers::{Slicer, TEST_BUSCTL, TEST_DETECTED, TEST_READY_LIMIT};
    use std::time::{Duration, Instant};
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _reset = MadeUp;
    let dir = std::env::temp_dir().join(format!("solidcraft-save-mesh-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let launcher_dir = dir.join("slic3r-app-launcher");
    std::fs::create_dir_all(&launcher_dir).unwrap();
    let (log, up, early) = (dir.join("log"), dir.join("up"), dir.join("sent-early"));
    let pause = |seconds: f64| if seconds > 0. { format!("sleep {seconds}; ") } else { String::new() };
    // Given a file before the bus said the slicer was up: noted when it is started, before its own delay.
    let launcher = fake_program(
        &launcher_dir,
        "PrusaSlicer",
        &format!(
            "[ $# -gt 1 ] && [ ! -e {u} ] && : > {e}; {p}echo \"$@\" >> {l}",
            u = sh_quote(&up),
            e = sh_quote(&early),
            p = pause(start),
            l = sh_quote(&log)
        ),
    );
    let count = dir.join("count");
    // Not on the bus the first two looks, nor before it has started; there after that.
    let busctl = fake_program(
        &dir,
        "busctl",
        &format!(
            "n=$(cat {c} 2>/dev/null || echo 0); echo $((n+1)) > {c}; {p}echo ':1.5 1 x'; if [ $n -ge 2 ] && [ -s {l} ]; then : > {u}; echo 'com.prusa3d.prusaslicer.BroadcastListener.ab 2 y'; fi; exit 0",
            c = sh_quote(&count),
            p = pause(look),
            l = sh_quote(&log),
            u = sh_quote(&up)
        ),
    );
    *TEST_BUSCTL.lock().unwrap() = Some(busctl);
    *TEST_READY_LIMIT.lock().unwrap() = Some(Duration::from_secs(120));
    *TEST_DETECTED.lock().unwrap() =
        Some(vec![Slicer { id: "prusa".into(), name: "PrusaSlicer".into(), command: vec![launcher], icon: None, prusa_major: Some(3) }]);
    let mut s = imported_box();
    let out = dir.join("part.stl");
    let r = s.execute("file.save_mesh", &json!({"path": out, "slicer": "prusa", "single_instance": false})).unwrap();
    assert!(out.exists());
    assert!(r.get("slicer").is_some() && r.get("slicer_timeout").is_none(), "{r}");
    // The launcher it was sent to runs on its own: read the log once it has written its line.
    let read = || std::fs::read_to_string(&log).unwrap_or_default().lines().map(String::from).collect::<Vec<_>>();
    let hang = Instant::now() + Duration::from_secs(60);
    while read().len() < 2 && Instant::now() < hang {
        std::thread::sleep(Duration::from_millis(20));
    }
    let lines = read();
    // Started with no file, then sent the file, both with the flag (the preference could not take it away).
    assert_eq!(lines, ["--single-instance".to_string(), format!("--single-instance {}", out.display())]);
    assert!(std::fs::read_to_string(&count).unwrap().trim().parse::<u32>().unwrap() >= 3, "it looked until it was up");
    assert!(!early.exists(), "the file was sent before the slicer was on the bus");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn unsaved_designs_of_one_name_send_to_different_files_and_one_design_to_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("solidcraft-open-in-slicer-uid-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-slicer");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = script.to_string_lossy().into_owned();
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut a, mut b) = (imported_box(), imported_box());
    assert_eq!((a.path.is_none(), a.doc.name == b.doc.name), (true, true));
    // Chosen list is process-wide: set it for this test, clear it before leaving.
    crate::slicers::set_chosen_programs(std::slice::from_ref(&spec));
    let send = |s: &mut Session| {
        s.execute("file.send_to_slicer", &json!({"slicer": spec, "bodies": ["Mesh"]})).map(|r| r["path"].as_str().unwrap().to_string())
    };
    let (a1, a2, b1) = (send(&mut a), send(&mut a), send(&mut b));
    crate::slicers::set_chosen_programs(&[]);
    let (a1, a2, b1) = (a1.unwrap(), a2.unwrap(), b1.unwrap());
    assert_eq!(a1, a2, "sending again from one document keeps one file");
    assert_ne!(a1, b1, "two unsaved documents with the same name and bodies get their own files");
    std::fs::remove_dir_all(std::path::Path::new(&a1).parent().unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// `name` is the sent file's name, as given: the slicer and the printer show it. Without it the
/// file keeps the name made from the design and the bodies.
#[cfg(unix)]
#[test]
fn send_to_slicer_names_the_file_as_asked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("solidcraft-open-in-slicer-name-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-slicer");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = script.to_string_lossy().into_owned();
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = imported_box();
    crate::slicers::set_chosen_programs(std::slice::from_ref(&spec));
    let mut send = |extra: Value| {
        let mut p = json!({"slicer": spec, "bodies": ["Mesh"], "wait": "no"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        s.execute("file.send_to_slicer", &p)
    };
    let (unnamed, named, again, stl, null) = (
        send(json!({})),
        send(json!({"name": "Bracket-Base rev C"})),
        send(json!({"name": "Bracket-Base rev C"})),
        send(json!({"name": "Bracket-Base rev C", "format": "stl"})),
        send(json!({"name": null})),
    );
    crate::slicers::set_chosen_programs(&[]);
    let (unnamed, named, again, stl, null) = (unnamed.unwrap(), named.unwrap(), again.unwrap(), stl.unwrap(), null.unwrap());
    let file = |r: &Value| std::path::PathBuf::from(r["path"].as_str().unwrap());
    assert_eq!(file(&named).file_name().unwrap(), "Bracket-Base rev C.3mf");
    assert_eq!(file(&named).parent(), file(&unnamed).parent(), "in the same private folder");
    assert!(std::fs::read(file(&named)).unwrap().starts_with(b"PK"));
    assert_eq!((file(&again), again["numbered"].as_bool()), (file(&named), Some(false)), "sending again replaces the file");
    assert_eq!(file(&stl).file_name().unwrap(), "Bracket-Base rev C.stl");
    let old = file(&unnamed).file_stem().unwrap().to_string_lossy().into_owned();
    let code = old.rsplit_once('-').map(|(_, code)| code).unwrap_or_default();
    assert!(code.len() == 16 && code.chars().all(|c| c.is_ascii_hexdigit()), "{old}: without `name`, the design's name and its code as before");
    assert_eq!(file(&null), file(&unnamed), "a null name is no name");
    std::fs::remove_dir_all(file(&named).parent().unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// A `name` that could leave the slicer folder, or that a file system refuses, is turned down
/// before anything is written or started.
#[test]
fn send_to_slicer_refuses_a_name_that_is_not_a_plain_file_name() {
    let mut s = imported_box();
    for name in [json!("../up"), json!("a\\b"), json!("C:part"), json!(""), json!("  "), json!("part."), json!(".hidden"), json!(7), json!(["a"])] {
        let e = s.execute("file.send_to_slicer", &json!({"slicer": "no such slicer anywhere", "bodies": ["Mesh"], "name": name})).unwrap_err();
        assert!(e.to_string().contains("`name`"), "{name}: {e}");
    }
    // A name that passes is not what stops this call: the slicer is.
    let e = s.execute("file.send_to_slicer", &json!({"slicer": "no such slicer anywhere", "bodies": ["Mesh"], "name": "Bracket"})).unwrap_err();
    assert!(e.to_string().contains("no slicer"), "{e}");
}

/// The first Save As gives the design a path, and with it a new file name, once. Later sends keep
/// the name that comes from the saved path.
#[cfg(unix)]
#[test]
fn the_first_save_as_changes_the_file_name_once() {
    use std::os::unix::fs::PermissionsExt;
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = std::env::temp_dir().join(format!("solidcraft-open-in-slicer-saveas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-slicer");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = script.to_string_lossy().into_owned();
    let mut s = imported_box();
    crate::slicers::set_chosen_programs(std::slice::from_ref(&spec));
    let send = |s: &mut Session| {
        s.execute("file.send_to_slicer", &json!({"slicer": spec, "bodies": ["Mesh"]})).map(|r| r["path"].as_str().unwrap().to_string())
    };
    let before = [send(&mut s), send(&mut s)];
    // What Save As does to the session: the design now has a path.
    s.path = Some("/designs/box.solidcraft".into());
    let after = [send(&mut s), send(&mut s), send(&mut s)];
    crate::slicers::set_chosen_programs(&[]);
    let (before, after) = (before.map(Result::unwrap), after.map(Result::unwrap));
    assert_eq!(before[0], before[1], "unsaved: one file");
    assert_ne!(before[0], after[0], "Save As: the name changes");
    assert!(after.iter().all(|p| *p == after[0]), "saved: the same name every time");
    std::fs::remove_dir_all(std::path::Path::new(&after[0]).parent().unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn send_to_slicer_writes_3mf_and_starts_the_program_with_it() {
    use std::os::unix::fs::PermissionsExt;
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = imported_box();
    let dir = std::env::temp_dir().join(format!("solidcraft-open-in-slicer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (script, seen) = (dir.join("fake-slicer"), dir.join("seen"));
    // Publish the acknowledgement only after writing it: cleanup must wait for every launch.
    let writing = dir.join("writing");
    std::fs::write(&script, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nmv '{}' '{}'\n", writing.display(), writing.display(), seen.display()))
        .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Mesh"}]}));
    // A program nobody chose is refused; once it is among the user's chosen ones it starts.
    assert!(s.execute("file.send_to_slicer", &json!({"slicer": script})).is_err());
    crate::slicers::set_chosen_programs(&[script.to_string_lossy().into_owned()]);
    let r = s.execute("file.send_to_slicer", &json!({"slicer": script}));
    // Never leave the chosen list set for other tests in this process.
    if r.is_err() {
        crate::slicers::set_chosen_programs(&[]);
    }
    let r = r.unwrap();
    assert_eq!(r["format"], "3mf");
    let file = r["path"].as_str().unwrap().to_string();
    assert!(std::fs::read(&file).unwrap().starts_with(b"PK"));
    let await_launch = |expected: &str| {
        for _ in 0..100 {
            if seen.exists() {
                assert_eq!(std::fs::read_to_string(&seen).unwrap().trim(), expected);
                std::fs::remove_file(&seen).unwrap();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("fake slicer did not acknowledge {expected}");
    };
    await_launch(&file);
    // Sending the same bodies again replaces the file; the same name in the same private folder.
    let again = s.execute("file.send_to_slicer", &json!({"slicer": script})).unwrap();
    assert_eq!((again["path"].as_str(), again["numbered"].as_bool()), (Some(file.as_str()), Some(false)));
    await_launch(&file);
    let stl = s.execute("file.send_to_slicer", &json!({"slicer": script, "format": "stl"})).unwrap();
    assert!(stl["path"].as_str().unwrap().ends_with(".stl"));
    assert_ne!(stl["path"], r["path"]);
    await_launch(stl["path"].as_str().unwrap());
    crate::slicers::set_chosen_programs(&[]);
    std::fs::remove_dir_all(std::path::Path::new(&file).parent().unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn send_to_slicer_can_keep_the_file_in_a_folder_numbered_or_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = imported_box();
    let dir = std::env::temp_dir().join(format!("solidcraft-slicer-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-slicer");
    std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Two folders deep and not there yet; and a folder whose name ends in a space is that folder.
    let keep = dir.join("kept/inner");
    let spaced = dir.join("spaced ");
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":"Mesh"}]}));
    crate::slicers::set_chosen_programs(&[script.to_string_lossy().into_owned()]);
    let send = |s: &mut Session, extra: Value| {
        let mut p = json!({"slicer": script, "wait": "no", "format": "stl", "copy_to": keep});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        s.execute("file.send_to_slicer", &p)
    };
    let (first, second) = (send(&mut s, json!({})), send(&mut s, json!({})));
    let (replace_a, replace_b) = (send(&mut s, json!({"copy_overwrite": true})), send(&mut s, json!({"copy_overwrite": true})));
    crate::slicers::set_chosen_programs(&[]);
    let (first, second, replace_a, replace_b) = (first.unwrap(), second.unwrap(), replace_a.unwrap(), replace_b.unwrap());
    let name = |r: &Value| std::path::Path::new(r["path"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned();
    // Each send is a new version in the folder the user chose, and the file is really there.
    let stem = name(&first).trim_end_matches("-v1.stl").to_string();
    assert_eq!((name(&first), first["version"].as_u64(), first["copy"].as_bool()), (format!("{stem}-v1.stl"), Some(1), Some(true)));
    assert_eq!((name(&second), second["version"].as_u64()), (format!("{stem}-v2.stl"), Some(2)));
    assert!(first["path"].as_str().unwrap().starts_with(keep.to_str().unwrap()));
    assert!(!std::fs::read(first["path"].as_str().unwrap()).unwrap().is_empty());
    // Overwriting keeps one file named after the design, and no version number.
    assert_eq!((name(&replace_a), replace_a["version"].is_null()), (format!("{stem}.stl"), true));
    assert_eq!(replace_a["path"], replace_b["path"]);
    let files = std::fs::read_dir(&keep).unwrap().count();
    assert_eq!(files, 3, "v1, v2 and the replaced one");
    crate::slicers::set_chosen_programs(&[script.to_string_lossy().into_owned()]);
    let in_spaced = send(&mut s, json!({"copy_to": spaced}));
    crate::slicers::set_chosen_programs(&[]);
    assert!(in_spaced.unwrap()["path"].as_str().unwrap().starts_with(spaced.to_str().unwrap()), "the folder keeps its spelling");
    // Without `copy_to` the file still goes to the slicer folder.
    crate::slicers::set_chosen_programs(&[script.to_string_lossy().into_owned()]);
    let plain = s.execute("file.send_to_slicer", &json!({"slicer": script, "wait": "no", "format": "stl"}));
    crate::slicers::set_chosen_programs(&[]);
    let plain = plain.unwrap();
    assert!(plain["copy"].is_null() && !plain["path"].as_str().unwrap().starts_with(keep.to_str().unwrap()));
    std::fs::remove_dir_all(std::path::Path::new(plain["path"].as_str().unwrap()).parent().unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// A slicer that reads STEP is sent the exact bodies as a `.step` file; one that does not (Cura)
/// is refused before anything is written. A program the user picked counts as the slicer its name
/// says, so a build of OrcaSlicer added under Custom… takes STEP too.
#[cfg(unix)]
#[test]
fn send_to_slicer_sends_step_to_the_slicers_that_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let _turn = CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = std::env::temp_dir().join(format!("solidcraft-send-step-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = |name: &str| {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_string_lossy().into_owned()
    };
    let (orca, cura) = (program("orca-slicer"), program("cura"));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Block"}));
    crate::slicers::set_chosen_programs(&[orca.clone(), cura.clone()]);
    let step = s.execute("file.send_to_slicer", &json!({"slicer": orca, "bodies": ["Block"], "format": "step"}));
    let stp = s.execute("file.send_to_slicer", &json!({"slicer": orca, "bodies": ["Block"], "format": "STP"}));
    let refused = s.execute("file.send_to_slicer", &json!({"slicer": cura, "bodies": ["Block"], "format": "step"}));
    let unknown = s.execute("file.send_to_slicer", &json!({"slicer": orca, "bodies": ["Block"], "format": "iges"}));
    crate::slicers::set_chosen_programs(&[]);
    let (step, stp) = (step.unwrap(), stp.unwrap());
    let file = step["path"].as_str().unwrap().to_string();
    assert!(file.ends_with(".step"), "{file}");
    assert_eq!(step["format"], "step");
    assert!(std::fs::read(&file).unwrap().starts_with(b"ISO-10303-21;"));
    assert_eq!(stp["path"], step["path"], "stp names the same format");
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("does not take step"), "{refused}");
    assert!(unknown.is_err());
    // Only this test's file: the slicer folder is shared with the other sends.
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

type Uploads = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;

/// A session whose "host" records what it is handed and answers `answer`.
fn easyprint_host(s: &mut Session, answer: std::result::Result<(), String>) -> Uploads {
    let seen = Uploads::default();
    let log = seen.clone();
    s.easyprint_upload = Some(std::sync::Arc::new(move |name, bytes| {
        log.lock().unwrap().push((name.to_string(), bytes));
        answer.clone()
    }));
    seen
}

#[test]
fn open_in_easyprint_hands_the_host_a_3mf_or_an_stl_that_reads_back() {
    let mut s = imported_box();
    let seen = easyprint_host(&mut s, Ok(()));
    let r = s.execute("file.open_in_easyprint", &json!({"consent": true, "bodies": ["Mesh"]})).unwrap();
    assert_eq!(r["uploading"], true);
    s.execute("file.open_in_easyprint", &json!({"consent": true, "bodies": ["Mesh"], "format": "stl"})).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!((seen[0].0.ends_with(".3mf"), seen[1].0.ends_with(".stl")), (true, true), "{:?}", seen.iter().map(|u| &u.0).collect::<Vec<_>>());
    assert!(seen[0].1.starts_with(b"PK"), "a 3MF is a zip");
    // The STL reads back as the imported mesh: its triangles, closed (every side shared by two
    // triangles, each way once), enclosing the 10 × 20 × 30 box's 6000 mm³.
    let imported = match &s.doc.features[0].kind {
        FeatureKind::MeshImport { meshes, .. } => meshes[0].triangles.len() / 3,
        other => panic!("{other:?}"),
    };
    let tris = solidcraft_io::read_stl(&seen[1].1).unwrap();
    assert_eq!(tris.len(), imported);
    let key = |p: [f32; 3]| p.map(f32::to_bits);
    let mut sides = std::collections::HashMap::<_, i32>::new();
    for t in &tris {
        for i in 0..3 {
            let (a, b) = (key(t[i]), key(t[(i + 1) % 3]));
            *sides.entry(if a < b { (a, b) } else { (b, a) }).or_default() += if a < b { 1 } else { -1 };
        }
    }
    assert!(sides.values().all(|n| *n == 0), "an open or inconsistently wound STL");
    let at = |p: [f32; 3]| Vec3::new(p[0].into(), p[1].into(), p[2].into());
    let volume: f64 = tris.iter().map(|t| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0).sum();
    assert!((volume - 6000.0).abs() < 1e-6, "{volume}");
    let (lo, hi) = tris
        .iter()
        .flatten()
        .fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| (std::array::from_fn(|i| lo[i].min(p[i])), std::array::from_fn(|i| hi[i].max(p[i]))));
    assert_eq!((lo, hi), ([0.0; 3], [10.0, 20.0, 30.0]));
}

#[test]
fn open_in_easyprint_without_consent_a_host_or_bodies_uploads_nothing() {
    let mut s = imported_box();
    let e = s.execute("file.open_in_easyprint", &json!({"consent": true, "bodies": ["Mesh"]})).unwrap_err().to_string();
    assert!(e.contains("not supported yet"), "{e}");
    let seen = easyprint_host(&mut s, Ok(()));
    assert!(s.execute("file.open_in_easyprint", &json!({"bodies": ["Mesh"]})).is_err());
    assert!(s.execute("file.open_in_easyprint", &json!({"consent": false, "bodies": ["Mesh"]})).is_err());
    assert!(s.execute("file.open_in_easyprint", &json!({"consent": true})).is_err(), "nothing selected, nothing named");
    assert!(s.execute("file.open_in_easyprint", &json!({"consent": true, "bodies": ["Mesh"], "format": "step"})).is_err());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn open_in_easyprint_reports_a_host_that_cannot_start_and_a_model_over_the_limit() {
    let mut s = imported_box();
    let seen = easyprint_host(&mut s, Err("no network".into()));
    let e = s.execute("file.open_in_easyprint", &json!({"consent": true, "bodies": ["Mesh"]})).unwrap_err().to_string();
    assert!(e.contains("no network"), "{e}");
    // An STL is 50 bytes a triangle: 2.1 million of them are over 100 MB.
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "big.stl".into(),
            meshes: vec![MeshData {
                name: "Big".into(),
                positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.].into(),
                triangles: [0u32, 1, 2].repeat(2_100_000).into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut big = Session::new(doc);
    let seen_big = easyprint_host(&mut big, Ok(()));
    let e = big.execute("file.open_in_easyprint", &json!({"consent": true, "bodies": ["Big"], "format": "stl"})).unwrap_err().to_string();
    assert!(e.contains("100 MB at most"), "{e}");
    assert!(seen_big.lock().unwrap().is_empty());
    assert_eq!(seen.lock().unwrap().len(), 1);
}

fn insert_box_mesh(s: &mut Session, suffix: &str) -> (String, u64) {
    let mut source = imported_box();
    let path = std::env::temp_dir().join(format!("solidcraft-convert-component-{}-{suffix}.stl", std::process::id()));
    run(&mut source, "file.save_mesh", json!({"path":path}));
    let result = run(s, "file.insert_mesh", json!({"path":path,"name":"Mesh 1"}));
    std::fs::remove_file(path).unwrap();
    let component = result["component"].as_u64().unwrap();
    let state = s.model.state();
    let body = state.bodies.iter().find(|body| s.doc.model_body_component(body) == component).unwrap().name.clone();
    (body, component)
}

#[test]
fn inserted_mesh_converts_in_its_owner_from_an_active_ancestor() {
    for nested in [false, true] {
        let mut s = Session::default();
        if nested {
            run(&mut s, "component.create", json!({"name":"Assembly"}));
        }
        let context = (s.active_component, s.active_occurrence_path.clone());
        let (body, owner) = insert_box_mesh(&mut s, if nested { "nested" } else { "root" });
        let before = s.doc.to_json();
        assert!(s.execute("mesh.convert", &json!({"body":body,"tolerance":"2 mm"})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!((s.active_component, s.active_occurrence_path.clone()), context);
        run(&mut s, "mesh.convert", json!({"body":body,"tolerance":"0.01 mm"}));
        assert_eq!((s.active_component, s.active_occurrence_path.clone()), context);
        let check = |s: &Session| {
            let state = s.model.state();
            let converted = state.body(&body).unwrap();
            assert!(!converted.body.is_mesh());
            assert_eq!(converted.body.faces(0.01).unwrap().len(), 6);
            assert_eq!(s.doc.model_body_component(converted), owner);
            assert_eq!(s.doc.feature(converted.feature).unwrap().component, owner);
            assert!(s.model.results.iter().all(|r| r.error.is_none()));
        };
        check(&s);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        check(&s);
        check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()));
    }
}

#[test]
fn conversion_from_another_branch_names_the_component_to_activate() {
    let mut s = Session::default();
    let (body, _) = insert_box_mesh(&mut s, "other-branch");
    run(&mut s, "component.create", json!({"name":"Other"}));
    let before = s.doc.to_json();
    let context = (s.active_component, s.active_occurrence_path.clone());
    let error = s.execute("mesh.convert", &json!({"body":body})).unwrap_err().to_string();
    assert!(error.contains("activate component 'Mesh 1' first"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!((s.active_component, s.active_occurrence_path.clone()), context);
}

/// A mesh body of a component placed twice converts under its second placement's name, the one
/// the selection and the Browser hold: the conversion edits the component, so both placements
/// then show the solid. Given as `body` and taken from the selection.
#[test]
fn a_second_placements_mesh_body_converts_by_the_name_the_world_shows() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mesh-convert-placed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl").to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "file.save_mesh", json!({"path": stl}));
    for by_selection in [false, true] {
        let mut s = Session::default();
        run(&mut s, "file.insert_mesh", json!({"path": stl}));
        run(&mut s, "occurrence.copy", json!({"component": "cube", "translate": [0, 40, 0]}));
        let definition = s.model.state().bodies[0].name.clone();
        let world = s.world_state().unwrap();
        let second = world.bodies.iter().map(|b| b.name.clone()).find(|n| *n != definition).expect("a second placement");
        assert!(world.bodies.len() == 2 && world.bodies.iter().all(|b| b.body.is_mesh()), "two placed mesh bodies");
        if by_selection {
            s.selection = vec![Sel::Body { name: second.clone() }];
            run(&mut s, "mesh.convert", json!({"tolerance": "0.05 mm"}));
        } else {
            run(&mut s, "mesh.convert", json!({"body": second, "tolerance": "0.05 mm"}));
        }
        let world = s.world_state().unwrap();
        assert_eq!(world.bodies.len(), 2);
        assert!(world.bodies.iter().all(|b| !b.body.is_mesh()), "by selection {by_selection}: both placements show the solid");
        match &s.doc.features.last().unwrap().kind {
            FeatureKind::MeshConvert { body, .. } => assert_eq!(body.to_string(), definition, "the feature names the component's body"),
            other => panic!("{other:?}"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "solidcore")]
/// Preserve perpendicular analytic bores and attached sketches through moves, undo and cache-free reopen.
#[test]
fn perpendicular_bores_survive_conversion_undo_and_cold_reopen() {
    use cad_values::{Loop2, Plane, Region2, Vec2};
    use solidcraft_kernel::{BoolOp, boolean, box_solid, extrude_planar_regions};
    let base = box_solid(Vec3::ZERO, Vec3::new(20., 16., 2.)).unwrap();
    let wall = box_solid(Vec3::new(4., 0., 2.), Vec3::new(8., 16., 12.)).unwrap();
    let mut source = boolean(&base, &wall, BoolOp::Union).unwrap().unwrap();
    let circle = |center| Region2 { outer: Loop2::circle(center, 2.), holes: vec![] };
    for (plane, start, end, center) in [(Plane::XY, 0., 2., Vec2::new(14., 8.)), (Plane::YZ, 4., 8., Vec2::new(8., 8.))] {
        let tool = extrude_planar_regions(&plane, &[circle(center)], start, end).unwrap();
        source = boolean(&source, &tool, BoolOp::Cut).unwrap().unwrap();
    }
    let mesh = source.mesh(&solidcraft_kernel::MeshTolerance::chord(0.005)).unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "analytic-bracket.stl".into(),
            meshes: vec![MeshData {
                name: "Bracket".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported bracket"),
    )
    .unwrap();
    // File import pins its body's name before the first model-changing command.
    doc.features.last_mut().unwrap().body_names = vec!["Bracket".into()];
    let mut s = Session::new(doc);
    let before = s.doc.to_json();
    run(&mut s, "mesh.convert", json!({"body":"Bracket","tolerance":"0.05 mm"}));
    let check = |s: &Session| {
        let state = s.model.state();
        let body = &state.body("Bracket").unwrap().body;
        assert!(!body.is_mesh());
        assert!(body.validity().is_empty());
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - (1280. - 24. * std::f64::consts::PI)).abs() < 0.02, "{volume}");
        assert!(solidcraft_kernel::measure(body).unwrap().merged.face_types.get("cylinder").copied().unwrap_or(0) >= 2);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    };
    check(&s);
    {
        let state = s.model.state();
        let body = &state.body("Bracket").unwrap().body;
        let step = solidcraft_kernel::step_export(&[body], "Analytic bracket").unwrap();
        let imported = solidcraft_kernel::step_import(&step).unwrap();
        assert_eq!(imported.bodies.len(), 1);
        let measure = solidcraft_kernel::measure(&imported.bodies[0].body).unwrap();
        assert!((measure.volume - (1280. - 24. * std::f64::consts::PI)).abs() < 0.02);
        assert_eq!(measure.merged.face_types.get("cylinder"), Some(&2));
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    check(&s);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()));
    run(&mut s, "parameters.add", json!({"name":"shift","expression":"0 mm"}));
    run(&mut s, "solid.move", json!({"bodies":["Bracket"],"translate":["shift","shift","shift"]}));
    let mut points = Vec::new();
    for (i, normal) in [-Vec3::X, Vec3::Z].into_iter().enumerate() {
        let (index, point) = {
            let state = s.model.state();
            let body = state.body("Bracket").unwrap();
            let index =
                body.body.faces(0.01).unwrap().into_iter().find(|face| face.plane_normal.is_some_and(|n| n.dot(normal) > 0.99)).unwrap().index;
            (index, solidcraft_doc::naming::face_spot(body, index).unwrap().point)
        };
        points.push(point);
        let name = format!("Attached{i}");
        run(&mut s, "sketch.create", json!({"plane":{"body":"Bracket","face":point,"index":index},"project_edges":true,"name":name}));
        let id = s.doc.find_feature(&name).unwrap().id;
        let FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("expected sketch") };
        assert!(matches!(plane, solidcraft_doc::PlaneRef::Face { anchor: Some(_), .. }));
        run(&mut s, "sketch.finish", json!({}));
    }
    let check_sketches = |s: &Session, shift: f64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let state = s.model.state();
        for (i, point) in points.iter().enumerate() {
            let id = s.doc.find_feature(&format!("Attached{i}")).unwrap().id;
            let plane = state.sketch(id).unwrap().plane;
            assert!((*point + Vec3::new(shift, shift, shift) - plane.origin).dot(plane.normal()).abs() < 1e-7);
        }
    };
    check_sketches(&s, 0.);
    run(&mut s, "parameters.change", json!({"name":"shift","expression":"5 mm"}));
    check_sketches(&s, 5.);
    check_sketches(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), 5.);
    run(&mut s, "edit.undo", json!({}));
    check_sketches(&s, 0.);
    run(&mut s, "edit.redo", json!({}));
    check_sketches(&s, 5.);
}

/// Changed mesh inputs or fit tolerance must invalidate old face anchors instead of reusing an ordinal.
#[test]
fn reconstructed_face_attachments_do_not_retarget_when_reconstruction_inputs_change() {
    let mut s = imported_box();
    run(&mut s, "parameters.add", json!({"name":"size","expression":"1","unit":""}));
    run(&mut s, "solid.scale", json!({"bodies":["Mesh"],"factor":"size"}));
    run(&mut s, "parameters.add", json!({"name":"fit","expression":"0.01 mm"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","tolerance":"fit"}));
    let index = s
        .model
        .state()
        .body("Mesh")
        .unwrap()
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .find(|face| face.plane_normal.is_some_and(|normal| normal.x < -0.99))
        .unwrap()
        .index;
    run(&mut s, "sketch.create", json!({"plane":{"body":"Mesh","face":[0,10,15],"index":index},"name":"Attached"}));
    run(&mut s, "sketch.finish", json!({}));
    let id = s.doc.find_feature("Attached").unwrap().id;
    run(&mut s, "parameters.change", json!({"name":"size","expression":"2"}));
    assert!(s.model.results.iter().any(|r| r.id == id && r.error.is_some()), "a changed input must not reuse a recovered face ordinal");
    let cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!(cold.model.results.iter().any(|r| r.id == id && r.error.is_some()));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    run(&mut s, "parameters.change", json!({"name":"fit","expression":"0.02 mm"}));
    assert!(s.model.results.iter().any(|r| r.id == id && r.error.is_some()), "a changed tolerance must not reuse a recovered face ordinal");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Unused source vertices are absent from display meshes but still distinguish reconstruction inputs.
#[test]
fn reconstructed_face_identity_tracks_vertices_omitted_from_the_display_mesh() {
    let mut first = imported_box().doc.as_ref().clone();
    let FeatureKind::MeshImport { meshes, .. } = &mut first.features[0].kind else { panic!("mesh import") };
    let mut positions = meshes[0].positions.to_vec();
    positions.extend([1., 1., 1.]);
    meshes[0].positions = positions.into();
    let mut second = first.clone();
    let FeatureKind::MeshImport { meshes, .. } = &mut second.features[0].kind else { panic!("mesh import") };
    *std::sync::Arc::make_mut(&mut meshes[0].positions).last_mut().unwrap() = 2.;
    let display = |doc: &Document| {
        let s = Session::new(doc.clone());
        serde_json::to_value(s.model.state().body("Mesh").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap()).unwrap()
    };
    assert_eq!(display(&first), display(&second), "the changed vertex is not used for display");
    let names = |doc: Document| {
        let mut s = Session::new(doc);
        run(&mut s, "mesh.convert", json!({"body":"Mesh","tolerance":"0.01 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        solidcraft_doc::naming::face_names(s.model.state().body("Mesh").unwrap()).as_ref().clone()
    };
    assert_ne!(names(first), names(second), "source changes must not reuse recovered face identities");
}

/// Face Extrude keeps a source-bound internal profile and rejects its stale attachment after
/// a tolerance edit, including after a cache-free reopen; undo restores the original reference.
#[test]
fn converted_face_extrusion_keeps_its_source_bound_profile_across_reopen_and_undo() {
    let mut s = imported_box();
    run(&mut s, "parameters.add", json!({"name":"fit","expression":"0.01 mm"}));
    run(&mut s, "mesh.convert", json!({"body":"Mesh","tolerance":"fit"}));
    run(&mut s, "solid.extrude", json!({"face":[5,10,30],"distance":5,"operation":"join"}));
    let profile = s.doc.features.iter().find(|feature| matches!(&feature.kind, FeatureKind::Sketch { .. })).unwrap().id;
    let check = |s: &Session, stale: bool| {
        assert!(
            matches!(
                &s.doc.feature(profile).unwrap().kind,
                FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { name: Some(_), anchor: Some(_), .. }, .. }
            ),
            "face Extrude must keep its source-bound linked profile"
        );
        if stale {
            assert!(
                s.model.results.iter().any(|result| result.id == profile && result.error.is_some()),
                "a changed tolerance must refuse the old source-bound profile: {:?}",
                s.model.results
            );
        } else {
            assert!(s.model.results.iter().all(|result| result.error.is_none()), "{:?}", s.model.results);
            let state = s.model.state();
            let volume = solidcraft_kernel::measure(&state.body("Mesh").unwrap().body).unwrap().volume;
            assert!((volume - 7000.).abs() < 1e-6, "{volume}");
        }
    };
    check(&s, false);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), false);
    run(&mut s, "parameters.change", json!({"name":"fit","expression":"0.02 mm"}));
    check(&s, true);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), true);
    run(&mut s, "edit.undo", json!({}));
    check(&s, false);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), false);
}

/// #22924: opening the lock file SolidCraft keeps beside an open design says what it is and
/// which design to open, not that an importer could read it.
#[test]
fn open_names_the_design_a_lock_file_belongs_to() {
    use solidcraft_io::design_lock;
    let dir = std::env::temp_dir().join(format!("solidcraft-open-lock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let design = dir.join("hemisphere.sc");
    let lock = design_lock::lock_path(&design);
    let open_any = || Session::default().execute("doc.open", &json!({"path": lock.to_string_lossy()})).unwrap_err().to_string();
    let open = || {
        let error = open_any();
        assert!(error.contains("lock file for hemisphere.sc") && error.contains("Open hemisphere.sc instead"), "{error}");
        assert!(!error.contains("export STEP") && !error.contains("importer plugin"), "{error}");
        error
    };
    let mut held = design_lock::Lock::mine(design_lock::now_secs());
    held.host = "workshop-pc".into();
    design_lock::write(&design, &held).unwrap();
    let error = open();
    assert!(error.contains("open in SolidCraft on workshop-pc"), "{error}");
    // Outside the folders the caller may use, the lock is not read to say who holds it.
    let refused = solidcraft_io::vfs::scoped(Some(Default::default()), open_any);
    assert!(!refused.contains("workshop-pc"), "{refused}");
    // A lock left by a crash says nothing about who has the design open now.
    held.refreshed = 0;
    design_lock::write(&design, &held).unwrap();
    let error = open();
    assert!(!error.contains("workshop-pc"), "{error}");
    // Another program's file with such a name is not called SolidCraft's.
    let other = dir.join(".~report.xlsx.lock");
    std::fs::write(&other, b"someone").unwrap();
    let error = Session::default().execute("doc.open", &json!({"path": other.to_string_lossy()})).unwrap_err().to_string();
    assert!(error.contains("can't open .lock files"), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #36432: opening or inserting an elevation map (.tif) says that a mesh of the terrain can be
/// inserted instead, not to export STEP from the program that made it.
#[test]
fn a_tiff_points_at_a_mesh_of_the_terrain() {
    let dir = std::env::temp_dir().join(format!("solidcraft-open-tiff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["hill.tif", "hill.TIFF"] {
        let file = dir.join(name);
        std::fs::write(&file, b"II*\0\x08\0\0\0\0\0").unwrap();
        for command in ["doc.open", "file.insert_step"] {
            let error = Session::default().execute(command, &json!({"path": file.to_string_lossy()})).unwrap_err().to_string();
            assert!(error.contains(name) && error.contains("GeoTIFF") && error.contains("Insert Mesh"), "{command}: {error}");
            assert!(!error.contains("export STEP"), "{command}: {error}");
        }
    }
    let error = Session::default().execute("doc.open", &json!({"path": dir.join("gone.tif").to_string_lossy()})).unwrap_err().to_string();
    assert!(error.contains("file not found"), "{error}");
    // Outside the folders the caller may use, the scope's refusal stands.
    let refused = solidcraft_io::vfs::scoped(Some(Default::default()), || {
        Session::default().execute("doc.open", &json!({"path": dir.join("hill.tif").to_string_lossy()})).unwrap_err().to_string()
    });
    assert!(refused.contains("outside the folders this agent may use") && !refused.contains("GeoTIFF"), "{refused}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #34300: opening the material library an OBJ export writes beside the mesh says what it is and
/// that the `.obj` is the file to open, naming the one beside it, not to export STEP elsewhere.
#[test]
fn open_points_a_material_library_at_its_obj() {
    let dir = std::env::temp_dir().join(format!("solidcraft-open-mtl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mtl = dir.join("plane.MTL");
    std::fs::write(&mtl, b"# material library\nnewmtl Body1\nKd 0.8 0.2 0.2\n").unwrap();
    let open = || {
        let error = Session::default().execute("doc.open", &json!({"path": mtl.to_string_lossy()})).unwrap_err().to_string();
        assert!(error.contains("material library") && error.contains("OBJ model"), "{error}");
        assert!(!error.contains("export STEP") && !error.contains("importer plugin"), "{error}");
        error
    };
    let error = open();
    assert!(error.contains("Open the .obj file it goes with instead"), "{error}");
    // A folder named like the model is not it.
    let folder = dir.join("plane.obj");
    std::fs::create_dir_all(&folder).unwrap();
    let error = open();
    assert!(error.contains("Open the .obj file it goes with instead"), "{error}");
    // Past such a folder, the model under the other case is found (where the file system tells
    // the two names apart).
    let upper = dir.join("plane.OBJ");
    if !upper.exists() {
        std::fs::write(&upper, b"mtllib plane.MTL\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        let error = open();
        assert!(error.contains("Open plane.OBJ beside it instead"), "{error}");
        std::fs::remove_file(&upper).unwrap();
    }
    std::fs::remove_dir_all(&folder).unwrap();
    let obj = dir.join("plane.obj");
    std::fs::write(&obj, b"mtllib plane.MTL\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let error = open();
    assert!(error.contains("Open plane.obj beside it instead"), "{error}");
    // Outside the folders the caller may use, the scope's refusal stands and nothing is said of
    // what lies beside it.
    let refused = solidcraft_io::vfs::scoped(Some(Default::default()), || {
        Session::default().execute("doc.open", &json!({"path": mtl.to_string_lossy()})).unwrap_err().to_string()
    });
    assert!(refused.contains("outside the folders this agent may use") && refused.contains("--allow-path"), "{refused}");
    assert!(!refused.contains("plane.obj") && !refused.contains("material library"), "{refused}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Opening a drawing template (a double-click in Finder opens `.scdwgt` with SolidCraft) says it
/// is a template and how to use it, not to export STEP or to rename it to a drawing.
#[test]
fn open_names_a_drawing_template_and_says_how_to_use_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-open-template-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let template = dir.join("company.SCDWGT");
    let mut maker = Session::default();
    maker.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
    maker.execute("drawing.create", &json!({})).unwrap();
    let written = maker.execute("drawing.template.save", &json!({"path": template.to_string_lossy()})).unwrap();
    let error = Session::default().execute("doc.open", &json!({"path": written["path"]})).unwrap_err().to_string();
    assert!(error.contains("drawing template, not a design") && error.contains("Apply Drawing Template"), "{error}");
    assert!(!error.contains("export STEP") && !error.contains("importer plugin") && !error.contains(".scdwg name"), "{error}");
    // Outside the folders the caller may use, the scope's refusal stands.
    let refused = solidcraft_io::vfs::scoped(Some(Default::default()), || {
        Session::default().execute("doc.open", &json!({"path": written["path"]})).unwrap_err().to_string()
    });
    assert!(refused.contains("--allow-path") && !refused.contains("drawing template"), "{refused}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #18465: a file of another CAD program (a zip as a `.f3d`, text as a `.x_t`) is not a design;
/// Open says it does not open that kind of file, not what the design reader made of it. A design
/// under its own extension keeps the reader's words, and a design under an odd name still opens.
#[test]
fn open_names_an_unsupported_file_instead_of_the_design_readers_complaint() {
    let dir = std::env::temp_dir().join(format!("solidcraft-open-unsupported-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    };
    let mut s = Session::default();
    for (name, bytes) in [("part.f3d", &b"PK\x03\x04not a design"[..]), ("part.x_t", b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ\n"), ("part.xyz123", b"{")] {
        let error = s.execute("doc.open", &json!({"path": write(name, bytes)})).unwrap_err().to_string();
        let ext = name.rsplit('.').next().unwrap();
        assert!(error.contains(&format!("can't open .{ext} files")), "{error}");
        assert!(error.contains("export STEP") && error.contains("importer plugin") && error.contains("Preferences › Plugins"), "{error}");
    }
    // #33751: of a file that is no design at all, the message ends at the advice, without what the
    // design reader's first check (of embedded HDR images) made of it.
    let html = &b"<!DOCTYPE html><html><body>x</body></html>"[..];
    for (name, bytes) in [
        ("page.html", html),
        ("bom.html", b"\xef\xbb\xbf<html></html>"),
        ("note.rtf", b"{\\rtf1 x}"),
        ("empty.dat", b""),
        ("binary.dat", b"\xff\xfe\x00\x01"),
    ] {
        let error = s.execute("doc.open", &json!({"path": write(name, bytes)})).unwrap_err().to_string();
        assert!(error.contains("can't open .") && error.ends_with("(Preferences › Plugins)"), "{name}: {error}");
    }
    // A damaged design under another name still says what is wrong with it, and a DWG what to do.
    let cut = s.execute("doc.open", &json!({"path": write("cut.bak", b"{\"format\": \"solidcraft/1\", ")})).unwrap_err().to_string();
    assert!(cut.contains("can't open .bak files") && cut.contains("EOF while parsing"), "{cut}");
    let dwg = s.execute("doc.open", &json!({"path": write("plan.bak2", b"AC1032\0\0\0\0")})).unwrap_err().to_string();
    assert!(dwg.contains("this is a DWG file"), "{dwg}");
    let broken = s.execute("doc.open", &json!({"path": write("broken.sc", b"PK\x03\x04not a design")})).unwrap_err().to_string();
    assert!(!broken.contains("can't open"), "{broken}");
    for missing_native in ["missing.scprt", "missing.scasm", "missing.scdwg"] {
        let err = s.execute("doc.open", &json!({"path": dir.join(missing_native).to_string_lossy()})).unwrap_err().to_string();
        assert!(!err.contains("can't open") && !err.contains("Preferences › Plugins"), "{missing_native}: {err}");
    }
    // A design that was copied under another name opens as it did.
    let mut saved = Session::default();
    let design = dir.join("design.sc");
    saved.execute("file.save_as", &json!({"path": design.to_string_lossy()})).unwrap();
    let copy = dir.join("design.sc.bak");
    std::fs::copy(&design, &copy).unwrap();
    assert!(s.execute("doc.open", &json!({"path": copy.to_string_lossy()})).is_ok());
    // #28160: a path with no file at it is not found, with or without an extension SolidCraft
    // knows; it is not a kind of file to export from another program.
    for name in ["gone", "gone.f3d", "gone.sc"] {
        let missing = dir.join(name).to_string_lossy().into_owned();
        let error = s.execute("doc.open", &json!({"path": missing})).unwrap_err().to_string();
        assert_eq!(error, format!("{missing}: file not found"));
    }
    // Outside the folders the caller may use, nothing is said of whether the file is there.
    let outside = dir.join("gone-too").to_string_lossy().into_owned();
    let refused = solidcraft_io::vfs::scoped(Some(Default::default()), || {
        Session::default().execute("doc.open", &json!({"path": outside})).unwrap_err().to_string()
    });
    assert!(!refused.contains("file not found"), "{refused}");
    // Inside them, a folder that is not there is named, with or without a design's extension.
    for name in ["gone.sc", "gone.f3d"] {
        let deep = dir.join("no-folder").join(name).to_string_lossy().into_owned();
        let scope = solidcraft_io::vfs::PathScope::new([dir.clone()]);
        let error =
            solidcraft_io::vfs::scoped(Some(scope), || Session::default().execute("doc.open", &json!({"path": deep})).unwrap_err().to_string());
        assert!(error.contains("its folder does not exist") && !error.contains("export STEP"), "{error}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// The imported 10 x 20 x 30 mm mesh box with the solid `Block` beside it, x 20..40, and a
/// rectangle from `p0` to `p1` sketched at z = 20, to cut 15 mm down (to z = 5).
fn mesh_beside_block(p0: [f64; 2], p1: [f64; 2]) -> Session {
    let mut s = imported_box();
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 20, "width": 20, "height": 10, "operation": "new_body", "body_name": "Block"}));
    cut_sketch(&mut s, p0, p1);
    s
}

fn cut_sketch(s: &mut Session, p0: [f64; 2], p1: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Cut"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    run(s, "sketch.finish", json!({}));
}

fn body_volume(s: &mut Session, name: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// A cut that names no body skips a mesh body in its path and cuts the solids (#615).
#[test]
fn automatic_cut_over_a_solid_and_a_mesh_cuts_the_solid_and_keeps_the_mesh() {
    let mut s = mesh_beside_block([5.0, 5.0], [30.0, 15.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"}));
    assert!(rel(body_volume(&mut s, "Block"), 4000.0 - 10.0 * 10.0 * 5.0) < 1e-6);
    assert!(rel(body_volume(&mut s, "Mesh"), 6000.0) < 1e-6);
    assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
}

#[test]
fn automatic_cut_with_a_hidden_solid_skips_the_visible_mesh() {
    let mut s = mesh_beside_block([5.0, 5.0], [30.0, 15.0]);
    run(&mut s, "solid.box", json!({"corner": [12, 5, 0], "length": 5, "width": 5, "height": 10, "body_name": "Hidden"}));
    run(&mut s, "browser.visibility", json!({"items": ["Hidden"], "visible": false}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"}));
    assert_eq!(s.doc.features.last().unwrap().participants, ["Block"]);
    assert!(rel(body_volume(&mut s, "Block"), 4000.0 - 10.0 * 10.0 * 5.0) < 1e-6);
    assert!(rel(body_volume(&mut s, "Mesh"), 6000.0) < 1e-6);
    assert!(rel(body_volume(&mut s, "Hidden"), 250.0) < 1e-6);
}

/// A mesh body elsewhere in the design does not stop a cut that never meets it (#615).
#[test]
fn automatic_cut_clear_of_a_mesh_cuts_the_solid() {
    let mut s = mesh_beside_block([25.0, 5.0], [35.0, 15.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"}));
    assert!(rel(body_volume(&mut s, "Block"), 4000.0 - 10.0 * 10.0 * 5.0) < 1e-6);
    assert!(rel(body_volume(&mut s, "Mesh"), 6000.0) < 1e-6);
}

/// With only a mesh body to cut, the cut is refused with the way out: Convert Mesh (#615).
#[test]
fn automatic_cut_of_only_a_mesh_is_refused_naming_convert_mesh() {
    let mut s = imported_box();
    cut_sketch(&mut s, [2.0, 2.0], [8.0, 8.0]);
    let before = s.doc.to_json();
    let error = s.execute("solid.extrude", &json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"})).unwrap_err().to_string();
    assert!(error.contains("Convert Mesh"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert!(s.model.state().body("Mesh").unwrap().body.is_mesh());
}

#[test]
fn automatic_cut_names_convert_mesh_when_the_only_solid_is_hidden() {
    let mut s = mesh_beside_block([5.0, 5.0], [30.0, 15.0]);
    run(&mut s, "browser.visibility", json!({"items": ["Block"], "visible": false}));
    let error = s.execute("solid.extrude", &json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"})).unwrap_err().to_string();
    assert!(error.contains("Mesh is a mesh body") && error.contains("Convert Mesh"), "{error}");
}

/// #33717: a cut that names no body cuts sheet metal and leaves the mesh body beside it alone,
/// shown or hidden. The sheet is 20 x 20 x 2.5 mm (1000 mm³) from x = 20; a cut over x 5..30,
/// y 5..15 meets the mesh and takes 10 x 10 x 2.5 = 250 mm³ of the sheet, and a 4 mm hole takes
/// π 2² x 2.5 = 10π. A cut that names the mesh too is still refused.
#[test]
fn automatic_cut_of_sheet_metal_keeps_the_mesh_beside_it() {
    for hidden in [false, true] {
        for hole in [false, true] {
            let mut s = imported_box();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [40, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
            assert!(rel(body_volume(&mut s, "Plate"), 1000.0) < 1e-6);
            cut_sketch(&mut s, [5.0, 5.0], [30.0, 15.0]);
            if hidden {
                run(&mut s, "browser.visibility", json!({"items": ["Mesh"], "visible": false}));
            }
            let before = s.doc.to_json();
            let mut cut = json!({"sketch": "Cut", "distance": "-25 mm", "operation": "cut", "targets": ["Plate", "Mesh"]});
            let error = s.execute("solid.extrude", &cut).unwrap_err().to_string();
            assert!(error.contains("Mesh is a mesh body") && error.contains("Convert Mesh"), "{error}");
            assert_eq!(s.doc.to_json(), before);
            let left = if hole {
                run(&mut s, "solid.hole", json!({"diameter": 4, "depth": 10, "position": [30, 10, 2.5], "direction": [0, 0, -1]}));
                1000.0 - 10.0 * PI
            } else {
                cut["targets"] = json!([]);
                cut["all_bodies_touched"] = json!(true);
                run(&mut s, "solid.extrude", cut);
                750.0
            };
            assert!(rel(body_volume(&mut s, "Plate"), left) < 1e-6, "hidden {hidden}, hole {hole}: {}", body_volume(&mut s, "Plate"));
            assert!(rel(body_volume(&mut s, "Mesh"), 6000.0) < 1e-6);
        }
    }
}

/// #33717: an imported mesh is a component of its own. With that component active, a cut that
/// names no body cuts the solid of the root, which it meets, and leaves the mesh alone, shown or
/// hidden: 10 x 10 x 5 = 500 mm³ of the 4000 mm³ block for the sketched cut, 20 x 20 x 3 = 1200
/// for the cut from its top face, π 2² x 10 = 40π for the hole through it. With no solid in the
/// design the cut is refused, naming Convert Mesh.
#[test]
fn automatic_cut_from_the_components_own_mesh_cuts_the_solid_beside_it() {
    let cuts = [
        ("solid.extrude", json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut", "all_bodies_touched": true}), 3500.0),
        ("solid.extrude", json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"}), 3500.0),
        ("solid.extrude", json!({"face": [30, 10, 10], "face_body": "Block", "distance": -3, "operation": "cut"}), 2800.0),
        ("solid.extrude", json!({"faces": [[30, 10, 10]], "face_body": "Block", "distance": -3, "operation": "auto"}), 2800.0),
        ("solid.hole", json!({"diameter": 4, "depth": 15, "position": [30, 10, 10], "direction": [0, 0, -1]}), 4000.0 - 40.0 * PI),
    ];
    for hidden in [false, true] {
        for (command, params, left) in &cuts {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
            let (mesh, component) = insert_box_mesh(&mut s, "active");
            run(&mut s, "component.activate", json!({"component": component}));
            cut_sketch(&mut s, [5.0, 5.0], [30.0, 15.0]);
            if hidden {
                run(&mut s, "browser.visibility", json!({"items": [mesh], "visible": false}));
            }
            run(&mut s, command, params.clone());
            let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
            for s in [&mut s, &mut reopened] {
                let volume = body_volume(s, "Block");
                assert!(rel(volume, *left) < 1e-6, "hidden {hidden}, {params}: {volume}");
                assert!(rel(body_volume(s, &mesh), 6000.0) < 1e-6);
                assert!(s.model.state().body(&mesh).unwrap().body.is_mesh());
            }
        }
    }
    let mut s = Session::default();
    let (_, component) = insert_box_mesh(&mut s, "alone");
    run(&mut s, "component.activate", json!({"component": component}));
    cut_sketch(&mut s, [2.0, 2.0], [8.0, 8.0]);
    let error = s.execute("solid.extrude", &json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"})).unwrap_err().to_string();
    assert!(error.contains("is a mesh body, and a cut needs a solid: use Convert Mesh"), "{error}");
}

/// #33717: with another body hidden, a hole keeps the shown bodies as its participants: the solid,
/// not the mesh body shown beside it. Through the 10 mm block it takes π 2² x 10 = 40π.
#[test]
fn a_hole_with_a_hidden_solid_skips_the_visible_mesh() {
    let mut s = mesh_beside_block([5.0, 5.0], [30.0, 15.0]);
    run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 10, "operation": "new", "body_name": "Hidden"}));
    run(&mut s, "browser.visibility", json!({"items": ["Hidden"], "visible": false}));
    run(&mut s, "solid.hole", json!({"diameter": 4, "depth": 15, "position": [30, 10, 10]}));
    assert_eq!(s.doc.features.last().unwrap().participants, ["Block"]);
    assert!(rel(body_volume(&mut s, "Block"), 4000.0 - 40.0 * PI) < 1e-6);
    assert!(rel(body_volume(&mut s, "Mesh"), 6000.0) < 1e-6);
}

/// A cut that names no body and meets only a mesh leaves it alone when there is a solid elsewhere:
/// its warning says why nothing was removed. One clear of the mesh says nothing of it.
#[test]
fn automatic_cut_that_meets_only_the_mesh_says_it_needs_a_solid() {
    for (p0, p1, meets) in [([2.0, 2.0], [8.0, 8.0], true), ([60.0, 2.0], [68.0, 8.0], false)] {
        let mut s = mesh_beside_block(p0, p1);
        let reply = run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"}));
        let warning = reply["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("the cut removes no material"), "{reply}");
        assert_eq!(warning.contains("Mesh is a mesh body, and a cut needs a solid: use Convert Mesh"), meets, "{reply}");
    }
    // A cut made in an empty component takes every body, so the mesh of another component counts.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    let (mesh, _) = insert_box_mesh(&mut s, "elsewhere");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Empty"}));
    cut_sketch(&mut s, [2.0, 2.0], [8.0, 8.0]);
    let reply = run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut"}));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains(&format!("comes near a mesh, which it leaves alone: {mesh} is a mesh body")), "{reply}");
}

/// A cut that names a mesh body is refused with the way out: Convert Mesh (#615).
#[test]
fn cut_naming_a_mesh_is_refused_naming_convert_mesh() {
    let mut s = mesh_beside_block([5.0, 5.0], [30.0, 15.0]);
    let before = s.doc.to_json();
    let error = s
        .execute("solid.extrude", &json!({"sketch": "Cut", "distance": "-15 mm", "operation": "cut", "targets": ["Block", "Mesh"]}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("Convert Mesh"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// A 10 mm block whose top carries a needle: the facet A B M, with M 0.0003 µm off the middle
/// of the 10 mm side A-B. Flat with the top, the needle joined the facet A M X1, which shares only
/// half of A-B, and the face's outline ran A to B and back B to M along one line (#18259). Level,
/// conversion refused the block ("Bad Loop Orient"); tilted, it converted and the first cut was
/// refused ("Face has partially Coincident Edges"). The needle is now a sliver like a facet of no
/// area: welding drops it and splits the front facet at M.
fn needle_block(positions: Vec<f64>) -> Session {
    let triangles =
        vec![0, 1, 2, 0, 2, 3, 2, 1, 4, 2, 4, 3, 1, 0, 5, 1, 5, 6, 4, 1, 6, 4, 6, 8, 3, 4, 8, 3, 8, 7, 0, 3, 7, 0, 7, 5, 5, 7, 8, 5, 8, 6];
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "needle-block.obj".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: positions.into(),
                triangles: triangles.into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    Session::new(doc)
}

#[test]
fn a_needle_flat_with_its_neighbour_converts_to_a_solid_that_takes_a_hole() {
    // Corners A B M X1 X2 on top (X2 2 mm lower), then the four bottom corners under A B X1 X2.
    let level = vec![0., 0., 10., 10., 0., 10., 5., 3e-7, 10., 0., 10., 10., 10., 10., 8., 0., 0., 0., 10., 0., 0., 0., 10., 0., 10., 10., 0.];
    // The same block turned 17 degrees about (1, 2, 3) and moved, written out in full: the defect
    // depends on the last bits of the coordinates.
    let tilted = vec![
        105.59993716387852,
        127.40499208254448,
        15.34394555701084,
        115.19419561210671,
        129.81160260686767,
        13.874785724719311,
        110.3970663195396,
        128.6082976353428,
        14.609365669924923,
        103.31817019394664,
        137.09288319656616,
        16.312607137640345,
        112.58114360939912,
        139.61831990438046,
        12.874658193946646,
        103.943512,
        127.999123,
        5.5,
        113.53777044822819,
        130.4057335243232,
        4.030840167708471,
        101.66174503006812,
        137.68701411402168,
        6.468661580629504,
        111.25600347829631,
        140.0936246383449,
        4.999501748337973,
    ];
    // A point on the top facet A M X1: (1.5, 3, 10) in the block's own frame.
    for (name, positions, hole) in [("level", level, [1.5, 3., 10.]), ("tilted", tilted, [106.35454584, 130.672350995, 15.414170056])] {
        let mut s = needle_block(positions);
        run(&mut s, "mesh.convert", json!({"body": "Mesh", "repair": false}));
        {
            let state = s.model.state();
            let solid = &state.body("Mesh").unwrap().body;
            assert!(!solid.is_mesh(), "{name}");
            assert!(solid.validity().is_empty(), "{name}: {:?}", solid.validity());
        }
        // The top is 25 mm² at 10 mm and 75 mm² sloping from 10 to 8 mm with mean height 28/3:
        // 250 + 700 = 950 mm³. The needle (1.5e-6 mm²) and splitting the front facet at M
        // (at most the weld distance, 1.8e-6 mm, over 50 mm²) move it by less than 1e-4 mm³.
        let before = volume(&mut s);
        assert!((before - 950.).abs() < 1e-4, "{name}: {before}");
        run(&mut s, "solid.hole", json!({"position": hole, "diameter": "1 mm", "depth": "2 mm", "targets": ["Mesh"]}));
        let removed = before - volume(&mut s);
        let drilled = std::f64::consts::PI * 0.25 * 2.;
        assert!((removed - drilled).abs() < 1e-6, "{name}: removed {removed}, a 1 x 2 mm hole is {drilled}");
    }
}

/// #31200: a Hole placed on a mesh body names it and Convert Mesh, rather than ask for a
/// `direction` that does not help.
#[test]
fn a_hole_on_a_mesh_body_is_refused_naming_convert_mesh() {
    let mut s = imported_box();
    let error = s.execute("solid.hole", &json!({"diameter": "4 mm", "depth": "5 mm", "position": [5, 10, 30]})).unwrap_err().to_string();
    assert!(error.contains("`Mesh` is a mesh body") && error.contains("Convert Mesh"), "{error}");
}

/// A mesh body's one facet is the whole mesh, so Extrude and Revolve on a flat side of it blamed a
/// curved face and pointed at Offset Face, which refuses a mesh body too. They name the mesh body
/// and Convert Mesh.
#[test]
fn extrude_and_revolve_on_a_mesh_face_are_refused_naming_convert_mesh() {
    let mut s = imported_box();
    let before = s.doc.to_json();
    for (command, params) in [
        ("solid.extrude", json!({"face": [5, 10, 30], "distance": 3})),
        ("solid.extrude", json!({"face": [5, 10, 30], "face_body": "Mesh", "distance": 3, "operation": "new"})),
        ("solid.extrude", json!({"faces": [[5, 10, 30]], "distance": 3})),
        ("solid.revolve", json!({"face": [5, 10, 30], "axis": "X"})),
    ] {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(
            error.contains("`Mesh` is a mesh body, which has no faces; use Convert Mesh to make it a solid first"),
            "{command} {params}: {error}"
        );
        assert_eq!(s.doc.to_json(), before, "{command} {params}");
    }
}

/// #33734: Transform Face on a mesh body names it and Convert Mesh, with the body given or not,
/// rather than blame the picked point. A pick that misses a solid's faces still says so.
#[test]
fn transform_face_on_a_mesh_body_is_refused_naming_convert_mesh() {
    let mut s = imported_box();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new", "body_name": "Block"}));
    let before = s.doc.to_json();
    let mut refusal = |params: Value| s.execute("solid.transform_face", &params).unwrap_err().to_string();
    for params in [json!({"body": "Mesh", "face": [5, 10, 30], "translate": [0, 0, 5]}), json!({"face": [5, 10, 30], "translate": [0, 0, 5]})] {
        let error = refusal(params);
        assert!(error.contains("`Mesh` is a mesh body, which has no faces; use Convert Mesh to make it a solid first"), "{error}");
    }
    let error = refusal(json!({"body": "Block", "face": [5, 10, 30], "translate": [0, 0, 5]}));
    assert!(error.contains("the picked point is not on a face of `Block`"), "{error}");
    let error = refusal(json!({"face": [200, 0, 0], "translate": [0, 0, 5]}));
    assert!(error.contains("the picked point is not on a body face"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// Two frusta on one axis as a closed mesh of 36 sides: radius 7 at z = 0, 8.5 at z = 2 and 10 at z = 10.
fn two_cones() -> Session {
    let (n, rings) = (36u32, [(0.0, 7.0), (2.0, 8.5), (10.0, 10.0)]);
    let mut positions = Vec::new();
    for (z, r) in rings {
        for i in 0..n {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
            positions.extend([r * cos, r * sin, z]);
        }
    }
    positions.extend([0.0, 0.0, 0.0, 0.0, 0.0, 10.0]);
    let (bottom, top) = (3 * n, 3 * n + 1);
    let mut triangles = Vec::new();
    for i in 0..n {
        let k = (i + 1) % n;
        for band in [0, n] {
            let (a, b) = (band, band + n);
            triangles.extend([a + i, a + k, b + k, a + i, b + k, b + i]);
        }
        triangles.extend([bottom, k, i, top, 2 * n + i, 2 * n + k]);
    }
    let mesh = MeshData {
        name: "Mesh".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = Document::default();
    doc.add_feature(FeatureKind::MeshImport { file: "two-cones.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    Session::new(doc)
}

/// The exact volume of [`two_cones`]: each frustum is `π h (R² + R r + r²) / 3`.
fn two_cones_volume() -> f64 {
    let frustum = |h: f64, r: f64, big: f64| PI * h * (big * big + big * r + r * r) / 3.0;
    frustum(2.0, 7.0, 8.5) + frustum(8.0, 8.5, 10.0)
}

/// #35873: the vertices of each band lie on a sphere as well as on its cone, and Reconstruct took
/// both bands as spheres, a solid that failed the check.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_takes_stacked_frusta_as_cones() {
    let mut s = two_cones();
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
    assert_no_errors(&s);
    {
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        let faces = &measurement.merged.face_types;
        assert_eq!((faces.get("plane"), faces.get("cone"), faces.values().sum::<usize>()), (Some(&2), Some(&2), 4), "{faces:?}");
    }
    let got = volume(&mut s);
    assert!((got - two_cones_volume()).abs() < 0.05, "{got} against {}", two_cones_volume());
}

/// `mesh-convert-two-cones-0.63.0.sc`, saved by SolidCraft 0.63.0, holds the same mesh converted
/// with Reconstruct: its two bands are spheres, which bulge to 2817.75 mm³. Opened, it is shown
/// as saved, and the rebuild says it came out differently (the exchange family's pending result
/// version, `exchange-reconstruct-ruled-bands.txt`).
#[cfg(feature = "mesh-convert")]
#[test]
fn two_cones_saved_as_spheres_by_0_63_0_are_rebuilt_as_cones() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mesh-convert-two-cones-0.63.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = 2_817.746_754;
    let got = volume(&mut opened);
    assert!((got - saved).abs() < 1e-3, "shown as 0.63.0 saved it: {got}");
    let said = opened.settle_recheck(true);
    let line = said.iter().find(|line| line.starts_with("ab came out differently")).unwrap_or_else(|| panic!("{said:?}"));
    if line.contains("Undo shows the rebuilt one") {
        run(&mut opened, "edit.undo", json!({}));
    }
    let got = volume(&mut opened);
    assert!((got - two_cones_volume()).abs() < 0.05, "rebuilt: {got} against {}", two_cones_volume());
}

/// #38379: three cones on one axis, meshed 72 round, came back with the upper two bands as one torus through their
/// three circles, 4360.04 mm³ and no warning.
///
/// Each frustum is `π h (R² + R r + r²) / 3`: 520.25, 586.51, and 2953.46, together 4060.22 mm³.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_takes_unevenly_turning_frusta_as_cones() {
    let n = 72u32;
    let rings: [(f64, f64); 4] = [(0.0, 7.557_565), (3.147_357, 6.945_479), (5.792_896, 9.775_9), (13.546_573, 12.202_003)];
    let mut positions = Vec::new();
    for (z, r) in rings {
        for i in 0..n {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
            positions.extend([r * cos, r * sin, z]);
        }
    }
    positions.extend([0.0, 0.0, 0.0, 0.0, 0.0, 13.546_573]);
    let (bottom, top) = (4 * n, 4 * n + 1);
    let mut triangles = Vec::new();
    for i in 0..n {
        let k = (i + 1) % n;
        for band in [0, n, 2 * n] {
            let (a, b) = (band, band + n);
            triangles.extend([a + i, a + k, b + k, a + i, b + k, b + i]);
        }
        triangles.extend([bottom, k, i, top, 3 * n + i, 3 * n + k]);
    }
    let mesh = MeshData {
        name: "Mesh".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = Document::default();
    doc.add_feature(FeatureKind::MeshImport { file: "three-cones.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    let mut s = Session::new(doc);
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
    assert_no_errors(&s);
    {
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        let faces = &measurement.merged.face_types;
        assert_eq!((faces.get("plane"), faces.get("cone"), faces.values().sum::<usize>()), (Some(&2), Some(&3), 5), "{faces:?}");
    }
    let frustum = |h: f64, r: f64, big: f64| PI * h * (big * big + big * r + r * r) / 3.0;
    let exact: f64 = rings.windows(2).map(|w| frustum(w[1].0 - w[0].0, w[0].1, w[1].1)).sum();
    assert!((exact - 4_060.22).abs() < 0.01, "{exact}");
    let got = volume(&mut s);
    assert!((got - exact).abs() < 0.05, "{got} against {exact}");
    // the upper two bands' corners are on one torus too, and the conversion says so
    let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    assert!(notes.len() == 1 && notes[0].contains("in 1 place(s) could also be one round face"), "{notes:?}");
}

/// A ball cut by two planes, 24 steps round, rings at latitudes 45°, 60° and 65.4°: its rows turn 15° and 5.4°, uneven
/// only because the upper plane cuts the last one short, so it stays a sphere.
///
/// Between heights `R s1` and `R s2` (`s` the sine of the latitude) a ball holds `π R³ ((s2 - s1) - (s2³ - s1³) / 3)`:
/// with `R` 14.71, `s1` 0.707107 and `s2` 0.909236, 694.20 mm³.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_a_ball_with_a_short_last_row() {
    let n = 24u32;
    let radius = 14.71;
    let latitudes: [f64; 3] = [45.0, 60.0, 65.4];
    let mut positions = Vec::new();
    for latitude in latitudes {
        let (up, out) = latitude.to_radians().det_sin_cos();
        for i in 0..n {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
            positions.extend([radius * out * cos, radius * out * sin, radius * up]);
        }
    }
    let [s1, s2] = [latitudes[0], latitudes[2]].map(|latitude| latitude.to_radians().det_sin_cos().0);
    positions.extend([0.0, 0.0, radius * s1, 0.0, 0.0, radius * s2]);
    let (bottom, top) = (3 * n, 3 * n + 1);
    let mut triangles = Vec::new();
    for i in 0..n {
        let k = (i + 1) % n;
        for band in [0, n] {
            let (a, b) = (band, band + n);
            triangles.extend([a + i, a + k, b + k, a + i, b + k, b + i]);
        }
        triangles.extend([bottom, k, i, top, 2 * n + i, 2 * n + k]);
    }
    let mesh = MeshData {
        name: "Mesh".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = Document::default();
    doc.add_feature(FeatureKind::MeshImport { file: "cut-ball.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    let mut s = Session::new(doc);
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
    assert_no_errors(&s);
    {
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        let faces = &measurement.merged.face_types;
        assert_eq!((faces.get("plane"), faces.get("sphere"), faces.values().sum::<usize>()), (Some(&2), Some(&1), 3), "{faces:?}");
    }
    let exact = PI * radius * radius * radius * ((s2 - s1) - (s2 * s2 * s2 - s1 * s1 * s1) / 3.0);
    assert!((exact - 694.20).abs() < 0.01, "{exact}");
    let got = volume(&mut s);
    assert!((got - exact).abs() < 0.05, "{got} against {exact}");
    let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    assert!(notes.is_empty(), "{notes:?}");
}

/// A cap of a ball of radius 10, 24 steps round, rings at latitudes 70.5° and 75° and the pole, on a flat face: the
/// fan at the pole turns 15°, no more than a step round, so it stays a sphere.
///
/// The cap above height `10 - h` holds `π h² (3 · 10 - h) / 3`: with `h` 0.5725, 10.100 mm³.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_a_ball_cap_closed_at_the_pole() {
    let n = 24u32;
    let rings: [(f64, f64); 2] = [(9.4275, 3.335), (9.6593, 2.5882)];
    let mut positions = Vec::new();
    for (z, r) in rings {
        for i in 0..n {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
            positions.extend([r * cos, r * sin, z]);
        }
    }
    positions.extend([0.0, 0.0, rings[0].0, 0.0, 0.0, 10.0]);
    let (bottom, pole) = (2 * n, 2 * n + 1);
    let mut triangles = Vec::new();
    for i in 0..n {
        let k = (i + 1) % n;
        triangles.extend([i, k, n + k, i, n + k, n + i]);
        triangles.extend([bottom, k, i, pole, n + i, n + k]);
    }
    let mesh = MeshData {
        name: "Mesh".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = Document::default();
    doc.add_feature(FeatureKind::MeshImport { file: "cap.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    let mut s = Session::new(doc);
    run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
    assert_no_errors(&s);
    {
        let state = s.model.state();
        let solid = &state.body("Mesh").unwrap().body;
        assert!(!solid.is_mesh());
        assert!(solid.validity().is_empty());
        let measurement = solidcraft_kernel::measure(solid).unwrap();
        let faces = &measurement.merged.face_types;
        assert_eq!((faces.get("plane"), faces.get("sphere"), faces.values().sum::<usize>()), (Some(&1), Some(&1), 2), "{faces:?}");
    }
    let h = 10.0 - rings[0].0;
    let exact = PI * h * h * (30.0 - h) / 3.0;
    assert!((exact - 10.100).abs() < 0.001, "{exact}");
    let got = volume(&mut s);
    assert!((got - exact).abs() < 0.01, "{got} against {exact}");
    let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    assert!(notes.is_empty(), "{notes:?}");
}

/// #38379: `reconstruct-three-cones-0.70.0.sc`, saved by SolidCraft 0.70.0, holds the issue's three cones meshed 72
/// round, inserted and converted with Reconstruct. 0.70.0 took the upper two bands as one curved face, not a cone each:
/// a solid of 4 faces and 4360.04 mm³, its saved volume. The design is shown so, then the recheck says it came out
/// differently, and Undo shows the cones.
///
/// Each frustum is `π h (R² + R r + r²) / 3`: 520.25, 586.51, and 2953.46, together 4060.22 mm³.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_stack_of_cones_0_70_0_converted_too_big_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reconstruct-three-cones-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - 4_360.04).abs() < 0.01, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("cones came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert_no_errors(&s);
    let frustum = |h: f64, r: f64, big: f64| PI * h * (big * big + big * r + r * r) / 3.0;
    let exact = frustum(3.147_357, 7.557_565, 6.945_479) + frustum(2.645_539, 6.945_479, 9.775_9) + frustum(7.753_677, 9.775_9, 12.202_003);
    assert!((exact - 4_060.22).abs() < 0.01, "{exact}");
    let got = volume(&mut s);
    assert!((got - exact).abs() < 0.05, "after Undo: {got} against {exact}");
}

/// #38777: `reconstruct-shaft-and-round-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`): the STL of
/// the shaft of `reconstruct_reads_a_shaft_and_the_round_at_its_end_as_two_faces` with its round in two rows, converted
/// with Reconstruct. 0.73.0 read the shaft and the first row as one ring, 20730.48 mm³ in 3 faces. The design is shown
/// so, then the recheck says it came out differently, and Undo shows the shaft and its round, 20144.72 mm³ in 4 faces.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_shaft_with_a_round_0_73_0_converted_too_big_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reconstruct-shaft-and-round-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let faces = |s: &Session| s.model.state().body("shaft").unwrap().body.face_count();
    let saved = volume(&mut s);
    assert!((saved - 20_730.48).abs() < 0.01, "shown as saved: {saved}");
    assert_eq!(faces(&s), 3, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("shaft came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert_no_errors(&s);
    let exact = PI * 400.0 * 10.0 + quarter_round(13.0, 7.0);
    let got = volume(&mut s);
    assert!((got - exact).abs() < 0.5, "after Undo: {got} against {exact}");
    assert_eq!(faces(&s), 4, "after Undo");
}

/// The facets of rows round z between `rings` (height, radius), `n` round, with a flat fan at each end; `upside_down`
/// the same turned over.
#[cfg(feature = "mesh-convert")]
fn turned_part(rings: &[(f64, f64)], n: u32, upside_down: bool) -> MeshData {
    let (bottom, top) = (rings[0].0, rings[rings.len() - 1].0);
    let height = |z: f64| if upside_down { bottom + top - z } else { z };
    let mut positions = Vec::new();
    for &(z, r) in rings {
        for i in 0..n {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
            positions.extend([r * cos, r * sin, height(z)]);
        }
    }
    positions.extend([0.0, 0.0, height(bottom), 0.0, 0.0, height(top)]);
    let last = (rings.len() as u32 - 1) * n;
    let (bottom, top) = (last + n, last + n + 1);
    let mut triangles = Vec::new();
    for i in 0..n {
        let k = (i + 1) % n;
        for a in (0..last).step_by(n as usize) {
            let b = a + n;
            triangles.extend([a + i, a + k, b + k, a + i, b + k, b + i]);
        }
        triangles.extend([bottom, k, i, top, last + i, last + k]);
    }
    if upside_down {
        // mirrored, each facet faces in until two of its corners change places
        for facet in triangles.as_chunks_mut::<3>().0 {
            facet.swap(1, 2);
        }
    }
    MeshData {
        name: "Mesh".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    }
}

/// Reconstruct at 0.05 mm makes one valid solid of `rings` 64 round, either way up, with one cylinder, two planes and
/// `rounds` tori (measured as "other" faces), without a message and within 0.5 mm³ of `exact`.
///
/// The tolerance alone would allow a surface 0.05 mm off, some 100 mm³ here. The bound is far less because the circles
/// of these meshes are on the true surfaces, to the 0.00005 mm their four decimals leave at most: over the side's 2400
/// mm² that is 0.12 mm³, and the rest is for the fit's own precision. The wrong readings are 200 mm³ off and more.
#[cfg(feature = "mesh-convert")]
fn assert_shaft_with_rounds(rings: &[(f64, f64)], rounds: usize, exact: f64) {
    for upside_down in [false, true] {
        let mesh = turned_part(rings, 64, upside_down);
        let mut doc = Document::default();
        doc.add_feature(FeatureKind::MeshImport { file: "shaft.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
        let mut s = Session::new(doc);
        run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
        assert_no_errors(&s);
        let case = format!("{rings:?}, upside down {upside_down}");
        {
            let state = s.model.state();
            let solid = &state.body("Mesh").unwrap().body;
            assert!(!solid.is_mesh(), "{case}");
            assert!(solid.validity().is_empty(), "{case}");
            let measurement = solidcraft_kernel::measure(solid).unwrap();
            let faces = &measurement.merged.face_types;
            assert_eq!((faces.get("cylinder"), faces.get("plane"), faces.get("other")), (Some(&1), Some(&2), Some(&rounds)), "{case}: {faces:?}");
            assert_eq!(faces.values().sum::<usize>(), 3 + rounds, "{case}: {faces:?}");
        }
        let got = volume(&mut s);
        assert!((got - exact).abs() < 0.5, "{case}: {got} against {exact}");
        let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
        assert!(notes.is_empty(), "{case}: {notes:?}");
    }
}

/// A quarter round of `minor` turned about z, its arc's centre `major` out, over the flat face it ends at:
/// `π ∫ (major + √(minor² - u²))² du` from 0 to `minor`, which is `π (major² minor + major π minor² / 2 + 2 minor³ / 3)`.
#[cfg(feature = "mesh-convert")]
fn quarter_round(major: f64, minor: f64) -> f64 {
    PI * (major * major * minor + major * PI * minor * minor / 2.0 + 2.0 * minor * minor * minor / 3.0)
}

/// A shaft with a rounded top edge in two rows of 45°, 64 steps round, and the same upside down. The shaft and the
/// first row are painted as one group, but the second row turns as far as the first about one centre, so they are the
/// round and not two cones on the shaft (18844.72 mm³ read so), nor the shaft and the first row one ring (19472.13).
///
/// The round's three circles (heights 10.1488, 15.185, 17.271; radii 19.4294, 17.3434, 12.3072) are at equal distances
/// from height 10.14895 and radius 12.30735: 7.12205, and 12.30735 + 7.12205 = 19.4294, so the round is tangent to the
/// shaft there, and 10.14895 + 7.12205 = 17.271, so it is to the end too. The shaft holds `π 19.4294² 10.14895` =
/// 12036.21 mm³ and the quarter round 7226.37: 19262.58.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_leaves_a_shaft_running_into_a_round_without_two_cones() {
    let rings: [(f64, f64); 4] = [(0.0, 19.4294), (10.1488, 19.4294), (15.185, 17.3434), (17.271, 12.3072)];
    let exact = PI * 19.4294 * 19.4294 * 10.14895 + quarter_round(12.30735, 7.12205);
    assert!((exact - 19_262.58).abs() < 0.01, "{exact}");
    assert_shaft_with_rounds(&rings, 1, exact);
}

/// A shaft of radius 8 with a round of 2 mm at its foot in two rows, but only 36 steps round: read as a shaft and a
/// round, the solid fails the kernel's check, which refused a mesh that converted before. It converts still, whichever
/// way it is read: a valid solid within 0.05 mm of the mesh's surfaces, as the tolerance asks.
///
/// The shaft holds `π 8² 30` = 6031.86 mm³ and the quarter round, its centre 6 out, `π (6² 2 + 6 π 2² / 2 + 2 2³ / 3)`
/// = 361.38: 6393.24. Its faces are 1980 mm² together (the side 1507.96, the ends 201.06 and 113.10, the round at most
/// 2 π 8 times its arc's length π, 157.91), so 0.05 mm over them is 99 mm³.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_converts_a_shaft_whose_round_the_check_refuses() {
    let rings = [(0.0, 6.0), (0.586, 7.414), (2.0, 8.0), (32.0, 8.0)];
    let exact = PI * 64.0 * 30.0 + quarter_round(6.0, 2.0);
    assert!((exact - 6_393.24).abs() < 0.01, "{exact}");
    for upside_down in [false, true] {
        let mut doc = Document::default();
        let meshes = vec![turned_part(&rings, 36, upside_down)];
        doc.add_feature(FeatureKind::MeshImport { file: "shaft.stl".into(), meshes }, Some("Imported mesh")).unwrap();
        let mut s = Session::new(doc);
        run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
        assert_no_errors(&s);
        {
            let state = s.model.state();
            let solid = &state.body("Mesh").unwrap().body;
            assert!(!solid.is_mesh() && solid.validity().is_empty(), "upside down {upside_down}: {:?}", solid.validity());
        }
        let got = volume(&mut s);
        assert!((got - exact).abs() < 99.0, "upside down {upside_down}: {got} against {exact}");
    }
}

/// #36008: the same shaft, whose first reading the check refuses, as a part of its own beside a block and as a hollow
/// in it. Each is read another way for itself, whichever way up it stands, and the block stays one of six flat faces
/// outside: a mesh of several parts converts wherever each of them does alone.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_reads_each_part_and_hollow_the_check_refuses_another_way() {
    let rings = [(0.0, 6.0), (0.586, 7.414), (2.0, 8.0), (32.0, 8.0)];
    let shaft = PI * 64.0 * 30.0 + quarter_round(6.0, 2.0);
    let block = solidcraft_kernel::box_solid(Vec3::new(-15., -15., -5.), Vec3::new(15., 15., 40.)).unwrap();
    let block = block.mesh(&solidcraft_kernel::MeshTolerance::chord(0.05)).unwrap();
    for upside_down in [false, true] {
        let turned = turned_part(&rings, 36, upside_down);
        let mut positions: Vec<f64> = block.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect();
        let mut triangles: Vec<u32> = block.triangles.iter().flatten().copied().collect();
        // the hollow faces the other way round; the shaft beside the block stands 50 mm along x
        for (hollow, along) in [(true, 0.0), (false, 50.0)] {
            let from = (positions.len() / 3) as u32;
            positions.extend(turned.positions.as_chunks::<3>().0.iter().flat_map(|&[x, y, z]| [x + along, y, z]));
            triangles.extend(
                turned.triangles.as_chunks::<3>().0.iter().flat_map(|&[a, b, c]| if hollow { [a, c, b] } else { [a, b, c] }).map(|i| i + from),
            );
        }
        let mut s = mesh_named("Mesh", positions, triangles);
        run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
        assert_no_errors(&s);
        assert_eq!(body_names(&s), ["Mesh", "Mesh (2)"], "upside down {upside_down}");
        for (body, exact) in s.model.state().bodies.iter().zip([30. * 30. * 45. - shaft, shaft]) {
            assert!(!body.body.is_mesh() && body.body.validity().is_empty(), "upside down {upside_down}: {:?}", body.body.validity());
            let m = solidcraft_kernel::measure(&body.body).unwrap();
            // 0.05 mm over the shaft's faces, as in the test above
            assert!((m.volume - exact).abs() < 99.0, "upside down {upside_down}, {}: {} against {exact}", body.name, m.volume);
        }
    }
}

/// #38777: a shaft of radius 20, straight for 10 mm, then a round of 7 mm in 2, 3 or 4 equal rows, 64 steps round. In
/// two rows the shaft and the first row came back as one ring and the second row and the flat end as another, 20730.48
/// mm³ in 3 faces and no message.
///
/// The shaft holds `π 20² 10` = 12566.37 mm³ and the quarter round, its centre 13 out, `π (13² 7 + 13 π 7² / 2 + 2 7³
/// / 3)` = 7578.35: 20144.72. Rounded alike at both ends, 27723.07.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_reads_a_shaft_and_the_round_at_its_end_as_two_faces() {
    let shaft = PI * 400.0 * 10.0;
    let round = quarter_round(13.0, 7.0);
    assert!((shaft + round - 20_144.72).abs() < 0.01, "{}", shaft + round);
    // the round's circles past the shaft: height above the shaft's end, and radius
    let rows = |n: u32| {
        (1..=n).map(move |i| {
            let (sin, cos) = (std::f64::consts::FRAC_PI_2 * f64::from(i) / f64::from(n)).det_sin_cos();
            (7.0 * sin, 13.0 + 7.0 * cos)
        })
    };
    for n in 2..=4 {
        let mut rings = vec![(0.0, 20.0), (10.0, 20.0)];
        rings.extend(rows(n).map(|(up, r)| (10.0 + up, r)));
        assert_shaft_with_rounds(&rings, 1, shaft + round);
    }
    let mut both: Vec<(f64, f64)> = rows(2).map(|(up, r)| (-up, r)).collect();
    both.reverse();
    both.extend([(0.0, 20.0), (10.0, 20.0)]);
    both.extend(rows(2).map(|(up, r)| (10.0 + up, r)));
    assert_shaft_with_rounds(&both, 2, shaft + 2.0 * round);
}

/// Two stacks of three cones whose lower two bands lie on one torus through their three circles as exactly as on
/// their cones. Read as that torus, they came out at 2461.92 and 3697.72 mm³ with nothing said; main refused both.
/// The first is meshed 72 round and its bands turn nearly alike on the torus, the second only 12 round.
///
/// Each frustum is `π h (R² + R r + r²) / 3`: 461.64, 673.88, and 1354.82, together 2490.34 mm³, and 939.73, 612.86,
/// and 2104.36, together 3656.95 mm³. The mesh's corners are on the cones exactly, so the cones through them are
/// those cones to rounding. The tolerance of 0.05 mm would allow far more, 0.05 mm over the bands' 800 mm² or so, but
/// 0.05 mm³ is still far under the 28 and 41 mm³ the torus is off.
///
/// The third, two cones and a cylinder, had its lowest band alone read as the sphere through its two circles: 12
/// round, the middles of the band's sides are 0.297 mm from the cone and 0.463 from the sphere. It came out at
/// 1461.67 mm³. Its frustums are 835.90, 531.49, and 47.23, together 1414.62 mm³. That band fits a ball's zone as
/// well, so the conversion says so.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_takes_two_bands_on_one_torus_as_cones() {
    let stacks: [(u32, [(f64, f64); 4], f64, usize); 3] = [
        (72, [(0.0, 4.192), (6.3562, 5.399), (11.726, 7.1988), (18.8552, 8.3424)], 2_490.342, 3),
        (12, [(0.0, 8.8231), (3.5838, 9.4453), (5.9055, 8.8848), (12.2072, 11.6722)], 3_656.951, 3),
        (12, [(0.0, 9.3788), (3.528, 7.9709), (10.0565, 1.5), (16.738, 1.5)], 1_414.62, 2),
    ];
    let frustum = |h: f64, r: f64, big: f64| PI * h * (big * big + big * r + r * r) / 3.0;
    for (n, rings, stated, cones) in stacks {
        let exact: f64 = rings.windows(2).map(|w| frustum(w[1].0 - w[0].0, w[0].1, w[1].1)).sum();
        assert!((exact - stated).abs() < 0.001, "{exact}");
        for upside_down in [false, true] {
            let height = |z: f64| if upside_down { rings[3].0 - z } else { z };
            let mut positions = Vec::new();
            for (z, r) in rings {
                for i in 0..n {
                    let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
                    positions.extend([r * cos, r * sin, height(z)]);
                }
            }
            positions.extend([0.0, 0.0, height(rings[0].0), 0.0, 0.0, height(rings[3].0)]);
            let (bottom, top) = (4 * n, 4 * n + 1);
            let mut triangles = Vec::new();
            for i in 0..n {
                let k = (i + 1) % n;
                for band in [0, n, 2 * n] {
                    let (a, b) = (band, band + n);
                    triangles.extend([a + i, a + k, b + k, a + i, b + k, b + i]);
                }
                triangles.extend([bottom, k, i, top, 3 * n + i, 3 * n + k]);
            }
            if upside_down {
                // mirrored, each facet faces in until two of its corners change places
                for facet in triangles.as_chunks_mut::<3>().0 {
                    facet.swap(1, 2);
                }
            }
            let mesh = MeshData {
                name: "Mesh".into(),
                positions: positions.into(),
                triangles: triangles.into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            };
            let mut doc = Document::default();
            doc.add_feature(FeatureKind::MeshImport { file: "three-cones.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
            let mut s = Session::new(doc);
            run(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "tolerance": "0.05 mm"}));
            assert_no_errors(&s);
            {
                let state = s.model.state();
                let solid = &state.body("Mesh").unwrap().body;
                assert!(!solid.is_mesh());
                assert!(solid.validity().is_empty());
                let measurement = solidcraft_kernel::measure(solid).unwrap();
                let faces = &measurement.merged.face_types;
                let found = (faces.get("plane"), faces.get("cone"), faces.values().sum::<usize>());
                assert_eq!(found, (Some(&2), Some(&cones), 5), "{n} round, upside down {upside_down}: {faces:?}");
            }
            let got = volume(&mut s);
            assert!((got - exact).abs() < 0.05, "{n} round, upside down {upside_down}: {got} against {exact}");
            // where the bands were first read as the torus that holds their corners too, the conversion says so; where
            // they were read as cones from the start, it has nothing to say
            let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
            assert!(notes.iter().all(|note| note.contains("in 1 place(s) could also be one round face")), "{notes:?}");
            assert!(cones == 3 || !notes.is_empty(), "{n} round, upside down {upside_down}: nothing said");
        }
    }
}

/// The volume between the circles of `rings` (height, radius): `π h (a² + a b + b²) / 3` for each pair.
#[cfg(feature = "mesh-convert")]
fn frusta(rings: &[(f64, f64)]) -> f64 {
    rings.windows(2).map(|w| PI * (w[1].0 - w[0].0) * (w[0].1 * w[0].1 + w[0].1 * w[1].1 + w[1].1 * w[1].1) / 3.0).sum()
}

/// `part` ([`turned_part`], `n` round) with its flat ends cut into triangles from one corner, not from their middle.
#[cfg(feature = "mesh-convert")]
fn ends_from_a_corner(mut part: MeshData, n: u32) -> MeshData {
    let middle = part.positions.len() as u32 / 3 - 2;
    let mut triangles: Vec<u32> = Vec::new();
    for facet in part.triangles.as_chunks::<3>().0 {
        match facet.iter().position(|&v| v >= middle) {
            None => triangles.extend(facet),
            Some(at) => {
                let (a, b) = (facet[(at + 1) % 3], facet[(at + 2) % 3]);
                let corner = a - a % n;
                if a != corner && b != corner {
                    triangles.extend([corner, a, b]);
                }
            }
        }
    }
    part.positions = part.positions[..3 * middle as usize].to_vec().into();
    part.triangles = triangles.into();
    part
}

/// A solid a mesh was converted to: its volume, its faces by their kind, and what the conversion says of it.
#[cfg(feature = "mesh-convert")]
type Converted = (f64, std::collections::BTreeMap<String, usize>, Vec<String>);

/// `rings` converted with Reconstruct at `tolerance`, either way up, is one valid solid. Its flat ends are cut into
/// triangles from the middle or `from_a_corner`.
#[cfg(feature = "mesh-convert")]
fn converted_and_told(rings: &[(f64, f64)], n: u32, tolerance: Option<&str>, from_a_corner: bool) -> [Converted; 2] {
    [false, true].map(|upside_down| {
        let mut doc = Document::default();
        let part = turned_part(rings, n, upside_down);
        let meshes = vec![if from_a_corner { ends_from_a_corner(part, n) } else { part }];
        doc.add_feature(FeatureKind::MeshImport { file: "part.stl".into(), meshes }, Some("Imported mesh")).unwrap();
        let mut s = Session::new(doc);
        let mut params = json!({"body": "Mesh", "method": "reconstruct"});
        if let Some(t) = tolerance {
            params["tolerance"] = json!(t);
        }
        run(&mut s, "mesh.convert", params);
        assert_no_errors(&s);
        let faces = {
            let state = s.model.state();
            let solid = &state.body("Mesh").unwrap().body;
            assert!(!solid.is_mesh() && solid.validity().is_empty(), "{rings:?}, upside down {upside_down}: {:?}", solid.validity());
            let measurement = solidcraft_kernel::measure(solid).unwrap();
            measurement.merged.face_types.iter().map(|(kind, &count)| (kind.to_string(), count)).collect()
        };
        let notes = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
        (volume(&mut s), faces, notes)
    })
}

/// [`converted_and_told`], and whether it says that bands it reads could also be one round face, the only message it
/// may have.
#[cfg(feature = "mesh-convert")]
fn converted_part(
    rings: &[(f64, f64)],
    n: u32,
    tolerance: Option<&str>,
    from_a_corner: bool,
) -> [(f64, std::collections::BTreeMap<String, usize>, bool); 2] {
    converted_and_told(rings, n, tolerance, from_a_corner).map(|(volume, faces, notes)| {
        let also_round = notes.iter().any(|n| n.contains("could also be one round face"));
        assert_eq!(notes.len(), usize::from(also_round), "{rings:?}: {notes:?}");
        (volume, faces, also_round)
    })
}

/// Three cones, 96 round, their flat ends cut into triangles from one corner. The rims of the upper two are on one ring as
/// exactly as on the cones, and as the two are 7.89 and 7.95 long, nothing in the mesh tells which it is: the ring's
/// solid is 2.27 % over the cones' 30223 mm³. So the solid is the cones', or the conversion says that it may be them.
#[cfg(feature = "mesh-convert")]
#[test]
fn two_equally_long_cones_are_right_or_the_conversion_says_so() {
    let rings = [(0.0, 19.55), (7.52, 20.75), (15.35, 21.7), (22.75, 18.79)];
    let exact = frusta(&rings);
    assert!((exact - 30223.34).abs() < 0.01, "{exact}");
    for tolerance in ["0.05 mm", "0.01 mm"] {
        for (got, faces, notes) in converted_and_told(&rings, 96, Some(tolerance), true) {
            let told = notes.iter().any(|n| n.contains("could also be two bands of cylinders or cones"));
            assert!(told || (got / exact - 1.0).abs() < 0.01, "at {tolerance}: {got} against {exact}, {faces:?}, {notes:?}");
            assert!((got / exact - 1.0).abs() < 0.03, "at {tolerance}: {got} against {exact}, {faces:?}");
        }
    }
}

/// #39761: stacks of cones whose facets are on other faces too, within the tolerance.
///
/// Four circles, 12 round: the first three are on one ball, so its two rows came back as a ball, 6.3 % over the cones'
/// 1450.20 mm³, with no message. Nothing in the mesh tells the two apart, so the conversion says that it may be cones.
///
/// In the other two, one row of facets came back as several cones side by side, each bulging its own way: 0.5 % under
/// 460.04 and 7177.70 mm³, with no message. The flat end says which axis the rows are round, so each is one cone.
/// Every volume is what is between the circles listed (`frusta`).
#[cfg(feature = "mesh-convert")]
#[test]
fn a_stack_of_cones_comes_back_as_its_cones_or_the_conversion_says_so() {
    let on_a_ball = [(0.0, 9.7068), (2.7637, 8.6985), (6.9693, 4.3544), (11.4652, 1.5)];
    let exact = frusta(&on_a_ball);
    assert!((exact - 1450.20).abs() < 0.01, "{exact}");
    for from_a_corner in [false, true] {
        for (got, faces, notes) in converted_and_told(&on_a_ball, 12, Some("0.05 mm"), from_a_corner) {
            let told = notes.iter().any(|n| n.contains("could also be two bands of cylinders or cones"));
            assert!(told || (got / exact - 1.0).abs() < 0.003, "{got} against {exact}, {faces:?}, {notes:?}");
            assert!((got / exact - 1.0).abs() < 0.07, "{got} against {exact}, {faces:?}");
        }
    }
    let three = [(0.0, 4.7586), (4.5257, 3.3832), (11.664, 2.9059)];
    let five = [(-17.9539, 16.621), (-13.2326, 12.7788), (-8.5082, 11.0763), (-3.2412, 7.193), (0.0, 5.8992)];
    for (rings, n, volume) in [(&three[..], 72, 460.04), (&five[..], 48, 7177.70)] {
        let exact = frusta(rings);
        assert!((exact - volume).abs() < 0.01, "{exact}");
        for from_a_corner in [false, true] {
            for (got, faces, notes) in converted_and_told(rings, n, Some("0.05 mm"), from_a_corner) {
                assert!((got / exact - 1.0).abs() < 1e-5, "{got} against {exact}, {faces:?}");
                assert_eq!(
                    (faces.get("cone"), faces.get("plane"), faces.values().sum::<usize>()),
                    (Some(&(rings.len() - 1)), Some(&2), rings.len() + 1),
                    "{faces:?}"
                );
                assert!(notes.is_empty(), "{notes:?}");
            }
        }
    }
}

/// `reconstruct-five-circles-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`): the five circles
/// above, upside down, converted with Reconstruct at 0.05 mm. 0.73.0 left one row as 44 facets: 174 faces. Opened, it is
/// shown as saved and said to come out differently; undo shows the rebuild, the four cones and two flat ends, with the
/// 7177.70 mm³ between the circles.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_stack_of_cones_0_73_0_saved_with_a_row_in_facets_says_so_when_opened() {
    let exact = frusta(&[(-17.9539, 16.621), (-13.2326, 12.7788), (-8.5082, 11.0763), (-3.2412, 7.193), (0.0, 5.8992)]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reconstruct-five-circles-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let faces = |s: &Session| s.model.state().bodies.iter().map(|b| b.body.face_count()).collect::<Vec<_>>();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(faces(&s), [174], "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("five10") && said.contains("came out differently"), "{said}");
    assert_eq!(faces(&s), [174], "kept");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(faces(&s), [6], "rebuilt");
    let got = volume(&mut s);
    assert!((got / exact - 1.0).abs() < 1e-5, "rebuilt: {got} against {exact}");
}

/// #39152: a long, slightly sloping wall and one row of the round beside it have three circles, and any two circles
/// round one axis are on a sphere: the wall came back as a ball, bulging up to 10 mm out between its two circles, with
/// no message.
///
/// The first part's wall is a cone, `π 57.9401 (33.0242² + 33.0242 30.1639 + 30.1639²) / 3` = 181817.74 mm³. Its round's
/// three circles are on a ring of radius 4.56891 about (25.60056, 57.71459), which between them holds 11599.43 mm³:
/// 193417.16 together, where the ball made it 295509.58. The circles' four decimals leave at most 0.00005 mm over 12723
/// mm² of side, 0.64 mm³. A round of two rows is not always seen as one; its rows then hold what is between the
/// circles, or a little more, so the least is `frusta` = 193151.69.
///
/// The second part's rows are a round's too, seen as one or not: from what is between its circles, 10281.78, up to the
/// 10418 mm³ of the part it was made of, whose circles' rounding leaves 0.1 mm³. The third part's rows are each a cone,
/// what is between their circles; turned over, its wall came back as a ring with a hole of 0.01 mm, 107284.20 mm³ for
/// 16633.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_reads_a_sloping_wall_beside_a_round_as_a_cone() {
    let rings = [(0.0, 33.0242), (57.9401, 30.1639), (61.024, 28.7506), (62.2835, 25.6008)];
    let least = frusta(&rings);
    assert!((least - 193_151.69).abs() < 0.01, "{least}");
    for (got, faces, _) in converted_part(&rings, 48, Some("0.01 mm"), false) {
        assert!(got > least - 0.65 && got < 193_417.16 + 0.65, "{got}");
        assert!(faces.contains_key("cone") && faces.get("plane") == Some(&2), "{faces:?}");
    }
    let rings = [(0.0, 8.5542), (1.4117, 12.0545), (4.8567, 13.5959), (18.1799, 14.0941)];
    let least = frusta(&rings);
    assert!((least - 10_281.78).abs() < 0.01, "{least}");
    for (got, faces, _) in converted_part(&rings, 48, None, false) {
        assert!(got > least - 0.1 && got < 10_418.0 + 0.1, "{got}");
        assert!(faces.contains_key("cone") && faces.get("plane") == Some(&2), "{faces:?}");
    }
    let rings = [(0.0, 10.6953), (55.715, 8.5676), (56.6483, 8.2501), (57.2556, 7.4734)];
    let exact = frusta(&rings);
    for (got, faces, _) in converted_part(&rings, 96, Some("0.01 mm"), false) {
        assert!((got - exact).abs() < 0.2, "{got} against {exact}");
        assert_eq!((faces.get("cone"), faces.get("plane"), faces.values().sum()), (Some(&3), Some(&2), 5), "{faces:?}");
    }
}

/// A wall so near a cylinder that the kernel's check refuses it as a cone beside its round converted as a ball's zone,
/// 0.1 mm off the mesh, and still does: the painting before is tried when the check refuses one.
///
/// Its circles hold `frusta` = 79980.81 mm³ between them. The mesh is inside the part it was made of, whose faces rise
/// over it by less than 0.1 mm on a side of 3558 mm²: at most 356 mm³ more.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_still_converts_a_wall_the_check_refuses_as_a_cone() {
    let rings = [(0.0, 48.2359), (6.0345, 48.3639), (8.8613, 47.7347), (11.0772, 45.87)];
    let least = frusta(&rings);
    assert!((least - 79_980.81).abs() < 0.01, "{least}");
    for (got, _, _) in converted_part(&rings, 96, Some("0.01 mm"), false) {
        assert!(got > least - 0.01 && got < least + 356.0, "{got} against {least}");
    }
}

/// #39152: two shafts with a round of two rows, their flat ends cut into triangles from one corner, as many programs do.
/// All corners of an end are on the circle where the round's last row ends, so that row's cone took the end in and ran
/// on to its point: the shaft of #38777 ended 5.4 mm too high, 505 mm³ too big, and the other was 6432 mm³ too big, with
/// no message.
///
/// The first is radius 20, straight for 10, a round of 7: 20144.72 mm³, worked out in
/// `reconstruct_reads_a_shaft_and_the_round_at_its_end_as_two_faces`. The circles are exact, so 0.5 mm³ is for the fit's
/// own precision. The second is radius 30, straight for 25, a round of 5, its centre 25 out: `π 30² 25` = 70685.83 and
/// `π (25² 5 + 25 π 5² / 2 + 2 5³ / 3)` = 13163.53. The third stands on its round, which goes on straight for 55: radius
/// 17, a round of 5, its centre 12 out: `π 17² 55` = 49935.61 and `π (12² 5 + 12 π 5² / 2 + 2 5³ / 3)` = 4004.19. Their
/// two rows can also be read as cones, so their volume may be anything from the one between the circles to the true one.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_a_flat_end_cut_from_one_corner() {
    for (radius, straight, round, n, volume) in [(20.0, 10.0, 7.0, 64, 20_144.72), (30.0, 25.0, 5.0, 48, 83_849.36), (17.0, 55.0, 5.0, 32, 53_939.80)]
    {
        let exact = PI * radius * radius * straight + quarter_round(radius - round, round);
        assert!((exact - volume).abs() < 0.01, "{exact}");
        let half = round * std::f64::consts::FRAC_1_SQRT_2;
        let rings = [(0.0, radius), (straight, radius), (straight + half, radius - round + half), (straight + round, radius - round)];
        for (got, faces, also_round) in converted_part(&rings, n, Some("0.05 mm"), true) {
            assert!(!also_round, "radius {radius}");
            let least = if n == 64 { exact } else { frusta(&rings) };
            assert!(got > least - 0.5 && got < exact + 0.5, "radius {radius}: {got}, not from {least} to {exact}");
            assert_eq!((faces.get("cylinder"), faces.get("plane")), (Some(&1), Some(&2)), "radius {radius}: {faces:?}");
            if n == 64 {
                assert_eq!((faces.get("other"), faces.values().sum::<usize>()), (Some(&1), 4), "{faces:?}");
            }
        }
    }
}

/// #39152: flat ends cut into triangles from one corner, beside a round of more rows: they went with it, or a few of
/// their thin triangles did, with no message.
///
/// The first is a ring's: at the angle a, 14 + 40 cos a from the axis and 40 sin a up, in three rows of 0.5 from
/// a = -0.4 on. With u = 40 sin a its volume is the difference of
/// `π ((14² + 40²) u - u³/3 + 14 (u √(40² - u²) + 40² asin(u/40)))` at its ends. The second is the zone
/// of a ball of radius 24 in three rows of 0.4 from 0.4 off its pole on, `π h (3 a² + 3 b² + h²)/6`. The fits hold the corners to the 32-bit precision of the mesh, so 1 mm³ is for that.
/// The last three are a wall and three rows of a round. Their circles hold `frusta` between them, and the round rises
/// less than 1 % of that over it. The first two solids were 3 % and 2 % over. The kernel's check refuses the third with
/// its end whole, and it still converts with a few triangles of the end left with the round.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_a_flat_end_cut_from_one_corner_beside_a_round_of_more_rows() {
    let at = |i: u32| (0.5 * f64::from(i) - 0.4).det_sin_cos();
    let rings: Vec<(f64, f64)> = (0..4).map(at).map(|(sin, cos)| (40.0 * sin, 14.0 + 40.0 * cos)).collect();
    let up_to = |u: f64| 1796.0 * u - u * u * u / 3.0 + 14.0 * (u * (1600.0 - u * u).sqrt() + 1600.0 * (u / 40.0).det_asin());
    let exact = PI * (up_to(rings[3].0) - up_to(rings[0].0));
    let zone: Vec<(f64, f64)> = (1..5).map(|i| (0.4 * f64::from(i)).det_sin_cos()).map(|(sin, cos)| (-24.0 * cos, 24.0 * sin)).collect();
    let (a, b, h) = (zone[0].1, zone[3].1, zone[3].0 - zone[0].0);
    let ball = PI * h * (3.0 * a * a + 3.0 * b * b + h * h) / 6.0;
    for (rings, n, tolerance, exact) in [(&rings[..], 64, "0.05 mm", exact), (&zone[..], 24, "0.01 mm", ball)] {
        for (got, faces, _) in converted_part(rings, n, Some(tolerance), true) {
            assert!((got - exact).abs() < 1.0, "{got} against {exact}");
            assert_eq!((faces.get("plane"), faces.values().sum::<usize>()), (Some(&2), 3), "{faces:?}");
        }
    }
    let walls = [
        ([(0.0, 38.5836), (16.4899, 38.8126), (17.1966, 38.6998), (17.8238, 38.3553), (18.298, 37.8193)], 24, None),
        ([(0.0, 16.7099), (6.0728, 16.1617), (8.0057, 15.4849), (9.3872, 13.9731), (9.8875, 11.9872)], 24, Some("0.05 mm")),
        ([(0.0, 35.5348), (35.1376, 32.6024), (35.9193, 32.3684), (36.5403, 31.8389), (36.8948, 31.1039)], 36, Some("0.05 mm")),
    ];
    for (rings, n, tolerance) in walls {
        let least = frusta(&rings);
        for (got, faces, _) in converted_part(&rings, n, tolerance, true) {
            assert!(got > least * 0.9999 && got < least * 1.01, "{got} against {least}");
            assert_eq!(faces.get("plane"), Some(&2), "{faces:?}");
        }
    }
}

/// The four sides of a square plate stay flat under a shaft whose end is cut into triangles from one corner: the long
/// sides of those triangles are no steps round the shaft, which would make the part look as coarse as the plate. It came
/// back as a round plate, 14 % too big, with no message. The plate is 117 wide and 10 thick: 136890 mm³. The shaft on it
/// is radius 45, straight for 55, a round of 8 in two rows of 48 facets, which can also be read as cones.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_a_plate_under_a_shaft_with_its_end_cut_from_one_corner() {
    let half = 8.0 * std::f64::consts::FRAC_1_SQRT_2;
    let corner = 58.5 * std::f64::consts::SQRT_2;
    let (low, high) = (ring(4, corner, 0.0), ring(4, corner, 10.0));
    let outline = [(0.0, 45.0), (55.0, 45.0), (55.0 + half, 37.0 + half), (63.0, 37.0)];
    let rings = outline.map(|(z, r)| ring(48, r, 10.0 + z));
    let end: Vec<[[f64; 3]; 3]> = (1..47).map(|i| [rings[3][0], rings[3][i], rings[3][i + 1]]).collect();
    let shaft = rings.windows(2).flat_map(|w| side(&w[0], &w[1], false)).collect();
    let part = [side(&low, &high, false), flat(&low, &[], false), flat(&high, &rings[0], true), shaft, end].concat();
    let (planes, cylinders, _, got) = reconstructed(&part, "shaft on a plate");
    assert_eq!((planes, cylinders), (7, 1), "shaft on a plate");
    let (least, most) = (136_890.0 + frusta(&outline), 136_890.0 + PI * 45.0 * 45.0 * 55.0 + quarter_round(37.0, 8.0));
    assert!(got > least - 0.5 && got < most + 0.5, "shaft on a plate: {got}, not from {least} to {most}");
}

/// #41169: a shaft's straight foot in one row of facets below a ball whose centre sits about half-way
/// up the foot has both end circles on the ball within 0.05 mm, while the middles of the foot's sides
/// lie 0.15–0.38 mm inside it. Reconstruct keeps the foot as a cylinder and the ball as a sphere,
/// matching the closed-form volume `π r² h + π (R² (z₂ - z₁) - (z₂³ - z₁³) / 3)`.
#[cfg(feature = "mesh-convert")]
#[test]
fn reconstruct_keeps_a_shafts_straight_foot_under_a_ball() {
    let foot_rings = |r_foot: f64, h_foot: f64, r_ball: f64, z_c: f64, top_deg: f64, rows: u32| -> (Vec<(f64, f64)>, f64) {
        let low_rad = ((h_foot - z_c) / r_ball).det_asin();
        let high_rad = top_deg.to_radians();
        let mut rings = vec![(0.0, r_foot)];
        for k in 0..=rows {
            let a = low_rad + (high_rad - low_rad) * f64::from(k) / f64::from(rows);
            let (s, c) = a.det_sin_cos();
            rings.push((z_c + r_ball * s, r_ball * c));
        }
        let z1 = h_foot - z_c;
        let z2 = r_ball * high_rad.det_sin();
        let exact = PI * r_foot * r_foot * h_foot + PI * (r_ball * r_ball * (z2 - z1) - (z2 * z2 * z2 - z1 * z1 * z1) / 3.0);
        (rings, exact)
    };

    // #41169 main repro: cyl 12558.51 + zone 17318.90 = 29877.41 mm³ (was 30093.94), both ways up
    // and with either flat-end triangulation.
    let (rings, exact) = foot_rings(23.299, 7.364, 23.595, 3.638_329, 43.0, 9);
    assert!((exact - 29_877.41).abs() < 0.02, "issue_41169 closed-form {exact}");
    for from_a_corner in [false, true] {
        for (got, faces, also_round) in converted_part(&rings, 96, Some("0.05 mm"), from_a_corner) {
            assert!(!also_round, "issue_41169 (corner={from_a_corner}): unexpected also_round");
            assert_eq!(
                (faces.get("cylinder"), faces.get("sphere"), faces.get("plane"), faces.values().sum::<usize>()),
                (Some(&1), Some(&1), Some(&2), 4),
                "issue_41169 (corner={from_a_corner}): {faces:?}"
            );
            assert!((got - exact).abs() < 0.1, "issue_41169 (corner={from_a_corner}): got {got} vs exact {exact}");
        }
    }

    // #41169 comment cases (ball centre exactly half-way up the foot): exact 65219.15 mm³ (was
    // 65679.51) and 3970.50 mm³ (was 3999.38). Checked here in the orientation that passes the
    // kernel's seam check on `main` (the upright triangulation currently trips SMLib's pre-existing
    // Test #36 missing-seam check tracked in #40638; `solidcraft-feature-mesh-fit` tests both
    // orientations directly).
    for (name, r_foot, h_foot, r_ball, z_c, top_deg, want) in
        [("comment_1", 30.0, 9.58, 30.38, 4.79, 45.0, 65_219.15), ("comment_2", 12.0, 3.81, 12.15, 1.905, 40.0, 3_970.50)]
    {
        let (rings, exact) = foot_rings(r_foot, h_foot, r_ball, z_c, top_deg, 9);
        assert!((exact - want).abs() < 0.02, "{name} closed-form {exact} vs {want}");
        let [_, (got, faces, also_round)] = converted_part(&rings, 96, Some("0.05 mm"), false);
        assert!(!also_round, "{name}: unexpected also_round");
        assert_eq!(
            (faces.get("cylinder"), faces.get("sphere"), faces.get("plane"), faces.values().sum::<usize>()),
            (Some(&1), Some(&1), Some(&2), 4),
            "{name}: {faces:?}"
        );
        assert!((got - exact).abs() < 0.1, "{name}: got {got} vs exact {exact}");
    }
}
