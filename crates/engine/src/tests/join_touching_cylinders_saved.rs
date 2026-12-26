use super::*;

/// #37969: `join-touching-cylinders-0.70.0.sc`, saved by SolidCraft 0.70.0, joins two cylinders of
/// radius 450 and height 1390 that overlap by 1e-6 mm, and holds only one of them, pi * 450² * 1390
/// mm³. The design opens as saved; rechecked, the join says that it lost material, and Undo gives both
/// cylinders back.
#[test]
fn a_join_that_lost_a_cylinder_in_0_70_0_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-touching-cylinders-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let one = std::f64::consts::PI * 450.0 * 450.0 * 1390.0;
    assert_eq!(bodies.len(), 1);
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), one) < 1e-9, "opened as saved: {m}");
    let said = s.settle_recheck(true).join(" ");
    let refused = s.model.results.iter().find_map(|r| r.error.clone());
    assert!(refused.as_deref().is_some_and(|e| e.contains("the union lost material")), "{refused:?}, said: {said}");
    // the body stays as it was saved, and one Undo gives the two cylinders back, each whole
    for count in [1, 2] {
        let m = run(&mut s, "inspect.measure", json!({}));
        let volumes: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
        assert_eq!(volumes.len(), count, "{m}");
        assert!(volumes.iter().all(|v| rel(*v, one) < 1e-9), "{volumes:?}, each {one}");
        if count == 1 {
            assert!(said.contains("no longer builds"), "{said}");
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

/// #39345: `touching-solids-cut-open-0.71.0.sc`, saved by SolidCraft 0.71.0: four eight-sided wedges
/// from a STEP file, 25.455962271836 mm³ in all, with whole faces on one another, and a cylinder of
/// radius `T` cut through one of them, which takes 0.6474276280640786 mm³. 0.71.0 left the body
/// open. Built again it is closed and lacks that much, and follows a thinner cylinder.
#[test]
fn a_cut_of_touching_solids_left_open_by_0_71_0_closes_when_built_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/touching-solids-cut-open-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["closed"], json!(false), "opened as saved: {m}");
    let said = s.settle_recheck(true).join(" ");
    let (whole, taken) = (25.455_962_271_836, 0.647_427_628_064_078_6);
    for (share, thinner) in [(1.0, None), (0.64, Some("0.3310592 mm"))] {
        if let Some(radius) = thinner {
            run(&mut s, "parameters.change", json!({"name": "T", "expression": radius}));
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}, said: {said}", s.model.results);
        let m = run(&mut s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.iter().all(|b| b["closed"] == json!(true)), "{m}, said: {said}");
        let volume: f64 = bodies.iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum();
        assert!(rel(volume, whole - share * taken) < 1e-7, "{volume} for {}, said: {said}", whole - share * taken);
    }
}

/// The closed volume and the number of faces of each body after a STEP file of touching solids is
/// inserted and the cylinder `tool` cuts it or is joined to it, sorted.
fn touching_solids_and_a_cylinder(file: &str, tool: Value) -> Vec<(f64, u64)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    run(&mut s, "solid.cylinder", tool);
    let m = run(&mut s, "inspect.measure", json!({}));
    let mut bodies: Vec<(f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            assert_eq!(b["closed"], json!(true), "{m}");
            (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
        })
        .collect();
    bodies.sort_by(|a, b| a.0.total_cmp(&b.0));
    bodies
}

/// #39345: three wedges of 322969.1072645916 mm³ in all. The file's reader joins two of them at the
/// edges they share, one inside out, so what it reads has less volume than the wedges. A cylinder of
/// radius 6.6290808 takes 0.64 * 8418.764653390175 mm³ of them.
#[test]
fn a_cut_of_touching_wedges_read_as_one_solid_with_one_inside_out() {
    let bodies = touching_solids_and_a_cylinder(
        "touching-wedges-one-inside-out.step",
        json!({"base": [12.848618357517239, 21.281107848176752, -39.0276], "axis": [0, 0, 1], "radius": 6.6290808, "height": 117.0828, "operation": "cut", "targets": ["Import"]}),
    );
    let (volume, left) = (bodies.iter().map(|b| b.0).sum::<f64>(), 322_969.107_264_591_6 - 0.64 * 8_418.764_653_390_175);
    assert!(rel(volume, left) < 1e-7, "{bodies:?}, {left}");
}

