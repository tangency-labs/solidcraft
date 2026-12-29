//! A design saved by 0.70.0 with a fillet that ends on an earlier concave round. 0.70.0 lengthened
//! that round by a separate spline face; it is one cylinder now, and the shape is the same.

use super::*;
use solidcraft_math::det::DetMath;

/// Opens a fixture as the app does.
fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The volume of `Block`, summed over its height by the midpoint rule. It is 40 deep in y and 65 long
/// in x. Its front runs from (y 0, z 9) to (3, 29) and straight up to z 65; the `Cove`, radius 3,
/// rounds the corner between them: with `d = atan(0.15)` the angle they meet at, it touches the
/// upright `3 tan(d / 2)` above the corner, level with its own axis at y = 0. Above z = 29 only the
/// first 30 mm of the length are left, a hole of radius 2 goes through their 37 mm of depth, and
/// `Round`, radius 4, fills the corner behind them as far as the front.
fn block() -> f64 {
    let tan = 0.15_f64;
    // tan(d / 2) = (sqrt(1 + tan² d) - 1) / tan d, and cos d = 1 / sqrt(1 + tan² d)
    let slant = (1.0 + tan * tan).sqrt();
    let touch = 3.0 * (slant - 1.0) / tan;
    let front = |z: f64| {
        let up = z - 29.0 - touch;
        if up >= 0.0 {
            3.0
        } else if z <= 29.0 - touch / slant {
            tan * (z - 9.0)
        } else {
            (9.0 - up * up).sqrt()
        }
    };
    let steps = 200_000;
    let sum = |from: f64, to: f64| {
        let h = (to - from) / f64::from(steps);
        (0..steps).map(|i| 40.0 - front(from + (f64::from(i) + 0.5) * h)).sum::<f64>() * h
    };
    let da = PI / 2.0 / f64::from(steps);
    let round: f64 = (0..steps)
        .map(|i| {
            let (sin, cos) = ((f64::from(i) + 0.5) * da).det_sin_cos();
            (4.0 - 4.0 * cos) * (40.0 - front(33.0 - 4.0 * sin)) * 4.0 * cos * da
        })
        .sum();
    65.0 * sum(9.0, 29.0) + 30.0 * sum(29.0, 65.0) - 4.0 * PI * 37.0 + round
}

/// The block has the volume `want`, and so many faces, `splines` of them neither flat nor round.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: f64, faces: u64, splines: u64) {
    let m = run(s, "inspect.measure", json!({"bodies": ["Block"]}));
    let b = &m["bodies"][0];
    let got = (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap(), b["face_types"]["other"].as_u64().unwrap_or(0));
    assert!(rel(got.0, want) < 1e-7 && (got.1, got.2) == (faces, splines), "{when}: {got:?} against {want}, {faces}, {splines}");
}

/// `fillet-ends-on-round-0.70.0.sc` opens as it was saved, with 13 faces, one a spline. The note says
/// the block came out differently, and Undo shows it with 12 faces, none a spline, and the same volume.
///
/// Test change (r45, behaviour decision 97): scx proves the two bodies the same solid, divided otherwise. So the
/// rebuilt one is shown with nothing said and nothing to undo.
#[test]
fn a_fillet_that_ends_on_a_round_saved_by_0_70_0_opens_as_saved_and_rebuilds_with_one_cylinder() {
    let want = block();
    let mut s = opened("fillet-ends-on-round-0.70.0.sc");
    holds(&mut s, "shown as saved", want, 13, 1);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "the same solid: {said}");
    assert!(s.execute("edit.undo", &json!({})).is_err(), "nothing was kept as saved");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", want, 12, 0);
}

/// The strip `name` has the area `want`.
#[track_caller]
fn strip(s: &mut Session, when: &str, name: &str, want: f64) {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    let got = m["bodies"][0]["area_mm2"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-7, "{when}: {name} is {got}, not {want}");
}

