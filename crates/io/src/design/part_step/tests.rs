use super::super::part_history::document;
use super::*;
use solidcraft_kernel::{box_solid, measure, step_export};

fn package(lines: &str) -> PartSource {
    let blank = box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
    let step = step_export(&[&blank], "Partdown test").unwrap();
    PartSource {
        root: format!("partdown 3\npart \"Adapter\" {{\n    param stock_allowance = 2 mm\n    raw = import(\"blank.step\")\n    {lines}\n}}\n"),
        assets: BTreeMap::from([("blank.step".into(), step.into_bytes())]),
        ..Default::default()
    }
}

fn volume(doc: &Document) -> f64 {
    let mut model = Model::new();
    model.evaluate(doc);
    assert!(model.param_errors.is_empty());
    assert_eq!(model.results.iter().find_map(|r| r.error.as_ref()), None);
    let state = model.state();
    assert_eq!(state.bodies.len(), 1);
    measure(&state.bodies[0].body).unwrap().volume
}

#[test]
fn import_and_offset_keep_native_features_and_source() {
    let p = package("extra = offset(raw.right, by: stock_allowance)");
    let doc = document(&p).unwrap();
    let FeatureKind::Import { step, .. } = &doc.features[0].kind else { panic!("missing STEP") };
    assert_eq!(step.as_bytes(), p.assets["blank.step"]);
    assert_eq!(doc.features[0].component, 0);
    assert_eq!(doc.features[0].component, doc.features[1].component);
    let FeatureKind::OffsetFace { distance, .. } = &doc.features[1].kind else { panic!("missing offset") };
    assert_eq!(distance.as_str(), "stock_allowance");
    assert!((volume(&doc) - 42. * 30. * 10.).abs() < 1e-5);
}

#[test]
fn point_selected_moves_and_holes_use_the_solid() {
    let doc = document(&package("taller = move(raw.near([13 mm, 6 mm, 10 mm]), by: [0, 0, 2 mm])")).unwrap();
    assert!((volume(&doc) - 40. * 30. * 12.).abs() < 1e-5);
    let doc = document(&package("drill = hole(raw.top, at: [14 mm, 12 mm], d: 4 mm, depth: 5 mm)")).unwrap();
    assert!((volume(&doc) - (12000. - 20. * std::f64::consts::PI)).abs() < 1e-4);
}

#[test]
fn edge_sets_select_the_four_matching_edges() {
    for (op, pick) in [("fillet", "raw.top, raw.sides"), ("chamfer", "raw, vertical, convex")] {
        let doc = document(&package(&format!("finish = {op}(edges({pick}), 1 mm)"))).unwrap();
        let edges = match &doc.features[1].kind {
            FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. } => edges,
            _ => panic!("missing edge treatment"),
        };
        assert_eq!(edges.len(), 4);
        assert!(volume(&doc) < 12000.);
    }
}

#[test]
fn shell_opens_only_the_selected_face() {
    let doc = document(&package("cavity = shell(wall: 2 mm, open: raw.top)")).unwrap();
    assert!((volume(&doc) - (12000. - 36. * 26. * 8.)).abs() < 1e-5);
}

#[test]
fn no_host_fallback_or_dropped_options() {
    let mut p = package("");
    p.assets.clear();
    assert!(document(&p).unwrap_err().contains("missing packaged STEP"));
    for edit in [
        "x = offset(other.top, by: 2 mm)",
        "x = offset(raw.top, by: 3)",
        "x = offset(raw.top, by: 1 mm, within: region)",
        "x = move(raw.top + raw.bottom, by: [1 mm, 0, 0])",
        "x = chamfer(edges(raw.top, raw.bottom), 1 mm)",
    ] {
        assert!(document(&package(edit)).is_err(), "{edit}");
    }
}

#[test]
fn selected_solid_is_placed_then_scaled_and_later_edits_use_prior_features() {
    let mut p = package("cap = move(raw.top, to: xy(15 mm))");
    p.root = p.root.replace("blank.step\"", "blank.step\", solid: 0, origin: [0, 0, 1 mm], scale: 2");
    let doc = document(&p).unwrap();
    assert!((volume(&doc) - 80. * 60. * 17.).abs() < 1e-4);
    p.root = p.root.replace("solid: 0", "solid: 19");
    assert!(document(&p).is_err());
    let p = package("drill = hole(raw.top, at: [13 mm, 15 mm], d: 5 mm)\n    restore = delete(drill.wall)");
    let doc = document(&p).unwrap();
    assert!((volume(&doc) - 12000.).abs() < 1e-5);
}

#[test]
fn named_stock_and_compound_face_selection() {
    let mut p = package("deeper = offset(raw.front + raw.back, by: 1 mm)");
    let all = crate::step_import_feature(&p.assets["blank.step"], "blank.step").unwrap();
    let name = &all.import.bodies[0].name;
    p.root = p.root.replace("blank.step\"", &format!("blank.step\", named: \"{name}\""));
    let doc = document(&p).unwrap();
    assert!((volume(&doc) - 12800.).abs() < 1e-5);
}

#[test]
fn imported_top_can_support_more_material() {
    let p = package("sketch plan on raw.top { raised = circle(d: 4 mm, center: [12 mm, 10 mm]) }\n    boss = extrude(plan, 5 mm)");
    let doc = document(&p).unwrap();
    assert!((volume(&doc) - (12000. + 20. * std::f64::consts::PI)).abs() < 1e-4);
}

#[test]
fn threads_are_native_cuts_at_the_requested_pitch() {
    let p = PartSource {root:"partdown 3\npart \"Rod\" {\n sketch end_plan on xy { rim = circle(d: 10 mm) }\n shaft = extrude(end_plan, 12 mm)\n groove = thread(shaft.sides, pitch: 1.5 mm, length: 6 mm, from: shaft.end, hand: left)\n}\n".into(),..Default::default()};
    let doc = document(&p).unwrap();
    assert!(matches!(&doc.features[2].kind, FeatureKind::Thread { modeled: true, hand: solidcraft_doc::thread_forms::ThreadHand::Left, .. }));
    assert!(volume(&doc) < 300. * std::f64::consts::PI);
    let mut bad = p;
    bad.root = bad.root.replace("1.5 mm", "1.51234 mm");
    assert!(document(&bad).is_err());
}

#[test]
fn fillet_between_two_adjacent_faces() {
    let doc = document(&package("smooth = fillet(between: [raw.top, raw.front], r: 1 mm)")).unwrap();
    assert!(volume(&doc) < 12000.);
}

#[test]
fn stl_stock_converts_inches_once_and_stays_a_mesh() {
    let tetra = solidcraft_geom::Mesh {
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
        triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        ..Default::default()
    };
    let mut p = PartSource {
        root: "partdown 3\npart \"Scan\" {\n  blank = import(\"scan.stl\", unit: \"inch\")\n}\n".into(),
        assets: BTreeMap::from([("scan.stl".into(), crate::stl_binary(&[tetra], "unit tetrahedron"))]),
        ..Default::default()
    };
    let doc = document(&p).unwrap();
    assert!(matches!(doc.features[0].kind, FeatureKind::MeshImport { .. }));
    assert!((volume(&doc) - 25.4 * 25.4 * 25.4 / 6.).abs() < 1e-4);
    p.root = p.root.replace("inch", "kg");
    assert!(document(&p).is_err());
}
