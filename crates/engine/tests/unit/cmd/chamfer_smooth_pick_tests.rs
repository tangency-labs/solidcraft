//! #25628: a chamfer whose picks take a round's edge with the face it runs into beside edges
//! that can be chamfered skips that edge with a note. The round here follows a closed spline,
//! where solidcore's proof of smoothness is undecided, so the pick went to the blend, which
//! refused the whole chamfer ("the edge has no blend edge use").
use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The notch's chamfers take off 0.0836 mm³: the section 0.4 × 0.198 / 2 = 0.0396 mm² along the
/// 0.48 back edge and, at each side, along 0.04 of the top, the quarter round (by Pappus
/// (0.2 − 0.198 / 3)·π/2) and 0.3 down the wall, and a mitre of 0.198 × 0.4² / 3 at each inner
/// corner. The outline bulges past the notch's walls by 3.35e-4 mm at the chamfers' far rails,
/// which moves that by less than 1e-4 mm³.
#[test]
fn a_rounds_edge_on_a_spline_rim_is_skipped_beside_a_notchs_edges() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"name": "Outline", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    let rim = [[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [0.0, -110.0], [329.0, -65.7]];
    run(&mut s, "sketch.spline.fit_point", json!({"periodic": true, "points": rim}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 1, "operation": "new", "body_name": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, -110, 1]], "radius": 0.2}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 0.48, "width": 0.48, "height": 0.5, "corner": [-0.24, 89.76, 0.5], "operation": "cut", "targets": ["Part"]}),
    );
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Part"]}))["bodies"][0]["volume_mm3"].as_f64().expect("a volume");
    let before = volume(&mut s);
    let notch = [[0.0, 89.76, 1.0], [-0.24, 89.88, 1.0], [0.24, 89.88, 1.0]];
    let picks = [&[[0.0, -110.0, 1.0]][..], &notch].concat();
    let out = run(&mut s, "solid.chamfer", json!({"edges": picks, "distance": 0.4, "distance2": 0.198}));
    let warnings = out.to_string();
    assert!(warnings.contains("1 edge skipped: its faces meet tangentially") && warnings.contains("(0, -110, 1)"), "{warnings}");
    let a = 0.4 * 0.198 / 2.0;
    let side = a * (0.04 + (0.2 - 0.198 / 3.0) * std::f64::consts::FRAC_PI_2 + 0.3);
    let want = a * 0.48 + 2.0 * side + 2.0 * 0.198 * 0.4 * 0.4 / 3.0;
    let took = before - volume(&mut s);
    assert!((took - want).abs() < 1e-4, "took {took}, expected {want}");
}