/// `fillet-ends-on-round-strips-0.70.0.sc`: later steps on edges that are one edge now. The upright
/// front meets the round in one line, which the spline face split in two: 30 mm up to where the
/// corner is, and the piece above the fillet. `Fin` is a strip 1 wide on the first and `Stub` on the
/// second. Both open as they were saved and are said to come out differently; Undo shows both on the
/// whole line. (A fillet can't be picked there: the faces meet smoothly, and 0.70.0 refused it too.)
///
/// Test change (r45, behaviour decision 97): the block is proved the same solid, so only the strips are said.
#[test]
fn strips_on_edges_the_spline_face_split_saved_by_0_70_0_open_as_saved() {
    // The line lies `touch` above z = 29, where the fillet of radius 4 is this wide.
    let touch = 3.0 * ((1.0_f64 + 0.15 * 0.15).sqrt() - 1.0) / 0.15;
    let over_fillet = 4.0 - (16.0 - (4.0 - touch) * (4.0 - touch)).sqrt();
    let mut s = opened("fillet-ends-on-round-strips-0.70.0.sc");
    strip(&mut s, "shown as saved", "Fin", 30.0);
    strip(&mut s, "shown as saved", "Stub", over_fillet);
    let said = s.settle_recheck(true).join(" ");
    for body in ["Fin", "Stub"] {
        assert!(said.contains(&format!("{body} came out differently")), "{body}: {said}");
    }
    assert!(!said.contains("Block"), "the block is the same solid: {said}");
    strip(&mut s, "kept as saved", "Fin", 30.0);
    strip(&mut s, "kept as saved", "Stub", over_fillet);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    strip(&mut s, "rebuilt", "Fin", 30.0 + over_fillet);
    strip(&mut s, "rebuilt", "Stub", 30.0 + over_fillet);
}

/// Saving the recipe must rebuild the same smooth bridge for R>r. The volumes follow from the
/// sections, as derived in solidcore-ops' `a_round_larger_than_the_tip_builds_on_a_hollow_wall`
/// and `a_hollow_wall_round_below_the_tip_radius_keeps_its_volume`. The smooth bridge has one
/// floor pole and two side seams: 10 faces, 21 edges and 13 vertices, as derived there.
#[test]
fn a_hollow_wall_round_recipe_saves_and_rebuilds_with_its_smooth_bridge() {
    for (tip_radius, radius, expected) in [
        (3.0, 2.9, 6_403.770_871_987_862),
        (3.0, 3.1, 6_389.628_359_071_7),
        (3.0, 4.0, 6_313.909_336_079_8),
        (3.0, 6.0, 6_083.044_071_684_0),
        (1.0, 2.0, 6_536.270_273_449_8),
        (1.0, 4.0, 6_387.124_794_220_8),
    ] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({
                "corner": [0, 0, 0], "length": 20, "width": 50, "height": 10, "body_name": "Block"
            }),
        );
        run(
            &mut s,
            "sketch.create",
            json!({
                "name": "Hollow", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}
            }),
        );
        run(&mut s, "sketch.circle.center", json!({"center": [20, 55], "radius": 25}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({
                "sketch": "Hollow", "distance": 10, "operation": "cut", "targets": ["Block"]
            }),
        );
        run(&mut s, "solid.fillet", json!({"name": "Tip", "edges": [[0, 40, 5]], "radius": tip_radius}));
        run(&mut s, "solid.fillet", json!({"name": "Bottom", "edges": [[0, 20, 0]], "radius": radius}));
        let measure = |s: &mut Session, when: &str| {
            let measured = run(s, "inspect.measure", json!({"bodies": ["Block"]}));
            let body = &measured["bodies"][0];
            let volume = body["volume_mm3"].as_f64().unwrap();
            assert_eq!(body["closed"].as_bool(), Some(true), "{when}: {body}");
            assert_eq!(body["faces"].as_u64(), Some(10), "{when}: {body}");
            assert!((volume - expected).abs() < 1e-3, "{when}: r={tip_radius}, R={radius}, V={volume}");
            if radius > tip_radius {
                let counts = &body["kernel"];
                assert_eq!(counts["faces"].as_u64(), Some(10), "{when}: {counts}");
                assert_eq!(counts["edges"].as_u64(), Some(21), "{when}: {counts}");
                assert_eq!(counts["vertices"].as_u64(), Some(13), "{when}: {counts}");
            }
            volume
        };
        let before = measure(&mut s, "before saving");
        let saved = s.doc.to_json();
        let mut back = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!(back.model.results.iter().all(|r| r.error.is_none()), "{:?}", back.model.results);
        let kinds = |s: &Session| s.doc.features.iter().map(|f| f.kind.clone()).collect::<Vec<_>>();
        assert_eq!(kinds(&back), kinds(&s));
        let rebuilt = measure(&mut back, "rebuilt");
        assert!((rebuilt - before).abs() < 1e-3, "r={tip_radius}, R={radius}: {before} -> {rebuilt}");
    }
}

