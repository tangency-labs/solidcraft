use super::*;
use cad_geom::det::DetMath;

/// The body's volume and the number of faces its exact body has.
fn plate(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Base").unwrap_or_else(|| panic!("no Base: {m}"));
    (body["volume_mm3"].as_f64().unwrap(), body["kernel"]["faces"].as_u64().unwrap())
}

/// #36787: `boss-from-a-leaning-hole-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --save`), is a 30 x 30 x 9 plate (Base) with a blind hole of radius 2, 1 deep, whose axis leans
/// 9e-6 rad. The hole's floor is extruded 10 and joined (Boss), and the boss's top edge is rounded
/// 0.5 (Top round). 0.70.0 left slivers of the hole's wall between the plate and the boss, 12
/// faces in all. This version takes the two walls as one and leaves none: the plate's 6 faces, the
/// boss's wall and top, and the round.
///
/// The design opens as saved, the note says the body came out differently and keeps the saved one,
/// and Undo shows the one without slivers. Its volume is the plate's 8100 and the boss's `36π`,
/// less the round's `2π(r²(R - r/2) - πr²(R - r)/4 - r³/3)`, for R = 2 and r = 0.5.
#[test]
fn a_boss_0_70_0_raised_from_a_leaning_hole_opens_as_saved_and_rebuilds_without_slivers() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boss-from-a-leaning-hole-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let pi = std::f64::consts::PI;
    let exact = 8100.0 + 36.0 * pi - 2.0 * pi * (0.25 * 1.75 - pi * 0.25 * 1.5 / 4.0 - 0.125 / 3.0);
    // (the slivers stand within the faces' tolerances of the walls, 1e-5 over the hole's 4π)
    let near = |(volume, faces): (f64, u64), want: u64, what: &str| {
        assert!((volume - exact).abs() < 2e-4 && faces == want, "{what}: {volume} vs {exact}, {faces} faces");
    };
    near(plate(&mut s), 12, "shown as 0.70.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Base came out differently") && said.contains("12 faces saved, 9 rebuilt"), "{said}");
    near(plate(&mut s), 12, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    near(plate(&mut s), 9, "the rebuild");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// A plug 1.1e-5 thinner than the blind hole it stands in, or 1.3e-5 thinner with the hole leaning,
/// joined to the block: it joins with its gap (#44039). The gap is past the distance taken as one,
/// so the plug's wall never touches the hole's.
///
/// The block is 30 x 30 x 9 = 8100 mm³ with a hole of radius `R`, 5 deep. The plug, `R - e` thick,
/// starts at the block's bottom and is `h` high, so outside the uncut block's lower 4 mm it adds
/// `h - 4` of its height: `V = 8100 - 5πR² + (h - 4)π(R - e)²`, 8099.99930982 mm³ for `R` = 2 and
/// `h` = 9, 8492.69503503 for `R` = 5 and `h` = 14. With the gap closed it would be 8100 and
/// 8492.69908170, with 6 and 8 faces. The lean of 1.2e-7 moves the hole's wall by 6e-7 at most and
/// leaves its volume but for its square. The 10 faces are the block's 6, the hole's wall and
/// ring-shaped floor, and the plug's wall and top.
#[test]
fn a_plug_a_hair_thinner_than_its_hole_joins_with_its_gap() {
    let turn = 1.873_384_168_375_521_f64;
    for (radius, thinner, lean, height) in
        [(2.0, 1.098_452_842_569_832_5e-5, 0.0, 9.0), (5.0, 1.288_096_386_366_556e-5, 1.229_795_554_821_103e-7, 14.0)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 30, "width": 30, "height": 9, "body_name": "A"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [4.0 * lean * turn.det_cos(), 4.0 * lean * turn.det_sin(), 4], "axis": [lean * turn.det_cos(), lean * turn.det_sin(), 1], "radius": radius, "height": 20, "operation": "cut", "targets": ["A"]}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": radius - thinner, "height": height, "operation": "new", "body_name": "T"}),
        );
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["T"], "operation": "join"}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let [body] = m["bodies"].as_array().unwrap().as_slice() else { panic!("{radius}: one body: {m}") };
        let plug = std::f64::consts::PI * (radius - thinner) * (radius - thinner);
        let exact = 8100.0 - 5.0 * std::f64::consts::PI * radius * radius + (height - 4.0) * plug;
        let volume = body["volume_mm3"].as_f64().unwrap();
        assert!((volume - exact).abs() < 1e-6, "{radius}: {volume} for {exact}");
        assert_eq!(body["kernel"]["faces"], 10, "{radius}: {m}");
        let state = s.model.state();
        let joined = state.bodies.iter().find(|b| b.name == "A").unwrap();
        solidcraft_kernel::check_kept(&joined.body).unwrap_or_else(|e| panic!("{radius}: {e}"));
    }
}
