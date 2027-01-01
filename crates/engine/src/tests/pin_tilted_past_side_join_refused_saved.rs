use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The error the step `name` was left with.
fn refusal(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}")).error.clone()
}

/// #33617: `pin-tilted-past-side-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a
/// 31 x 29 x 10 block and a pin of radius 3 and length 12 joined to it (Join pin). The pin stands 1
/// out of the top and the bottom, and its side reaches 1e-7 past the block's side at y = 29. Its tilt
/// was then changed from 0 to 8.7e-7 rad, which 0.69.0 refused to join, and it saved the two apart.
///
/// Joined, the block gains the pin's two ends, `2 * 9 pi`: the strip past the side is under 1e-6 mm³.
/// The design opens as saved, the rebuild says so and shows it joined, and Undo shows the two as saved.
#[test]
fn a_join_of_a_tilted_pin_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pin-tilted-past-side-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Block", 31.0 * 29.0 * 10.0, 6), ("Pin", 9.0 * PI * 12.0, 3)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Join pin").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Join pin"), None, "it builds now");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Block");
    holds(&mut s, "Undo: as saved", &saved);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let (rebuilt, want) = (sound_volume(&s, "Block"), 31.0 * 29.0 * 10.0 + 2.0 * 9.0 * PI);
    assert!(rel(rebuilt, want) < 1e-9, "rebuilt: {rebuilt} against {want}");
}

/// solidcore#3747: `block-past-two-rounds-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a
/// 100 x 80 x 20 slab with a curvature-continuous round of 5 along one side of its top (Side round)
/// and a round over its end (End round), and a block standing on the top (Block), from x = 1 to 50,
/// y = -20 to 38, and z = 20 to 50. The end's round was then changed from 0.5 to 3, so that the
/// block reached past where both rounds leave the top, which 0.69.0 refused to join, and it saved
/// the slab alone.
///
/// The block only stands on the slab: joined, the slab gains the block's `49 * 58 * 30 = 85260`
/// mm³, and to its 10 faces the block's top, its four sides and the part of its bottom that hangs
/// past the flat top, 16. The design opens as saved, then shows the slab joined, naming the Block
/// that builds now; Undo shows it as saved and Redo joined again.
#[test]
fn a_join_past_two_rounds_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/block-past-two-rounds-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let slab = volume(&mut s);
    holds(&mut s, "shown as saved", &[("Slab", slab, 10)]);
    assert!(refusal(&s, "Block").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Block"), None, "it builds now");
    let joined = volume(&mut s);
    assert!((joined - slab - 85260.0).abs() < 1e-2, "{joined} against {slab} and the block's 85260");
    holds(&mut s, "rebuilt", &[("Slab", joined, 16)]);
    crate::tests::rebuilt_then_undone(&mut s, &said, "Slab");
    holds(&mut s, "as saved after Undo", &[("Slab", slab, 10)]);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt again", &[("Slab", joined, 16)]);
}

/// #31189: `wedge-shallow-corner-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate 5
/// thick below z = 0 and a wedge 7 high standing on it (Join wedge). One side of the wedge runs along
/// the plate's slanted wall, 3.5e-6 lower, and the other leaves the corner the two share at 9 degrees.
/// The parameter Lift moved the wedge there from 1 below, and 0.69.0 then refused the join and saved
/// the two apart.
///
/// With `c = 4 cos 9` and `s = 4 sin 9` the wedge's section is the triangle `c s / 2`. The plate's is
/// 15.5 x 14 above y = 0 less the triangle `3.5² / 2` under its other slant, and below it a strip `s`
/// high, 12 - c long, with the triangle `c s / 2` beside it. The two bodies meet in z = 0 only, so
/// joined they hold the sum. Walls 4 long and at most 12 high taken for one within 3.5e-6 are under
/// 2e-4 mm³. The design opens as saved, the rebuild says the join builds now and shows the plate
/// joined, and Undo shows the two as saved.
#[test]
fn a_join_of_a_wedge_at_a_shared_corner_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let turn = 9.0_f64.to_radians();
    let (c, s4) = (4.0 * turn.det_cos(), 4.0 * turn.det_sin());
    let wedge = 7.0 * c * s4 / 2.0;
    let plate = 5.0 * (15.5 * 14.0 - 3.5 * 3.5 / 2.0 + (12.0 - c) * s4 + c * s4 / 2.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/wedge-shallow-corner-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", plate, 8), ("Wedge", wedge, 5)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Join wedge").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Join wedge"), None, "it builds now");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Plate");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let joined = volume(&mut s);
    assert!((joined - plate - wedge).abs() < 2e-4, "rebuilt: {joined} against {}", plate + wedge);
}

/// #38144: `intersect-turned-box-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 0.6117 mm cube `P`
/// intersected with a box `T` turned about 6e-5 rad (Combine1). 0.69.0 reported success and saved
/// the whole cube; the two share only 0.0195786.
///
/// Combine1 builds the overlap now. The design opens with the cube as it was saved, and the note
/// says that `P` came out differently. Undo shows the overlap.
#[test]
fn a_whole_cube_saved_by_0_69_0_as_an_intersection_opens_as_saved_with_a_note() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/intersect-turned-box-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 0.611_659_366_588_436_9_f64.det_powi(3), 6)];
    holds(&mut s, "shown as saved", &saved);
    assert_eq!(refusal(&s, "Combine1"), None, "0.69.0 built it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Combine1"), None, "it builds now");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let (overlap, want) = (volume(&mut s), 0.019_578_598_9);
    assert!((overlap - want).abs() <= 1e-5 * want, "rebuilt: {overlap}, want {want}");
}