/// `variable-fillet-knife-edge-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI:
/// #32976's crossing-cylinder knife edge rounded with a 3:1 variable fillet (`0.15 -> 0.05 mm`,
/// saved volume `30.455676612157376 mm³`). Opened now with `blend-variable-extension-pinch-and-chain.txt`
/// active, the recheck rebuilds the round to the same volume (within `1e-9 mm³`), keeps it
/// without reporting that it came out differently, and matches the fresh build.
#[test]
fn a_variable_fillet_on_the_knife_edge_saved_by_0_69_0_open_and_rechecks_as_saved() {
    let saved_volume = 30.455676612157376;
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Part"]}))["bodies"][0]["volume_mm3"].as_f64().expect("a volume");

    let mut fresh = crate::session();
    run(&mut fresh, "solid.box", json!({"length": 8, "width": 10, "height": 8, "corner": [2, 10, 2], "body_name": "Part"}));
    run(&mut fresh, "solid.cylinder", json!({"radius": 18, "height": 20, "origin": [0, 0, 0], "axis": [0, 0, 1], "operation": "intersect"}));
    run(&mut fresh, "solid.cylinder", json!({"radius": 18, "height": 20, "origin": [0, 0, 0], "axis": [1, 0, 0], "operation": "cut"}));
    run(
        &mut fresh,
        "solid.fillet",
        json!({"body": "Part", "edges": [[6.09, 16.94, 6.09]], "type": "variable", "radius": 0.15, "radius2": 0.05, "start": [10, 15, 10]}),
    );
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() < 1e-9, "fresh build matches 0.69.0 volume: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-fillet-knife-edge-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let shown = volume(&mut opened);
    assert!((shown - saved_volume).abs() < 1e-9, "shown as 0.69.0 saved it at first: {shown}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "unchanged 3:1 knife-edge round should not warn: {said:?}");
    assert!((volume(&mut opened) - now).abs() < 1e-9, "recheck keeps unchanged volume: {} vs {now}", volume(&mut opened));
}

/// The knife edge between crossing cylinders of radius 14 and 18, 0.1 to 0.3 mm, that 0.69.0
/// rounds and #32976's longer run-on alone refused: still the round it was.
#[test]
fn a_knife_edge_0_69_0_rounds_is_rounded_the_same() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [4, 2, 1], "length": 5, "width": 14, "height": 12, "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 14, "height": 30, "operation": "intersect", "targets": ["Part"]}));
    run(&mut s, "solid.cylinder", json!({"base": [-1, 0, 0], "axis": "X", "radius": 18, "height": 30, "operation": "cut", "targets": ["Part"]}));
    run(
        &mut s,
        "solid.fillet",
        json!({"body": "Part", "edges": [[6.3, 12.502399769644226, 12.949517365523706]], "type": "variable", "radius": 0.1, "radius2": 0.3, "start": [9, 10.723805294763608, 14.45683229480096]}),
    );
    let b = run(&mut s, "inspect.measure", json!({"bodies": ["Part"]}))["bodies"][0].clone();
    let volume = b["volume_mm3"].as_f64().expect("a volume");
    // 0.69.0's own volume and faces
    assert!((volume - 0.3109844699970844).abs() < 1e-7 && b["faces"] == 5, "{b}");
}

/// #32976: a post's rim cut by two notches, one of its arcs rounded 0.073 to 0.084 (at 0.47 of
/// the way) to 0.05 mm. The proof of that round leaves dozens of its spans open at first and all
/// closed one halving later, so it must not be given up for how many it starts from. The round
/// takes off (1 - π/4) r² along the arc, up to 1 % less for the section's centroid lying inside
/// the rim.
#[test]
fn a_notched_rim_with_a_middle_radius_is_rounded() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 15, "height": 20, "body_name": "Part"}));
    for x in [-26, 9] {
        run(&mut s, "solid.box", json!({"corner": [x, -1, 17], "length": 17, "width": 2, "height": 5, "operation": "cut", "targets": ["Part"]}));
    }
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Part"]}))["bodies"][0]["volume_mm3"].as_f64().expect("a volume");
    let before = volume(&mut s);
    run(
        &mut s,
        "solid.fillet",
        json!({"body": "Part", "edges": [[2.726840737290609, -14.750062358968263, 20]], "type": "variable", "radius": 0.073, "radius2": 0.05, "mid": [[0.47, 0.084]], "start": [-14.966629547095765, -1, 20]}),
    );
    let took = before - volume(&mut s);
    // the mean of r² where r runs straight from a to b
    let mean = |a: f64, b: f64| (a * a + a * b + b * b) / 3.0;
    let r2 = 0.47 * mean(0.073, 0.084) + 0.53 * mean(0.084, 0.05);
    let pi = std::f64::consts::PI;
    // the arc from one notch to the other: a half turn less the notches' 1 mm at each end
    let arc = 15.0 * (pi - 2.0 * (1.0_f64 / 15.0).det_asin());
    let along = (1.0 - pi / 4.0) * r2 * arc;
    assert!(took < along && took > 0.99 * along, "took {took}, {along} along the rim");
}

