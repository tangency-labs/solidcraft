use super::*;

/// The area of the one body named `name`.
fn area_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let mut found = bodies.iter().filter(|b| b["name"] == name).map(|b| b["area_mm2"].as_f64().unwrap());
    let area = found.next().unwrap_or_else(|| panic!("no body {name}: {m}"));
    assert!(found.next().is_none(), "two bodies {name}");
    area
}

/// The colours of the faces painted on the body named `name`.
fn painted(s: &Session, name: &str) -> Vec<[u8; 3]> {
    let state = s.model.state();
    s.doc.face_colors(state.body(name).unwrap()).into_iter().map(|(_, look)| look.color).collect()
}

/// #35723: `blend-surface-seam-in-a-rims-gap-0.69.0.sc`, saved by SolidCraft 0.69.0, holds an
/// imported tube (Tube, a STEP file of two half cylinders of radius 8 and 10 long, their axes
/// 1e-6 apart, so each vertex lies half way between the ends of the two arcs that meet there), a
/// cylinder of radius 8 whose bottom stands 10 above the tube (Upper), and a Blend Surface between
/// the two rims (Joint), its seam picked at the tube's vertex. The blend's first and last stations
/// then fall in the 1e-6 between the arcs' ends. 0.69.0 read them back along the last arc, so its
/// blend was folded, 680.11 mm². This build reads them at the vertex (the make family's pending
/// result version, `make-blend-surface-seam-in-a-rims-gap.txt`): both walls run straight up at
/// radius 8, so the blend is the cylinder between the rims, `2π · 8 · 10`.
///
/// Two later steps pick Joint's face: Grown, its offset by 0.02 (`2π · 8.02 · 10`), and a colour.
/// Opened, the design is shown as saved, and the rebuild says both came out differently. Both are
/// kept as saved, and Undo shows them rebuilt. The offset and the colour are still on the blend's
/// face.
///
/// Test change: main shows Joint as rebuilt at once, because the folded sheet does not come back the
/// same from solidcore's saved copy. scx's copy of it is the same sheet, so it is kept as every saved
/// body that came out differently is.
#[test]
fn a_blend_folded_at_an_imported_rims_seam_saved_by_0_69_0_says_it_came_out_differently() {
    let (joint, grown) = (2.0 * PI * 8.0 * 10.0, 2.0 * PI * 8.02 * 10.0);
    let red = [0xcc, 0x33, 0x00];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/blend-surface-seam-in-a-rims-gap-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let areas = |s: &mut Session, when: &str, want: [f64; 2]| {
        let got = [area_of(s, "Joint"), area_of(s, "Grown")];
        assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "{when}: {got:?} against {want:?}");
        assert_eq!(painted(s, "Joint"), vec![red], "{when}: the colour is on the blend's face");
    };
    let (joint_saved, grown_saved) = (680.1126, 680.8498);
    areas(&mut opened, "shown as 0.69.0 saved them", [joint_saved, grown_saved]);
    let said = opened.settle_recheck(true);
    let about =
        |body: &str| said.iter().find(|line| line.starts_with(&format!("{body} came out differently"))).unwrap_or_else(|| panic!("{body}: {said:?}"));
    assert!(about("Joint").contains("Undo shows the rebuilt one"), "{said:?}");
    assert!(about("Grown").contains("Undo shows the rebuilt one"), "{said:?}");
    assert_eq!(said.len(), 2, "nothing about the imported tube or the cylinder: {said:?}");
    areas(&mut opened, "both kept as saved", [joint_saved, grown_saved]);
    run(&mut opened, "edit.undo", json!({}));
    // (the blend's surface runs through 41 stations: its area is right to 1e-6 of itself)
    areas(&mut opened, "both rebuilt", [joint, grown]);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// #38505, review: rims of several edges keep the start they had. A 16 x 12.8 block 10 high (Low) and