/// #39345: three tubes, one in the other, and a rod joined to the inner one. The two outer tubes stay
/// bodies of their own, of 4 faces each, as in 0.72.0.
#[test]
fn a_rod_joined_to_the_inner_of_three_touching_tubes_leaves_the_others_apart() {
    let bodies = touching_solids_and_a_cylinder(
        "touching-tubes.step",
        json!({"base": [0.98281264643403, 19.20886542619025, 2.083607793383651], "axis": [0.5135014426830494, 0.8103918971902172, -0.28210147346454517], "radius": 0.855792, "height": 5.8299, "operation": "join", "targets": ["Import"]}),
    );
    assert_eq!(bodies.iter().map(|b| b.1).collect::<Vec<_>>(), [7, 4, 4], "{bodies:?}");
    for (got, want) in bodies.iter().zip([86.5678, 374.5559, 469.2764]) {
        assert!((got.0 - want).abs() < 1e-3, "{bodies:?}");
    }
}

/// #39345: `touching-tubes-rod-offset-0.72.0.sc`, saved by SolidCraft 0.72.0: the three tubes with the
/// rod of radius `T` joined, and an Offset Face on the third body, the inner tube with the rod. Built
/// again, and with a thinner rod, there are the same three bodies, and the Offset Face finds its own.
#[test]
fn an_offset_face_after_a_rod_joined_to_touching_tubes_builds_as_in_0_72_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/touching-tubes-rod-offset-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    for (radius, third) in [("1.06974 mm", 95.486_449_06), ("0.855792 mm", 90.594_773_19)] {
        run(&mut s, "parameters.change", json!({"name": "T", "expression": radius}));
        run(&mut s, "timeline.compute_all", json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{radius}: {:?}", s.model.results);
        let m = run(&mut s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 3, "{radius}: {m}");
        for (body, (name, faces, volume)) in
            bodies.iter().zip([("Import", 4, 469.276_389_9), ("Import (1)", 4, 374.555_923_7), ("Import (2)", 7, third)])
        {
            assert!(body["name"] == name && body["faces"] == faces, "{radius}: {m}");
            assert!(rel(body["volume_mm3"].as_f64().unwrap(), volume) < 1e-7, "{radius}: {m}");
        }
    }
}

/// #41633: three stacked boxes in one body, 27.264 by 46.64 mm and 47.788, 31.648 and 23.472 mm high.
/// A round of radius `T` on an upright edge of the middle one takes `(1 - pi / 4) T² h` off it, and so
/// does one on the bottom box after it, also when `T` changes. The middle box had turned into a hollow of
/// the other two.
#[test]
fn rounds_on_two_of_three_touching_boxes_follow_their_radius() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/touching-boxes.step");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    run(&mut s, "parameters.add", json!({"name": "T", "expression": "1.3632 mm"}));
    let (area, heights) = (27.264 * 46.64, [47.788, 31.648, 23.472]);
    let full = area * heights.iter().sum::<f64>();
    let check = |s: &mut Session, radius: f64, rounded: f64, faces: u64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{m}");
        assert!(bodies[0]["closed"] == json!(true) && bodies[0]["kernel"]["faces"] == json!(faces), "{m}");
        let want = full - (1.0 - std::f64::consts::FRAC_PI_4) * radius * radius * rounded;
        assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), want) < 1e-9, "{want} for {m}");
    };
    run(&mut s, "solid.fillet", json!({"edges": [[27.264, 46.64, 63.612]], "radius": "T"}));
    check(&mut s, 1.3632, heights[1], 19);
    run(&mut s, "solid.fillet", json!({"edges": [[0, 46.64, 20]], "radius": "T"}));
    check(&mut s, 1.3632, heights[0] + heights[1], 20);
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "4 mm"}));
    check(&mut s, 4.0, heights[0] + heights[1], 20);
}
