use super::*;

/// #38848: `cylinder-cut-by-a-crossing-one-a-hair-past-its-wall-0.69.0.sc`, saved by SolidCraft
/// 0.69.0: a cylinder of radius 7.006 and height 60 cut by a crossing one 3e-5 thinner that reaches
/// 3e-6 past its wall. 0.69.0 kept one of the two ends that are left. The saved part is shown as it
/// was saved, a note says it came out differently, and Undo shows it rebuilt, with both ends.
///
/// By hand: at a height `y` square to both axes each cylinder is a strip, the strips share a
/// parallelogram, and the parallelograms add up to 1951.7 of the first cylinder's 9252.1 mm3:
/// 7300.389295 is left. The end that was saved is half of it but for 0.04, by which its own cut was off.
#[test]
fn a_cylinder_that_lost_an_end_to_a_cut_a_hair_past_its_wall_saved_by_0_69_0_gets_it_back() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinder-cut-by-a-crossing-one-a-hair-past-its-wall-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum::<f64>()
    };
    let end = volume(&mut opened);
    assert!((end - 3650.234265).abs() < 1e-3, "shown as saved: {end}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - end).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - 7300.389295).abs() < 1e-3, "both ends: {rebuilt}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// #38848: a thinner cylinder whose bore ends 6.9e-8 mm inside the other's wall, so that a film that
/// thin is left. The two walls come near each other there without meeting. A gap that thin is read as
/// a touch: with the two curves kept apart there the cut was refused.
///
/// By hand: at a height `y` square to both axes each cylinder is a strip, the strips share a
/// rectangle, and the rectangles add up to 613.325521657 of the first cylinder's 4273.410326768 mm3.
#[test]
fn a_bore_that_leaves_a_film_of_7e_8_mm_is_still_cut() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, -8.786640593548242], "axis": [0, 0, 1], "radius": 8.79804, "height": 17.573281187096484,
               "operation": "new_body", "body_name": "A"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [-18.142106354380687, 5.007650516545983, -1.1108836238341582e-15], "axis": [1.0, 0, 6.123233995736766e-17],
               "radius": 3.790389414006246, "height": 36.28421270876137, "operation": "new_body", "body_name": "B"}),
    );
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "subtract"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 3660.084805).abs() < 1e-4, "{volume}");
}

/// #38848: as above with a film of 5.9e-8 mm, and the cylinder then cut in half through the film. The
/// two curves kept apart let the bore through and left a body the second cut was refused on.
///
/// By hand, as above: the cylinder's half less half of what the two share is 987.793379611 mm3.
#[test]
fn a_bore_that_leaves_a_film_of_6e_8_mm_can_be_cut_through_the_film() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, -11.121000839873048], "axis": [0, 0, 1], "radius": 9.4, "height": 22.242001679746096,
               "operation": "new_body", "body_name": "A"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [-12.23637642559987, 0.3105595960086909, -7.492619611386506e-16], "axis": [1.0, 0, 6.123233995736766e-17],
               "radius": 9.089440344569901, "height": 24.47275285119974, "operation": "new_body", "body_name": "B"}),
    );
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "subtract"}));
    run(&mut s, "solid.box", json!({"corner": [-500, -500, 0], "length": 1000, "width": 1000, "height": 500, "operation": "cut", "targets": ["A"]}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let volume: f64 = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum();
    assert!((volume - 987.793379611).abs() < 1e-4, "{volume}");
}

/// #38848: a ball and a cylinder that ends 9.5e-7 mm inside its wall. A trace of the curves they meet
/// in was turned back from the place where the walls nearly touch, and the cut was refused; every
/// version up to 0.72.0 had built it.
///
/// By hand: the cylinder's disc, summed over circles about the ball's axis, each point holding
/// `2 sqrt(R^2 - s^2)`, shares 5421.509895 of the ball's 30359.200446 mm3.
#[test]
fn a_cylinder_that_ends_1e_6_mm_inside_a_ball_is_cut_out_of_it() {
    for (operation, want) in [("subtract", 24937.690551), ("intersect", 5421.509895)] {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 19.352358771106257, "operation": "new_body", "body_name": "A"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [11.521828535977301, 0, -29.028538156659387], "axis": [0, 0, 1], "radius": 7.830529289934579,
                   "height": 58.057076313318774, "operation": "new_body", "body_name": "B"}),
        );
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": operation}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let volume: f64 = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum();
        assert!((volume - want).abs() < 1e-4, "{operation}: {volume}");
    }
}