/// an 8 x 6.4 one 30 above it (High), both centered on the z axis, joined by a stitched G3 blend
/// between Low's top outline and High's bottom one: one solid, as before the round rims' fix. A start
/// moved to a corner by a rounding error had the blend refused.
///
/// No section of a blend of like outlines leaves the range between them, so its volume lies between
/// `30 · 8 · 6.4` = 1536 and `30 · 16 · 12.8` = 6144, over the blocks' own 2048 and 512.
#[test]
fn a_blend_between_two_blocks_outlines_keeps_building() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-8, -6.4, 0], "length": 16, "width": 12.8, "height": 10, "body_name": "Low"}));
    run(&mut s, "solid.box", json!({"corner": [-4, -3.2, 40], "length": 8, "width": 6.4, "height": 10, "operation": "new", "body_name": "High"}));
    let rim = |x: f64, y: f64, z: f64| json!([[0, -y, z], [x, 0, z], [0, y, z], [-x, 0, z]]);
    run(
        &mut s,
        "surface.blend",
        json!({
            "from": {"body": "Low", "edges": rim(8.0, 6.4, 10.0)},
            "to": {"body": "High", "edges": rim(4.0, 3.2, 40.0)},
            "continuity": ["g3", "g3"],
            "stitch": true
        }),
    );
    assert_eq!(s.model.state().bodies.len(), 1, "one solid");
    let got = volume(&mut s) - 2048.0 - 512.0;
    assert!((1536.0..6144.0).contains(&got), "the blend holds {got}");
}

/// The same two blocks at every order, never given out unsewn (scx PF11619): the blend turns the
/// outlines' corners in a face for each side, so it sews to both blocks as one closed solid.
///
/// The volumes are derived at the kernel's test of the same blend
/// (`a_blend_between_two_outlines_turns_their_corners_and_sews`): 3584 for the frustum at G0 over the
/// blocks' own 2560, and the sections' volume at the other orders.
///
/// Test change: until scx built those faces the blend was one face that strayed 0.12 from the edges beside
/// a corner, and G0 and G3 were refused with both blocks left as they were (APP-136).
#[test]
fn a_stitched_blend_between_two_outlines_is_one_solid_at_every_order() {
    for (g, want) in [("g0", 6144.0), ("g1", 6163.693349), ("g2", 6174.211388), ("g3", 6180.953721)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-8, -6.4, 0], "length": 16, "width": 12.8, "height": 10, "body_name": "Low"}));
        run(&mut s, "solid.box", json!({"corner": [-4, -3.2, 40], "length": 8, "width": 6.4, "height": 10, "operation": "new", "body_name": "High"}));
        let rim = |x: f64, y: f64, z: f64| json!([[0, -y, z], [x, 0, z], [0, y, z], [-x, 0, z]]);
        run(
            &mut s,
            "surface.blend",
            json!({
                "from": {"body": "Low", "edges": rim(8.0, 6.4, 10.0)},
                "to": {"body": "High", "edges": rim(4.0, 3.2, 40.0)},
                "continuity": [g, g],
                "stitch": true
            }),
        );
        assert!(
            s.model.results.iter().all(|r| r.error.is_none() && r.warning.as_ref().is_none_or(|w| !w.contains("boundary lies"))),
            "{g}: {:?}",
            s.model.results
        );
        let shown = run(&mut s, "inspect.measure", json!({}));
        let bodies = shown["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["closed"] == true, "{g}: one solid: {shown}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-3, "{g}: {got}, {want} by its sections");
    }
}

