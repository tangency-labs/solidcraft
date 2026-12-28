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

/// A plug 1.1e-5 thinner than the blind hole it stands in, or 1.3e-5 thinner and leaning, joined to
/// the block. Taken as one, the two walls give a body the check refuses, and kept apart one that
/// touches itself in a way no record holds. The refusal names what is wrong with the two walls, not
/// how handing the second body on failed, and the block stays as it was.
#[test]
fn a_plug_a_hair_thinner_than_its_hole_is_refused_for_its_walls() {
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
        let before = volume(&mut s);
        let refused = s.execute("solid.combine", &json!({"target": "A", "tools": ["T"], "operation": "join"})).unwrap_err().to_string();
        assert!(refused.contains("Coincident Edges") && !refused.contains("export"), "{radius}: {refused}");
        assert!((volume(&mut s) - before).abs() < 1e-9, "{radius}: the parts are as they were");
    }
}

/// #42794: a blind pocket whose round end leans 4e-6 rad into its flat side wall cuts a shallow
/// interior chord (`4e-6 <= band`) on the wall. Keeping that chord coincident with the cylinder
/// avoids a pinched grazing-cusp edge, so the cut builds to its exact volume:
/// `30 * 30 * 11 - 2 * 2 * 1 - (pi / 2) * 1^2 * 1 = 9894.42920367... mm^3` (the O(lean) wedge
/// correction is ~1.5e-8 mm^3).
#[test]
fn a_pocket_with_a_slightly_leaning_round_end_builds_to_exact_volume() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 11, "corner": [0, 0, 0], "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 3, "corner": [14, 14, 10], "operation": "cut", "targets": ["Base"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 1, "height": 3, "base": [15, 16, 10], "axis": [4e-6, 0, 1], "operation": "cut", "targets": ["Base"]}),
    );
    let exact = 30.0 * 30.0 * 11.0 - 2.0 * 2.0 * 1.0 - std::f64::consts::FRAC_PI_2;
    let (vol, faces) = plate(&mut s);
    assert_eq!(faces, 13, "expected 13 faces, got {faces}");
    assert!((vol - exact).abs() < 1e-4, "volume {vol} vs exact {exact}");
}

/// #42794 / #37440: raising the flat floor of a pocket with slightly leaning round ends upwards
/// with Join leaves no extra narrow flat strip where the round begins (11 faces in all) and a
/// fillet at the foot of the boss succeeds.
#[test]
fn a_boss_raised_from_a_leaning_round_end_pocket_leaves_no_strip_and_fillets_at_its_foot() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 8], "length": 30, "width": 30, "height": 1, "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [14, 14, 7], "length": 2, "width": 2, "height": 3, "operation": "cut", "targets": ["Base"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [15, 16, 7], "axis": [5e-6, 0, 1], "radius": 1, "height": 4, "operation": "cut", "targets": ["Base"]}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [15, 14, 7], "axis": [4e-6, 0, 1], "radius": 1, "height": 4, "operation": "cut", "targets": ["Base"]}),
    );
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 30, "height": 8, "operation": "join", "targets": ["Base"]}));
    run(&mut s, "solid.extrude", json!({"face": [15, 15, 8], "distance": 10, "operation": "join"}));
    let (_, join_faces) = plate(&mut s);
    assert_eq!(join_faces, 11, "expected 11 faces after boss join with no leftover strip, got {join_faces}");
    run(&mut s, "solid.fillet", json!({"edges": [[16, 15, 9], [14, 15, 9], [15, 17, 9], [15, 13, 9]], "radius": 0.3}));
    let (vol, _) = plate(&mut s);
    assert!(vol > 8100.0 + 9.0 * (4.0 + std::f64::consts::PI), "unexpected filleted volume {vol}");
}