/// `variable-fillet-half-bores-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI (0.70.0
/// builds the same): two 60 × 40 × 10 mm blocks, each with half a bore cut into a long side, the
/// bore's top rim rounded from its picked half. 0.69.0 rounded only the picked edge of both, with
/// a warning.
///
/// "Kept" (bore radius 14, 1.5 to 0.05 mm) still cannot be rounded round its whole rim, so it
/// stays the round it was, and opening it says nothing of it. "Whole rim" (radius 18, 0.5 to
/// 0.1 mm) is now rounded all along, so it is shown as saved and said to come out differently;
/// Undo shows it rebuilt. The whole rim's round takes off the section (1 - π/4) r² along π·18 mm,
/// r² averaging (0.5² + 0.5·0.1 + 0.1²) / 3: 1.254 mm³, and up to 1 % more for the section's
/// centroid lying outside the rim.
#[test]
fn half_bores_saved_by_0_69_0_keep_their_round_or_say_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-fillet-half-bores-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume =
        |s: &mut Session, body: &str| run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["volume_mm3"].as_f64().expect("a volume");
    let (kept, whole) = (20915.242677600327, 18909.60592777759);
    let shown = [volume(&mut opened, "Kept"), volume(&mut opened, "Whole rim")];
    assert!((shown[0] - kept).abs() < 1e-6 && (shown[1] - whole).abs() < 1e-6, "shown as 0.69.0 saved them: {shown:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Whole rim came out differently"), "{said}");
    assert!(!said.contains("Kept"), "{said}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = [volume(&mut opened, "Kept"), volume(&mut opened, "Whole rim")];
    assert!((rebuilt[0] - kept).abs() < 1e-6, "{rebuilt:?}");
    let pi = std::f64::consts::PI;
    let took = 60.0 * 40.0 * 10.0 - pi * 18.0 * 18.0 / 2.0 * 10.0 - rebuilt[1];
    let along = (1.0 - pi / 4.0) * (0.5 * 0.5 + 0.5 * 0.1 + 0.1 * 0.1) / 3.0 * pi * 18.0;
    assert!(took > along && took < 1.01 * along, "took {took}, {along} along the rim");
}

/// `chamfer-post-seam-0.67.1.sc` was saved by the SolidCraft 0.67.1 release CLI: the rounded bar
/// (`-25..25 × -10..10 × 0..10` with R10 end cylinders) joined to a height-20 R10 post extruded
/// from a sketch circle and turned −90° about z so its cylinder seam lies on the `y = −10` cusp,
/// chamfered 1 mm on the four top edges (`tangent_chain: false`), when the seam wrapped the
/// tangent end rib the long way (#33623): 16234.139541423 mm³ (15 faces). Opened now, the rebuild
/// says the post came out differently and keeps it as saved; Undo shows it rebuilt at
/// 16230.653924441 mm³ (11 faces).
#[test]
fn a_chamfer_at_a_post_seam_saved_by_0_67_1_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-post-seam-0.67.1.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let measure = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Post"]}));
        let b = &m["bodies"][0];
        (b["volume_mm3"].as_f64().expect("volume"), b["faces"].as_u64().expect("faces"))
    };
    let (saved_vol, saved_faces) = measure(&mut opened);
    assert!((saved_vol - 16234.139541423).abs() < 1e-3 && saved_faces == 15, "shown as 0.67.1 saved it: {saved_vol} ({saved_faces} faces)");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Post came out differently"), "{said}");
    let (kept_vol, kept_faces) = measure(&mut opened);
    assert!((kept_vol - 16234.139541423).abs() < 1e-3 && kept_faces == 15, "kept as saved: {kept_vol} ({kept_faces} faces)");
    run(&mut opened, "edit.undo", json!({}));
    let (rebuilt_vol, rebuilt_faces) = measure(&mut opened);
    assert!((rebuilt_vol - 16230.653924441).abs() < 1e-3 && rebuilt_faces == 11, "rebuilt: {rebuilt_vol} ({rebuilt_faces} faces)");
}

