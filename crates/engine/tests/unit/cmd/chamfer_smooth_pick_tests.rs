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

/// The bar of #36264 at scale `s`, as its script builds it: a `50 × 20 × 10` box from
/// `(-25, -10, 0)` and R10 cylinders 10 high at `(±25, 0, 0)` joined in one Combine, then a R10
/// post 20 high at `(25, 0, 0)` turned `turn` degrees about its own axis with Move and joined in a
/// second Combine; `op` with `params` on the two top rims, the left end arc and the post's foot,
/// `tangent_chain: false` unless `chain`. The volume and the face count, or the refusal.
fn post_joined_second(s: f64, turn: f64, op: &str, params: Value, chain: bool) -> Result<(f64, u64), String> {
    post_joined_second_picked(s, turn, op, params, chain, &[[0.0, -10.0, 10.0], [0.0, 10.0, 10.0], [-35.0, 0.0, 10.0], [15.0, 0.0, 10.0]])
}

/// [`post_joined_second`] on the edges through `picks`, points at scale 1.
fn post_joined_second_picked(s: f64, turn: f64, op: &str, params: Value, chain: bool, picks: &[[f64; 3]]) -> Result<(f64, u64), String> {
    let mut x = crate::session();
    run(
        &mut x,
        "solid.box",
        json!({"corner": [-25.0 * s, -10.0 * s, 0], "length": 50.0 * s, "width": 20.0 * s, "height": 10.0 * s, "body_name": "Part"}),
    );
    run(&mut x, "solid.cylinder", json!({"base": [-25.0 * s, 0, 0], "radius": 10.0 * s, "height": 10.0 * s, "body_name": "CL"}));
    run(&mut x, "solid.cylinder", json!({"base": [25.0 * s, 0, 0], "radius": 10.0 * s, "height": 10.0 * s, "body_name": "CR"}));
    run(&mut x, "solid.combine", json!({"target": "Part", "tools": ["CL", "CR"]}));
    run(&mut x, "solid.cylinder", json!({"base": [25.0 * s, 0, 0], "radius": 10.0 * s, "height": 20.0 * s, "body_name": "Post"}));
    if turn != 0.0 {
        run(&mut x, "solid.move", json!({"bodies": ["Post"], "axis": [0, 0, 1], "origin": [25.0 * s, 0, 0], "angle": turn}));
    }
    run(&mut x, "solid.combine", json!({"target": "Part", "tools": ["Post"]}));
    let mut p = params;
    p["edges"] = json!(picks.iter().map(|q| q.map(|c| c * s)).collect::<Vec<_>>());
    p["body"] = json!("Part");
    if !chain {
        p["tangent_chain"] = json!(false);
    }
    x.execute(op, &p).map_err(|e| e.to_string())?;
    let m = run(&mut x, "inspect.measure", json!({"bodies": ["Part"]}));
    let b = &m["bodies"][0];
    Ok((b["volume_mm3"].as_f64().expect("volume"), b["faces"].as_u64().expect("faces")))
}

/// #36264: a chamfer or round beside a round post joined in a second Combine does not depend on
/// where the post's cylinder seam lies. Turned 90 degrees the post's seam (the Cylinder tool's,
/// at 35.13 degrees, turned to 125.13) ends on the foot inside the corner where the `y = 10` rim
/// runs tangentially into the foot: the 1 mm chamfer came out at 16234.145561 mm³ with 15 faces,
/// the 1 × 0.5 chamfer at 16258.666745, the 2 mm chamfer, the rounds and the part at 1/50 were
/// refused. Each now builds the unturned post's solid; the 1 mm chamfer is #33623's
/// 16230.653924441 mm³ with 11 faces, with and without its tangent chain.
#[test]
fn a_blend_beside_a_post_joined_in_a_second_combine_ignores_its_seam() {
    let same = |s: f64, op: &str, params: Value, chain: bool| {
        let unturned = post_joined_second(s, 0.0, op, params.clone(), chain).unwrap_or_else(|e| panic!("{op} {params} at scale {s}, unturned: {e}"));
        for turn in [90.0, 180.0] {
            let got = post_joined_second(s, turn, op, params.clone(), chain);
            assert!(
                got.as_ref().is_ok_and(|&(v, f)| (v - unturned.0).abs() <= 1e-7 * unturned.0 && f == unturned.1),
                "{op} {params} at scale {s}, turned {turn}: {got:?}, unturned {unturned:?}"
            );
        }
        unturned
    };
    let (v, faces) = same(1.0, "solid.chamfer", json!({"distance": 1}), false);
    assert!((v - 16230.653924441).abs() < 1e-4 && faces == 11, "{v} ({faces} faces)");
    let (v, faces) = same(1.0, "solid.chamfer", json!({"distance": 1}), true);
    assert!((v - 16230.653924441).abs() < 1e-4 && faces == 11, "with its tangent chain: {v} ({faces} faces)");
    same(1.0, "solid.chamfer", json!({"distance": 1, "distance2": 0.5}), false);
    same(1.0, "solid.chamfer", json!({"distance": 2}), false);
    same(1.0, "solid.fillet", json!({"radius": 1}), false);
    same(1.0, "solid.fillet", json!({"radius": 2}), false);
    same(1.0 / 50.0, "solid.chamfer", json!({"distance": 0.02}), false);
}

