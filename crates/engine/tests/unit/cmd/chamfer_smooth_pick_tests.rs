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

/// #43051: a rod of radius `r`, 30 long, joined with a block as wide, its straight walls `r` from the
/// middle and running tangentially into the rod, up to y = 25. The ends are at z = 0 and -30.
fn rod_with_a_block(r: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "operation": "new", "direction": "negative", "body_name": "Main"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -30], "x_dir": [-1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [-r, 0], "end": [r, 0]}));
    for ends in [[[-r, 0.0], [-r, 25.0]], [[-r, 25.0], [r, 25.0]], [[r, 25.0], [r, 0.0]]] {
        run(&mut s, "sketch.line", json!({"points": ends}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "operation": "join", "direction": "negative"}));
    s
}

/// The volume of [`rod_with_a_block`]: half a disc and a rectangle 2r × 25, 30 long.
fn whole(r: f64) -> f64 {
    30.0 * (std::f64::consts::FRAC_PI_2 * r * r + 50.0 * r)
}

fn main_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({"bodies": ["Main"]}))["bodies"][0]["volume_mm3"].as_f64().expect("a volume")
}

/// What `command` with `size`, picked at `picks`, takes off [`rod_with_a_block`], and its warning.
fn taken(r: f64, command: &str, size: &Value, picks: &[[f64; 3]]) -> (f64, Value) {
    let mut s = rod_with_a_block(r);
    let mut p = size.clone();
    p["edges"] = json!(picks);
    let reply = run(&mut s, command, p);
    (whole(r) - main_volume(&mut s), reply["warning"].clone())
}

/// #43051: a pick at a corner where a flat wall runs into the rod takes a sharp edge, never the
/// join of the two, whichever corner it is. At (r, 0, 0) it took the join, which was skipped with
/// a warning: with r = 20 the 1 mm chamfer took off 20 mm³ and the 1 mm fillet 8.584.
///
/// A size of 1 runs along 50 + 2r of straight edges and the half circle of the rod. The chamfer's
/// section is 1/2, its centroid 1/3 in, and at each of the two square corners a pyramid of 1/3 is
/// taken only once: 75.225662 for r = 20. The fillet's section is 1 − π/4, its centroid
/// (10 − 3π) / (12 − 3π) in, and at a corner the square of its depth, over the height, is taken once:
/// ∫ (1 − √(1 − u²))² du = 5/3 − π/2.
#[test]
fn a_pick_where_a_flat_wall_runs_into_a_rod_takes_the_sharp_edge() {
    let pi = std::f64::consts::PI;
    for r in [20.0, 12.0, 8.5] {
        let straight = 50.0 + 2.0 * r;
        let chamfer = straight / 2.0 + pi * (r - 1.0 / 3.0) / 2.0 - 2.0 / 3.0;
        let section = 1.0 - pi / 4.0;
        let fillet = section * (straight + pi * (r - (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi))) - 2.0 * (5.0 / 3.0 - pi / 2.0);
        if r == 20.0 {
            assert!((chamfer - 75.225662).abs() < 1e-6 && (fillet - 32.45566).abs() < 1e-5, "{chamfer} {fillet}");
        }
        let mut picks = vec![[r, 0.0, 0.0], [-r, 0.0, 0.0], [r, 0.0, -30.0], [-r, 0.0, -30.0]];
        if r == 20.0 {
            // the issue's other two: a millionth of a millimetre up the wall, and its middle
            picks.extend([[r, 1e-6, 0.0], [r, 12.5, 0.0]]);
        }
        for at in picks {
            let both = [at, [0.0, 25.0, at[2]]];
            for (command, size, want) in [
                ("solid.chamfer", json!({"distance": 1, "tangent_chain": true}), chamfer),
                ("solid.fillet", json!({"radius": 1, "tangent_chain": true}), fillet),
            ] {
                let (took, warning) = taken(r, command, &size, &both);
                assert!(warning.is_null(), "r {r}, {command} at {at:?}: {warning}");
                assert!((took - want).abs() < 1e-4, "r {r}, {command} at {at:?}: took {took}, expected {want}");
            }
        }
    }
}

/// #43051: every kind of blend picks its edges the same way: each takes as much at the corner that
/// went wrong as at its mirror image, and says as much.
#[test]
fn every_blend_takes_the_sharp_edge_at_the_end_of_a_tangent_join() {
    let top = [0.0, 25.0, 0.0];
    for (command, size) in [
        ("solid.chamfer", json!({"distance": 1, "distance2": 2, "tangent_chain": true})),
        ("solid.chamfer", json!({"distance": 1, "angle": "30 deg", "tangent_chain": true})),
        ("solid.fillet", json!({"radius": 1, "type": "curvature", "tangent_chain": true})),
        ("solid.fillet", json!({"radius": 1, "fit": "reduce", "tangent_chain": true})),
    ] {
        let [(right, says), (left, said)] = [20.0, -20.0].map(|x| taken(20.0, command, &size, &[[x, 0.0, 0.0], top]));
        assert!((right - left).abs() < 1e-3 && right > 25.0, "{command} {size}: {right} at x = 20, {left} at x = -20");
        assert_eq!(says, said, "{command} {size}");
    }
    let [(right, _), (left, _)] = [20.0, -20.0].map(|x| {
        let law = json!({"radius": 1, "radius2": 2, "type": "variable", "start": [x, 25, 0], "tangent_chain": true});
        taken(20.0, "solid.fillet", &law, &[[x, 0.0, 0.0]])
    });
    assert!((right - left).abs() < 1e-3 && right > 25.0, "variable: {right} at x = 20, {left} at x = -20");
}