/// APP-136: `blend-surface-round-corners-0.75.0.sc`, saved by SolidCraft 0.75.0, holds the same two blocks and
/// an unstitched G0 blend between their outlines (Joint), then one face, 1305.2790 mm² with its bulges
/// beside the corners. Two later steps pick that face at (6, 0, 25), the middle of the side towards +x: a
/// colour, and an offset by 0.2 (Grown, 1343.1795 mm²).
///
/// Opened, both are shown and kept as saved, and the rebuild says that they came out differently. Undo shows
/// them rebuilt: Joint is the four flat sides of the frustum, two of 9.6 sqrt(30² + 4²) and two of
/// 12 sqrt(30² + 3.2²), and both picks hold to the side they point at, so Grown is that side alone, a
/// flat face moved along its normal, and it alone is red.
#[test]
fn a_one_face_blend_round_corners_saved_by_0_75_0_opens_as_saved_and_its_picks_hold() {
    let (side, front) = (9.6 * 916f64.sqrt(), 12.0 * 910.24f64.sqrt());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/blend-surface-round-corners-0.75.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let areas = |s: &mut Session, when: &str, want: [f64; 2]| {
        let got = [area_of(s, "Joint"), area_of(s, "Grown")];
        assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "{when}: {got:?} against {want:?}");
        assert_eq!(painted(s, "Joint"), vec![[0xcc, 0x33, 0x00]], "{when}: one red face");
    };
    let saved = [1305.2790, 1343.1795];
    areas(&mut opened, "shown as saved", saved);
    let said = opened.settle_recheck(true);
    for body in ["Joint", "Grown"] {
        assert!(said.iter().any(|line| line.starts_with(&format!("{body} came out differently"))), "{body}: {said:?}");
    }
    assert_eq!(said.len(), 2, "nothing about the blocks: {said:?}");
    areas(&mut opened, "kept as saved", saved);
    run(&mut opened, "edit.undo", json!({}));
    areas(&mut opened, "rebuilt", [2.0 * (side + front), side]);
}

/// APP-136: what 0.75.0 saved of a pick on the one face of a blend between two outlines (`F3:face:0`, and
/// for an edge the other face's name or a number with it) means the side at the saved point, on the blend
/// alone and stitched to its blocks. At a corner two sides meet, and off the blend there is none: then the
/// name finds nothing, never another side.
#[test]
fn a_pick_on_a_one_face_blend_finds_the_side_at_its_place_or_nothing() {
    use solidcraft_doc::naming::{locate_edge, locate_face, locate_face_on_body};
    use solidcraft_values::Vec3;
    for stitch in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-8, -6.4, 0], "length": 16, "width": 12.8, "height": 10, "body_name": "Low"}));
        run(&mut s, "solid.box", json!({"corner": [-4, -3.2, 40], "length": 8, "width": 6.4, "height": 10, "operation": "new", "body_name": "High"}));
        let rim = |x: f64, y: f64, z: f64| json!([[0, -y, z], [x, 0, z], [0, y, z], [-x, 0, z]]);
        let ends = [json!({"body": "Low", "edges": rim(8.0, 6.4, 10.0)}), json!({"body": "High", "edges": rim(4.0, 3.2, 40.0)})];
        run(&mut s, "surface.blend", json!({"from": ends[0], "to": ends[1], "continuity": ["g0", "g0"], "stitch": stitch}));
        let state = s.model.state();
        let joint = state.bodies.last().unwrap();
        // Half way up the frustum is 6 by 4.8, at z = 25.
        let mut found = std::collections::BTreeSet::new();
        for (x, y) in [(6.0, 0.0), (-6.0, 0.0), (0.0, 4.8), (0.0, -4.8)] {
            let at = Vec3::new(x, y, 25.0);
            for name in ["F3:face:0", "F3:face:7", "F3:strip:1of6"] {
                let on = locate_face(&state, name, at).unwrap_or_else(|| panic!("stitch {stitch}: {name} at {at:?}"));
                assert!(on.on_point && on.point.dist(at) < 1e-6, "stitch {stitch}: {:?} for {at:?}", on.point);
                assert!(joint.body.point_lies_on_face(on.face, at, 1e-6).unwrap().is_some(), "stitch {stitch}: {at:?}");
                assert_eq!(locate_face_on_body(&state, Some(&joint.name), name, at).map(|hit| hit.face), Some(on.face));
                found.insert(on.face);
            }
        }
        assert_eq!(found.len(), 4, "stitch {stitch}: a side for each place");
        for at in [Vec3::new(6.0, 4.8, 25.0), Vec3::new(20.0, 0.0, 25.0)] {
            assert!(locate_face(&state, "F3:face:0", at).is_none(), "stitch {stitch}: {at:?} says no side");
        }
        // The lower rim: a free edge of the blend alone, and the edge to Low's wall once stitched.
        let mut edges = std::collections::BTreeSet::new();
        for (wall, x, y) in [("+x", 8.0, 0.0), ("-x", -8.0, 0.0), ("+y", 0.0, 6.4), ("-y", 0.0, -6.4)] {
            let at = Vec3::new(x, y, 10.0);
            let name = if stitch { format!("F1:{wall}|F3:face:0") } else { "F3:face:0~1".to_string() };
            let on = locate_edge(joint, &name, at).unwrap_or_else(|e| panic!("stitch {stitch}: {name} at {at:?}: {e}"));
            assert!(on.on_point && on.point.dist(at) < 1e-6, "stitch {stitch}: {:?} for {at:?}", on.point);
            edges.insert(on.edge);
        }
        assert_eq!(edges.len(), 4, "stitch {stitch}: an edge for each place");
        let name = if stitch { "F1:+x|F3:face:0" } else { "F3:face:0~1" };
        for at in [Vec3::new(8.0, 6.4, 10.0), Vec3::new(20.0, 0.0, 10.0)] {
            assert!(locate_edge(joint, name, at).is_err(), "stitch {stitch}: {at:?} says no edge");
        }
        if stitch {
            assert!(locate_edge(joint, name, Vec3::new(0.0, 6.4, 10.0)).is_err(), "the edge to another wall is not the one named");
        }
    }
}