/// The wedge of #39433 (`examples/regressions/chamfer_along_a_patched_rim.json`) with `command` on
/// `edges` of its rim: the volume and the number of faces it comes out with.
fn on_the_patched_rim(s: &mut Session, command: &str, edges: &[[f64; 3]], sizes: &Value) -> (f64, usize) {
    let mut params = json!({"body": "B10", "edges": edges});
    for (key, value) in sizes.as_object().unwrap() {
        params[key] = value.clone();
    }
    run(s, command, params);
    let body = s.model.state().body("B10").unwrap().body.clone();
    let made = (solidcraft_kernel::measure(&body).unwrap().volume, body.face_count());
    run(s, "edit.undo", json!({}));
    made
}

/// #39433: a chamfer along a tangent chain, flat wall, patched wall, flat wall, over a flat and a
/// patched floor. Its second foot leaves the patched floor for that floor's extension 1.2e-4 mm
/// before the end of the patched wall, where the chamfer turns by 2 degrees at 0.45 mm and more
/// above: too near the end for an edge of its own, so the face was cut short of its end there and
/// the chamfer refused from 0.4509 mm to under 2 mm.
///
/// The volumes: what a chamfer of distance d takes off, over d squared, falls smoothly with d.
/// SolidCraft 0.72.0 builds 0.2, 0.3, 0.45, 2 and 2.5 mm, which take 22.48165, 22.38788, 22.25713,
/// 21.37723 and 21.21342 times d squared off the wedge's 32060.93591 mm^3; the volumes between
/// are the polynomial's through those five.
#[test]
fn a_chamfer_along_a_patched_rim_builds_between_the_sizes_that_did() {
    let mut s = crate::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../../examples/regressions/chamfer_along_a_patched_rim.json")).unwrap()).unwrap();
    // The report's pick: one edge, the tangent chain taken with it.
    let pick = [[199.64, 1.4, -19.0]];
    for (distance, want, within) in [
        (0.45, 32056.42884, 1e-4),
        (0.4509, 32056.41095, 1e-3),
        (0.47, 32056.02298, 1e-3),
        (0.6, 32052.96652, 1e-3),
        (1.0, 32039.0737, 5e-3),
        (1.5, 32012.358, 2e-2),
        (2.0, 31975.42701, 1e-4),
    ] {
        let (volume, faces) = on_the_patched_rim(&mut s, "solid.chamfer", &pick, &json!({"distance": distance}));
        assert!((volume - want).abs() < within, "{distance} mm: {volume} for {want}");
        assert_eq!(faces, 19, "{distance} mm");
    }
    // Two distances, and a distance and an angle, refused too: the volumes follow the same way from
    // 0.2 to 0.7 and 2.4 to 3 times 0.8 x 0.6 mm, and from 0.09 to 0.252 mm at 60 degrees.
    for (sizes, want) in [(json!({"distance": 0.8, "distance2": 0.6}), 32050.31378), (json!({"distance": 0.36, "angle": 60}), 32055.9318)] {
        let (volume, faces) = on_the_patched_rim(&mut s, "solid.chamfer", &pick, &sizes);
        assert!((volume - want).abs() < 1e-3, "{sizes}: {volume} for {want}");
        assert_eq!(faces, 19, "{sizes}");
    }
    // Part of the chain, three edges picked one by one: refused at 0.6 mm too, and built up to
    // 0.45 mm. Its volume follows from the ones at 0.1 to 0.4 mm the same way.
    let middle = [[199.63968, 5.49858, -19.0], [202.47505, 20.18541, -16.25163], [203.81821, 34.93566, -13.43503]];
    let (volume, _) = on_the_patched_rim(&mut s, "solid.chamfer", &middle, &json!({"distance": 0.6, "tangent_chain": false}));
    assert!((volume - 32054.6603).abs() < 2e-3, "{volume}");
    // The chain's first three edges, built before, and the fillets on the report's pick, as 0.72.0
    // makes them.
    let first = [[199.63968, 1.83286, -19.0], [199.63968, 5.49858, -19.0], [202.47505, 20.18541, -16.25163]];
    let (volume, _) = on_the_patched_rim(&mut s, "solid.chamfer", &first, &json!({"distance": 0.6, "tangent_chain": false}));
    assert!((volume - 32054.307917).abs() < 1e-4, "{volume}");
    for (radius, want) in [(0.5, 32058.492204), (1.0, 32051.341684)] {
        let (volume, faces) = on_the_patched_rim(&mut s, "solid.fillet", &pick, &json!({"radius": radius}));
        assert!((volume - want).abs() < 1e-4, "a round of {radius} mm: {volume} for {want}");
        assert_eq!(faces, 19, "a round of {radius} mm");
    }
}