/// #36264: a chamfer of the post's foot and only one top rim does not depend on the post's seam
/// either: the bar's 7 faces and one for each edge at every turn. Beside the `y = 10` rim turned
/// 60 to 80 degrees, and beside the `y = -10` one turned 200 and 220, 0.70.0 refused it; turned 90
/// or 180 it gave a part with 11 faces, 1.7 mm³ larger at 1 mm.
#[test]
fn a_chamfer_of_a_post_foot_and_one_rim_ignores_the_post_seam() {
    for params in [json!({"distance": 1}), json!({"distance": 2}), json!({"distance": 1, "distance2": 0.5})] {
        for (y, turns) in [(10.0, [60.0, 70.0, 80.0, 90.0, 180.0]), (-10.0, [150.0, 180.0, 190.0, 200.0, 220.0])] {
            let build =
                |turn: f64| post_joined_second_picked(1.0, turn, "solid.chamfer", params.clone(), false, &[[0.0, y, 10.0], [15.0, 0.0, 10.0]]);
            let unturned = build(0.0).unwrap_or_else(|e| panic!("{params}, rim y = {y}, unturned: {e}"));
            assert_eq!(unturned.1, 9, "{params}, rim y = {y}, unturned");
            for turn in turns {
                let got = build(turn);
                assert!(
                    got.as_ref().is_ok_and(|&(v, f)| (v - unturned.0).abs() <= 1e-7 * unturned.0 && f == unturned.1),
                    "{params}, rim y = {y}, turned {turn}: {got:?}, unturned {unturned:?}"
                );
            }
        }
    }
}

/// #36264: a 1 mm fillet of a top rim and the foot of a post as wide as the bar, on its middle at
/// (10, 0), with the tangent chain: the foot is rounded all the way round, so there is no gap to
/// turn the post's seam into. 0.70.0 builds it unturned and refuses it turned 30 degrees; turned
/// 60 it gives 16262.35726 mm³ with 21 faces, which every turn gives now.
#[test]
fn a_fillet_of_a_post_foot_on_the_middle_of_a_bar_builds_at_every_turn() {
    for turn in [0.0, 30.0, 60.0, 90.0, 180.0] {
        let mut x = crate::session();
        run(&mut x, "solid.box", json!({"corner": [-25, -10, 0], "length": 50, "width": 20, "height": 10, "body_name": "Part"}));
        run(&mut x, "solid.cylinder", json!({"base": [-25, 0, 0], "radius": 10, "height": 10, "body_name": "CL"}));
        run(&mut x, "solid.cylinder", json!({"base": [25, 0, 0], "radius": 10, "height": 10, "body_name": "CR"}));
        run(&mut x, "solid.combine", json!({"target": "Part", "tools": ["CL", "CR"]}));
        run(&mut x, "solid.cylinder", json!({"base": [10, 0, 0], "radius": 10, "height": 20, "body_name": "Post"}));
        if turn != 0.0 {
            run(&mut x, "solid.move", json!({"bodies": ["Post"], "axis": [0, 0, 1], "origin": [10, 0, 0], "angle": turn}));
        }
        run(&mut x, "solid.combine", json!({"target": "Part", "tools": ["Post"]}));
        x.execute("solid.fillet", &json!({"body": "Part", "edges": [[-15, 10, 10], [0, 0, 10]], "radius": 1}))
            .unwrap_or_else(|e| panic!("turned {turn}: {e}"));
        let m = run(&mut x, "inspect.measure", json!({"bodies": ["Part"]}));
        let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().expect("volume"), m["bodies"][0]["faces"].as_u64().expect("faces"));
        assert!((v - 16262.357258).abs() < 1e-4 && f == 21, "turned {turn}: {v} ({f} faces)");
    }
}