/// #38505: `coaxial-rims-blend-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --allow-errors --save`), holds two upright cylinders on the z axis, Low of radius 4 from z = 0 and
/// High of radius 18 and height 10 from z = 15, and a stitched G0 Blend Surface (Joint) from Low's top
/// rim to High's bottom one. Low's height, `Tall`, was 9.9, which built, and then 10, which leaves 5
/// between the rims: 0.69.0 refused the blend there and saved the two cylinders apart.
///
/// The blend is the cone between the rims, so the one solid is `pi 16 10 + pi 324 10 +
/// pi 5 / 3 (16 + 72 + 324)` = 12838.6 mm³, within 0.06 as the blend's rims are cubics through 40
/// steps round each circle (derived at the kernel's tests of the same blend).
///
/// The design opens as saved, the note says that Low and High came out differently, and both are kept;
/// Undo shows the one solid.
#[test]
fn a_blend_between_coaxial_rims_refused_by_0_69_0_builds_when_opened() {
    let (low, high) = (160.0 * PI, 3240.0 * PI);
    let joined = low + high + PI * 5.0 / 3.0 * (16.0 + 72.0 + 324.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/coaxial-rims-blend-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let cylinders = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        for (name, want) in [("Low", low), ("High", high)] {
            let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{when}: no {name}: {m}"));
            let got = body["volume_mm3"].as_f64().unwrap();
            assert!(rel(got, want) < 1e-9, "{when}: {name} is {got} against {want}");
        }
    };
    cylinders(&mut opened, "shown as 0.69.0 saved them");
    assert_eq!(opened.model.state().bodies.len(), 2, "0.69.0 saved the two cylinders");
    assert!(opened.model.results.iter().any(|r| r.name == "Joint" && r.error.is_some()), "0.69.0 refused the blend");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Low came out differently") && said.contains("High came out differently"), "{said}");
    cylinders(&mut opened, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert_eq!(opened.model.state().bodies.len(), 1, "one solid");
    let got = volume(&mut opened);
    assert!((got - joined).abs() < 0.06, "rebuilt: {got} against {joined}");
}