/// #40416: the chamfer of #39433 at 3 mm. Where the flat wall's chamfer runs on into the patched
/// wall's, the two are one surface, and the edge between them is a line slanting across it. At one
/// station the surface runs on 5 percent faster, and the line turned by 1.4 degrees there: refused
/// at 2.97, 3 and 3.1 mm, and at 3.1 mm on three edges of the chain. 2.9 mm built before.
///
/// The volumes follow as in #39433's test from sizes SolidCraft 0.72.0 builds: the whole chain
/// from 2.75, 2.85, 2.95, 3.3, 3.4 and 3.5 mm, its three edges from 2.5 to 3 and 3.2 to 3.6 mm.
#[test]
fn a_chamfer_whose_neighbours_meet_across_a_change_of_speed_builds() {
    let mut s = crate::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../../examples/regressions/chamfer_along_a_patched_rim.json")).unwrap()).unwrap();
    let pick = [[199.64, 1.4, -19.0]];
    for (distance, want, within) in [(2.9, 31883.396573, 1e-4), (2.97, 31874.86103, 1e-3), (3.0, 31871.1418, 1e-3), (3.1, 31858.4792, 2e-3)] {
        let (volume, faces) = on_the_patched_rim(&mut s, "solid.chamfer", &pick, &json!({"distance": distance}));
        assert!((volume - want).abs() < within, "{distance} mm: {volume} for {want}");
        assert_eq!(faces, 19, "{distance} mm");
    }
    let middle = [[199.63968, 5.49858, -19.0], [202.47505, 20.18541, -16.25163], [203.81821, 34.93566, -13.43503]];
    let (volume, _) = on_the_patched_rim(&mut s, "solid.chamfer", &middle, &json!({"distance": 3.1, "tangent_chain": false}));
    assert!((volume - 31903.05505).abs() < 1e-3, "{volume}");
}

/// #40417: the chamfer of #39433 from 2.55 to 2.69 mm and at 2.72 mm. Two faults met there. The chamfer
/// was cut one knot past its turn, which stayed just inside the face. And where the two chamfers of
/// #40416 are one surface, their crossing was traced back and forth, up to 676 points: the edge is the
/// line drawn on one and proved on the other, as at 2.5 and 2.75 mm.
///
/// The volumes follow as in #39433's test from 2.51, 2.54, 2.71, 2.73, 2.75 and 2.9 mm, which
/// SolidCraft 0.72.0 builds; they give 2.52 and 2.53 mm, which it builds too, to 1e-6 mm^3.
#[test]
fn a_chamfer_whose_neighbours_are_one_surface_at_their_edge_builds() {
    let mut s = crate::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../../examples/regressions/chamfer_along_a_patched_rim.json")).unwrap()).unwrap();
    let pick = [[199.64, 1.4, -19.0]];
    for (distance, want) in [
        (2.54, 31924.148562),
        (2.55, 31923.087565),
        (2.56, 31922.022515),
        (2.57, 31920.953411),
        (2.58, 31919.880253),
        (2.6, 31917.721773),
        (2.62, 31915.547073),
        (2.64, 31913.356149),
        (2.66, 31911.149),
        (2.69, 31907.807849),
        (2.71, 31905.560126),
        (2.72, 31904.430176),
    ] {
        let (volume, faces) = on_the_patched_rim(&mut s, "solid.chamfer", &pick, &json!({"distance": distance}));
        assert!((volume - want).abs() < 1e-4, "{distance} mm: {volume} for {want}");
        assert_eq!(faces, 19, "{distance} mm");
    }
}