/// solidcore#3747: a slab with a curvature-continuous round of 5 along one top edge and a rolling
/// round of 3 over the end beside it, and a block whose bottom is 1e-7 below the slab's top and
/// reaches past both rounds. At that depth the curve on the corner patch is part of the crossing;
/// a join that dropped it was refused. It builds in either order.
///
/// The two share a layer at most 1e-7 thick under the block, 47.51 x 80 at the most: under 4e-4 mm³.
/// Joined they hold the sum of both less that.
#[test]
fn a_block_a_hair_in_a_rounded_slab_joins_past_both_rounds() {
    for (target, tool) in [("A", "B"), ("B", "A")] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 80, "height": 20, "operation": "new", "body_name": "A"}));
        run(&mut s, "solid.fillet", json!({"edges": [[50, 80, 20]], "radius": 5, "body": "A", "type": "curvature"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 32, 20]], "radius": 3, "body": "A"}));
        let slab = volume(&mut s);
        let (length, width) = (47.509_831_891_760_83, 104.202_369_295_748_57);
        run(
            &mut s,
            "solid.box",
            json!({"corner": [2.490_168_108_239_165_3, -20, 19.999_999_9], "length": length, "width": width, "height": 30, "operation": "new", "body_name": "B"}),
        );
        run(&mut s, "solid.combine", json!({"target": target, "tools": [tool], "operation": "join"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{target}: {:?}", s.model.results);
        assert_eq!(s.model.state().bodies.len(), 1, "{target}: one body");
        let shared = slab + length * width * 30.0 - volume(&mut s);
        assert!((-1e-4..5e-4).contains(&shared), "{target}: {shared} shared");
    }
}

/// solidcore#3747, review: `tower-on-two-rounds-0.70.0.sc`, saved by SolidCraft 0.70.0, is a slab `L`
/// = 100 long, 80 x 20, with a curvature-continuous round of 5 along one side of its top and a round of
/// 2 over the end beside it, and a 40 x 40 x 15 tower joined to its top and split off again at its foot.
/// 0.70.0 left a face 0.009 long and 0.00005 wide on the slab where the two rounds meet its top: 11
/// faces, of which Measure leaves that one out. The slab built now has 10 and the same volume.
///
/// The leftover is no change of shape: the design opens without a message, and the slab follows `L`. At
/// 110 it holds 10 times its end's area more, 1594.634954566 mm² (measured by 0.70.0: 80 x 20 less the
/// corner outside the round).
#[test]
fn a_slab_saved_with_a_leftover_face_still_follows_its_length() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tower-on-two-rounds-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let slab = 159_380.092_048_157_8;
    holds(&mut s, "shown as saved", &[("A", 24_000.0, 6), ("A (1)", slab, 10)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "110 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    let longer = bodies.iter().find(|b| b["volume_mm3"].as_f64().unwrap() > 1e5).unwrap();
    let (end, v) = (longer["bbox"]["max"][0].as_f64().unwrap(), longer["volume_mm3"].as_f64().unwrap());
    assert!((end - 110.0).abs() < 1e-6, "the slab ends at {end}");
    assert!(rel(v, slab + 10.0 * 1_594.634_954_566) < 1e-9, "{v}");
}

/// #38224: `bowed-block-cut-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// `tests/step-regressions/issue_38224.step` inserted (a 45 x 58.504805 x 41.5471 block whose
/// edges bow 0.0363 off a face each) and cut from a box with a corner at (29.204, 19.425, 20.171)
/// (Combine1). The box's width and height then grew from 20 x 10 to 39.547 x 38.625, so that the
/// block's corner and three of its edges came to lie in it, which 0.69.0 refused to cut.
///
/// The box is `35.603 x 39.547 x 38.625` and the block's corner takes
/// `(45 - 29.204) x (58.504805 - 19.425) x (41.5471 - 20.171)` out of it. The bows move the
/// outlines of the cut's faces by 0.0363 at most along its nine edges in the block, two of each
/// of the corner's three lengths and those three again, `3 x 76.252`: an area under 8.31, times
/// the box's longest side 39.547, 329 mm³. The design opens as saved, the rebuild says so
/// and shows the box cut, and Undo shows the two as saved.
#[test]
fn a_cut_by_a_block_with_bowed_edges_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let whole = 35.603 * 39.547 * 38.625;
    let corner = (45.0 - 29.204) * (58.504805 - 19.425) * (41.5471 - 20.171);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bowed-block-cut-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("part", 45.0 * 58.504805 * 41.5471, 6), ("box", whole, 6)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Combine1").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Combine1"), None, "it builds now");
    crate::tests::rebuilt_then_undone(&mut s, &said, "box");
    holds(&mut s, "as saved after Undo", &saved);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let cut = volume(&mut s);
    assert!((cut - (whole - corner)).abs() < 329.0, "rebuilt: {cut} against {}", whole - corner);
}