/// #37331: a post whose seam ends on its foot a hair past the point where the `y = 10` rim runs
/// tangentially into it (54.88 to 55.49 degrees), or the `y = -10` rim (234.8), blends as the
/// unturned post does. The seam's end lies within the tolerance of the rim there, 2.6e-5 mm off
/// it at 55 degrees and full size, and the second Combine has the rim and the foot meet in it:
/// every blend was refused, with and without the tangent chain.
#[test]
fn a_blend_beside_a_post_whose_seam_ends_a_hair_past_the_rim_ignores_it() {
    for (op, size, second) in [
        ("solid.chamfer", 1.0, None),
        ("solid.chamfer", 1.0, Some(0.5)),
        ("solid.chamfer", 2.0, None),
        ("solid.fillet", 1.0, None),
        ("solid.fillet", 2.0, None),
    ] {
        for (s, turns) in [(1.0, [54.9, 55.0, 234.8]), (1.0 / 50.0, [54.9, 55.4, 234.5])] {
            let mut params = if op == "solid.fillet" { json!({"radius": size * s}) } else { json!({"distance": size * s}) };
            if let Some(d) = second {
                params["distance2"] = json!(d * s);
            }
            let unturned =
                post_joined_second(s, 0.0, op, params.clone(), false).unwrap_or_else(|e| panic!("{op} {params} at scale {s}, unturned: {e}"));
            for turn in turns {
                for chain in [false, true] {
                    let got = post_joined_second(s, turn, op, params.clone(), chain);
                    assert!(
                        got.as_ref().is_ok_and(|&(v, f)| (v - unturned.0).abs() <= 1e-6 * unturned.0 && f == unturned.1),
                        "{op} {params} at scale {s}, turned {turn}, tangent chain {chain}: {got:?}, unturned {unturned:?}"
                    );
                }
            }
        }
    }
}

/// #37331: the second Combine leaves the bar's 7 faces and its closed-form volume, 50 x 20 x 10
/// and two discs of radius 10, 10 high, wherever the post's seam ends. Turned 54.97 to 55 degrees
/// the seam runs 1.5e-5 to 2.5e-5 mm beside the bar's flat side, and a strip of that side 0.02 mm
/// wide was left as a face of its own.
#[test]
fn a_post_whose_seam_runs_beside_the_bars_side_leaves_no_strip() {
    for turn in [0.0, 54.9, 54.97, 54.98, 55.0, 55.01, 56.0] {
        let mut x = crate::session();
        run(&mut x, "solid.box", json!({"corner": [-25, -10, 0], "length": 50, "width": 20, "height": 10, "body_name": "Part"}));
        run(&mut x, "solid.cylinder", json!({"base": [-25, 0, 0], "radius": 10, "height": 10, "body_name": "CL"}));
        run(&mut x, "solid.cylinder", json!({"base": [25, 0, 0], "radius": 10, "height": 10, "body_name": "CR"}));
        run(&mut x, "solid.combine", json!({"target": "Part", "tools": ["CL", "CR"]}));
        run(&mut x, "solid.cylinder", json!({"base": [25, 0, 0], "radius": 10, "height": 20, "body_name": "Post"}));
        if turn != 0.0 {
            run(&mut x, "solid.move", json!({"bodies": ["Post"], "axis": [0, 0, 1], "origin": [25, 0, 0], "angle": turn}));
        }
        run(&mut x, "solid.combine", json!({"target": "Part", "tools": ["Post"]}));
        let m = run(&mut x, "inspect.measure", json!({"bodies": ["Part"]}));
        let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().expect("volume"), m["bodies"][0]["faces"].as_u64().expect("faces"));
        let want = 10_000.0 + 2.0 * std::f64::consts::PI * 100.0 * 10.0;
        assert!((v - want).abs() < 1e-3 && f == 7, "turned {turn}: {v} ({f} faces), expected {want} (7 faces)");
    }
}