/// tangency-labs/solidcore#3771: `inside-corner-round-0.73.0.sc` is a plate 10 thick with an inside
/// corner rounded R12.5; in `inside-corner-round-moved-wall-0.73.0.sc` Offset Face then moves the
/// wall y = 40 out by 1, which makes the round again. 0.73.0 left the round's tolerance on an end
/// face, so the face's edges were kept at it too, not only the round's four. The kernel's result
/// version builds both designs again on open, with the plate's own tolerance on the end faces: the
/// same body, so nothing is said and the design is not changed.
///
/// The outline (0, 0), (60.8, 0), (60.8, 44), (30, 40), (0, 40) holds 2493.6, the moved one, whose
/// corner is at (37.7, 41), 2527.45. Each turns by a, tan a = 4 / 30.8, at the corner, where the
/// round fills R^2 (tan(a / 2) - a / 2).
///
/// Test change: main also counts the loose edges of the body as 0.73.0 saved it, solidcore's own
/// stored tolerances, which scx's reader doesn't take over. Of the body built again it asks for the
/// round's four exactly; scx may hold those closer as well, so here no more than the four are loose.
#[test]
fn an_inside_corner_s_round_saved_by_0_73_0_is_built_again_with_the_plate_s_tolerance() {
    let a = 4.0_f64.det_atan2(30.8);
    let round = 10.0 * 12.5 * 12.5 * ((a / 2.0).det_tan() - a / 2.0);
    for (file, plate) in [("inside-corner-round-0.73.0.sc", 24_936.0), ("inside-corner-round-moved-wall-0.73.0.sc", 25_274.5)] {
        let want = plate + round;
        let mut s = opened(file);
        // the edges at the round's tolerance, four times the plate's 2e-5 (Offset Face alone leaves
        // the moved wall's edges beside its corners at twice the plate's, with or without a round)
        let is = |s: &mut Session, when: &str| {
            let m = run(s, "inspect.measure", json!({}));
            let b = &m["bodies"][0];
            assert!((b["volume_mm3"].as_f64().unwrap() - want).abs() < 1e-7, "{file}, {when}: {b} against {want}");
            assert_eq!((b["faces"].as_u64(), b["edges"].as_u64(), b["vertices"].as_u64()), (Some(8), Some(18), Some(12)), "{file}, {when}: {b}");
            let body = &s.model.state().bodies[0].body;
            (0..body.edge_count()).filter(|&e| body.edge_tolerance(e).unwrap() > 6e-5).count()
        };
        is(&mut s, "shown as saved");
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{file}, the same plate: {said:?}");
        assert!(is(&mut s, "built again") <= 4, "{file}: the round's own edges");
        run(&mut s, "timeline.compute_all", json!({}));
        assert!(is(&mut s, "computed anew") <= 4, "{file}: the round's own edges");
    }
}
