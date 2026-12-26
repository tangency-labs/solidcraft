use super::*;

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