/// A pick inside the join, away from its ends, still means the join: alone it is refused as
/// smooth, beside another edge it is skipped with a warning.
#[test]
fn a_pick_inside_a_tangent_join_is_still_smooth() {
    let mut s = rod_with_a_block(20.0);
    let inside = [20.0, 0.0, -15.0];
    for (command, size) in [("solid.chamfer", "distance"), ("solid.fillet", "radius")] {
        let mut p = json!({"edges": [inside]});
        p[size] = json!(1);
        let e = s.execute(command, &p).unwrap_err().to_string();
        assert!(e.contains("the edge at (20.000, 0.000, -15.000) is smooth: its faces meet tangentially"), "{command}: {e}");
    }
    let (took, warning) = taken(20.0, "solid.chamfer", &json!({"distance": 1, "tangent_chain": true}), &[inside, [0.0, 25.0, 0.0]]);
    assert!((took - 20.0).abs() < 1e-4, "took {took}");
    assert!(warning.as_str().is_some_and(|w| w.contains("1 edge skipped: its faces meet tangentially")), "{warning}");
}

/// #43051, designs saved before: each pick is saved with its edge's name. A chamfer saved with the
/// join's name keeps to it, with the warning it had, and comes out as it was. One saved without
/// names is found by its point, so it takes the sharp edge now.
#[test]
fn a_saved_chamfer_keeps_the_join_it_names() {
    let mut s = rod_with_a_block(20.0);
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0], [0, 25, 0]], "distance": 1, "tangent_chain": true}));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let opened = |change: &dyn Fn(&mut Value)| {
        let mut design = saved.clone();
        let chamfer = design["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "chamfer").expect("the chamfer");
        change(chamfer);
        let mut s = crate::session_new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
        let took = whole(20.0) - main_volume(&mut s);
        (took, run(&mut s, "timeline.inspect", json!({"feature": "Chamfer1"}))["warning"].clone())
    };
    // As 0.76.0 saves it.
    let (took, warning) = opened(&|f| {
        f["edge_names"][0] = json!("F2:side:c1|F4:side:l1");
        f["edge_refs"][0]["dir"] = json!([0, 0, 1]);
    });
    assert!((took - 20.0).abs() < 1e-4, "named: took {took}");
    assert!(warning.as_str().is_some_and(|w| w.contains("1 edge skipped")), "{warning}");
    let (took, warning) = opened(&|f| {
        f.as_object_mut().unwrap().remove("edge_names");
    });
    assert!((took - 75.225662).abs() < 1e-4, "without names: took {took}");
    assert!(warning.is_null(), "{warning}");
}

/// #43051: a T-spline blends nothing, so a tangent join is an edge like any other to it. In place of
/// the block's flat wall at x = 20 it meets the join at y = z = 0 and just short of it, 0.00002 mm down
/// the join, where a sharp edge is within a pick's tie too: the join keeps the continuity given to
/// it, as in 0.76.0, whether it is given as the face is replaced or after.
#[test]
fn a_tspline_takes_the_tangent_join_at_its_end() {
    let named = |s: &mut Session, feature: &Value| run(s, "timeline.inspect", json!({"feature": feature})).to_string();
    let (key, join) = ("\"edge_name\":", "\"edge_name\":\"F2:side:c1|F4:side:l1\"");
    let wall = json!([20, 12, -15]);
    for z in [0.0, -0.00002, -15.0] {
        let mut s = rod_with_a_block(20.0);
        let orders = json!([{"edge": [20.0, 0.0, z], "order": "g0"}]);
        let made = run(&mut s, "surface.tspline.replace", json!({"face": wall, "orders": orders, "spans": 2}));
        let kept = named(&mut s, &made["feature"]);
        assert!(kept.contains(join) && kept.matches(key).count() == 1, "replaced, z = {z}: {kept}");

        let mut s = rod_with_a_block(20.0);
        let made = run(&mut s, "surface.tspline.replace", json!({"face": wall, "spans": 2}));
        run(&mut s, "surface.tspline.edge_order", json!({"feature": made["feature"], "edge": [20.0, 0.0, z], "order": "g0"}));
        let kept = named(&mut s, &made["feature"]);
        assert!(kept.contains(join) && kept.matches(key).count() == 1, "ordered after, z = {z}: {kept}");
    }
}
