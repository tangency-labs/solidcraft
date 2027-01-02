use super::*;

/// The error the step `name` was left with.
fn refusal(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}")).error.clone()
}

/// #33882: `fillet-inside-out-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 40 x 30 x 20 block with a
/// fillet of radius 50 (Rounds) on two upright edges that share no face, (40, 0) and (0, 30). 0.69.0
/// made it without a word, and the body it saved is turned inside out: it has no positive volume, so
/// it can't be measured.
///
/// Undo rebuilds the block and refuses the fillet before making a body. The same two rounds
/// as in the R58 design below already cross above (55 + √525) / 2 mm.
#[test]
fn a_fillet_0_69_0_turned_inside_out_is_refused_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-inside-out-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let inside_out = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let why = m["bodies"][0]["error"].as_str().unwrap_or_default();
        assert!(m["bodies"][0]["name"] == "Block" && why.contains("nonpositive mass or volume"), "{when}: {m}");
    };
    inside_out(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    inside_out(&mut s, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let why = refusal(&s, "Rounds").unwrap_or_default();
    assert!(why.contains("the rounds are too large for the body: they would run into each other"), "{why}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["name"] == "Block" && block["faces"] == 6, "{m}");
    assert!(rel(block["volume_mm3"].as_f64().unwrap(), 40.0 * 30.0 * 20.0) < 1e-12, "{m}");
}

/// #36665: `fillet-rounds-run-together-0.69.0.sc`, saved by SolidCraft 0.69.0, is the same block and
/// edges at radius 58. Past (55 + √525) / 2 = 38.956 the two rounds run into each other, and 0.69.0
/// saved a body of 1576.71 mm³ that is not what they leave.
///
/// The design opens as saved, the note says Block came out differently, and Undo shows the plain
/// block and the fillet refused as too large.
#[test]
fn a_fillet_0_69_0_ran_through_itself_is_refused_when_its_design_is_opened() {
    let saved_volume = 1576.7138665500725;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-rounds-run-together-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - saved_volume).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    assert!((volume(&mut s) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let why = refusal(&s, "Rounds").unwrap_or_default();
    assert!(why.contains("they would run into each other"), "{why}");
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 20.0) < 1e-12, "{}", volume(&mut s));
}

/// #39115: a 40 x 30 x 20 block with a line across its top and one down its side, both at y = 15, so
/// the edge between them is in two pieces, and a radius on that edge. The two pieces have one round,
/// which was refused as two that run into each other. By hand: 24000 less 30 (1 - π/4) r².
#[test]
fn an_edge_split_on_both_sides_is_rounded_as_one() {
    let with_lines = |side: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "Block"}));
        for (face, y) in [([20, 5, 20], 15.0), ([40, 5, 10], side)] {
            run(&mut s, "solid.split_face", json!({"faces": [face], "body": "Block", "plane": {"origin": [0, y, 0], "normal": [0, 1, 0]}}));
        }
        s
    };
    for (side, radius) in [(15.0, 1.0), (15.0, 8.0), (10.0, 1.0)] {
        let mut s = with_lines(side);
        run(&mut s, "solid.fillet", json!({"edges": [[40, 5, 20]], "radius": radius}));
        let want = 24000.0 - 30.0 * (1.0 - std::f64::consts::FRAC_PI_4) * radius * radius;
        assert!(rel(volume(&mut s), want) < 1e-9, "line at {side}, radius {radius}: {} vs {want}", volume(&mut s));
    }
}

/// `fillet-edge-split-both-sides-0.70.0.sc` and `-0.71.0.sc`, saved by those versions of SolidCraft:
/// the block above at radius 1. Each opens and is built again with nothing to say.
#[test]
fn an_edge_split_on_both_sides_that_0_70_0_and_0_71_0_rounded_opens_as_saved() {
    let want = 24000.0 - 30.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    for file in ["fillet-edge-split-both-sides-0.70.0.sc", "fillet-edge-split-both-sides-0.71.0.sc"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{file}: {said}");
        assert_eq!(refusal(&s, "Rounds"), None, "{file}");
        assert!(rel(volume(&mut s), want) < 1e-9, "{file}: {} vs {want}", volume(&mut s));
    }
}

/// #39357: a 40 x 20 block, 30 long, one long edge bevelled 5 x 5, with a line across the bevel and
/// the two faces beside it at y = -15, and a radius of 14 on both edges of the bevel. It uses the
/// bevel up, so one round of 14 is left, which was refused as two that run into each other. By hand:
/// 24000 less 30 (1 - π/4) 14². At 2 each edge keeps its own round: 23625 less both edges' `corner`.
#[test]
fn both_edges_of_a_bevel_split_by_a_line_are_rounded() {
    // what a radius takes off a corner of 135°, for each mm of it
    let corner = |r: f64| r * r * (std::f64::consts::SQRT_2 - 1.0 - std::f64::consts::FRAC_PI_8);
    let whole = |r: f64| 24000.0 - 30.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    for (radius, want) in [(2.0, 23625.0 - 60.0 * corner(2.0)), (14.0, whole(14.0))] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20], [5, 20], [0, 15]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "operation": "new", "body_name": "Block"}));
        for face in [[2.5, -14.9, 17.5], [25.0, -14.9, 20.0], [0.0, -14.9, 6.0]] {
            run(&mut s, "solid.split_face", json!({"faces": [face], "body": "Block", "plane": {"origin": [0, -15, 0], "normal": [0, 1, 0]}}));
        }
        run(&mut s, "solid.fillet", json!({"edges": [[5, -2, 20], [0, -2, 15]], "radius": radius}));
        assert!(rel(volume(&mut s), want) < 1e-9, "radius {radius}: {} vs {want}", volume(&mut s));
    }
}

/// `fillet-split-bevel-used-up-0.71.0.sc`, saved by SolidCraft 0.71.0: the block above at radius 14. It
/// opens and is built again with nothing to say.
#[test]
fn a_split_bevel_that_0_71_0_rounded_away_opens_as_saved() {
    let want = 24000.0 - 30.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 196.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-split-bevel-used-up-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{said}");
    assert_eq!(refusal(&s, "Rounds"), None);
    assert!(rel(volume(&mut s), want) < 1e-9, "{} vs {want}", volume(&mut s));
}

/// The volume 0.71.0 gave the block at radius 14 with the lines: the top's edge with the left side, met
/// as if there were no bevel, rounded past the left side's foot.
const ONE_ROUND_0_71_0: f64 = 7102.798893965624;

/// The volumes of [`rounded_beside_a_steep_bevel`] by hand, for each radius. At 10 one ball touches the top
/// and the left side and nothing of the bevel is left: 24 mm of (26 x 13 less (1 - pi/4) 100). From 14 on
/// that ball would touch the left side below its foot, and both rounds stay: 24 mm of the section whose
/// two arcs, one touching the top and the bevel's line, the other that line and the left side, meet
/// in a crease over the bevel. The section is the polygon through both ends of the arcs and the crease,
/// and the two arcs' segments.
const STEEP_BEVEL: [(f64, f64); 4] = [(10.0, 7596.95559215388), (14.0, 7583.37553771163), (18.0, 7442.58420815818), (22.0, 7278.36296335955)];

/// A 26 x 13 block, 24 long, one long edge bevelled 4 x 6, both edges of the bevel rounded with
/// `radius`. With `lines`, a line at y = -16 crosses all five faces first.
fn rounded_beside_a_steep_bevel(radius: f64, lines: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [26, 0], [26, 13], [4, 13], [0, 7]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 24, "operation": "new", "body_name": "Block"}));
    if lines {
        for face in [[13.0, -1.0, 0.0], [26.0, -1.0, 6.5], [15.0, -1.0, 13.0], [2.0, -1.0, 10.0], [0.0, -1.0, 3.5]] {
            run(&mut s, "solid.split_face", json!({"faces": [face], "body": "Block", "plane": {"origin": [0, -16, 0], "normal": [0, 1, 0]}}));
        }
    }
    run(&mut s, "solid.fillet", json!({"edges": [[4, -3, 13], [0, -3, 7]], "radius": radius}));
    s
}

/// #39728: two rounds that use up the bevel between them, with a line across it. Only one was built,
/// over the bevel, and it took the other's edge away: at 14 that left far less than both rounds do.
#[test]
fn two_rounds_that_use_up_a_split_bevel_are_both_built() {
    for (radius, want) in STEEP_BEVEL {
        for lines in [false, true] {
            let mut s = rounded_beside_a_steep_bevel(radius, lines);
            assert!(rel(volume(&mut s), want) < 1e-9, "radius {radius}, lines {lines}: {} vs {want}", volume(&mut s));
        }
    }
}

/// #39728: `fillet-split-bevel-one-round-0.71.0.sc`, saved by SolidCraft 0.71.0, is the block above with
/// the lines at radius 14, which 0.71.0 gave one round only. It opens as saved, the note says Block came
/// out differently, and Undo shows both rounds.
#[test]
fn a_split_bevel_0_71_0_gave_one_round_gets_both_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-split-bevel-one-round-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - ONE_ROUND_0_71_0).abs() < 1e-6, "shown as 0.71.0 saved it at first: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    assert!((volume(&mut s) - ONE_ROUND_0_71_0).abs() < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let want = 7583.37553771163;
    assert!(rel(volume(&mut s), want) < 1e-9, "{} vs {want}", volume(&mut s));
}

/// The volumes by hand of a 100 x 100 x 10 plate with one top edge rounded by more than its height, for
/// each radius: the ball touches the top and the bottom edge, as #30466 asks. 100 mm of the section less
/// what is between the arc, the top and the side.
const PAST_THE_SIDE: [(f64, f64); 2] = [(30.0, 93126.73062556106), (90.0, 86577.02983158565)];

/// #39728: a line across the plate cuts the bottom edge, or both edges, in two. The round ends on the
/// bottom edge as without the line; it was rolled on past it and took more than half the plate.
#[test]
fn a_round_past_a_side_with_a_line_across_it_ends_on_the_far_edge() {
    let (bottom, side, top, back) = ([50, 20, 0], [0, 20, 5], [50, 20, 10], [100, 20, 5]);
    for (radius, want) in PAST_THE_SIDE {
        for lines in [&[][..], &[bottom], &[bottom, side], &[bottom, side, top, back]] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 10, "body_name": "Plate"}));
            for face in lines {
                run(&mut s, "solid.split_face", json!({"faces": [face], "body": "Plate", "plane": {"origin": [0, 40, 0], "normal": [0, 1, 0]}}));
            }
            run(&mut s, "solid.fillet", json!({"edges": [[0, 20, 10]], "radius": radius}));
            assert!(rel(volume(&mut s), want) < 1e-9, "radius {radius}, {} lines: {} vs {want}", lines.len(), volume(&mut s));
        }
    }
}

/// #39728: `fillet-split-plate-rolled-past-0.71.0.sc`, saved by SolidCraft 0.71.0, is the plate above with
/// all four lines at radius 90. It opens as saved, the note says Plate came out differently, and Undo
/// shows the round that ends on the bottom edge.
#[test]
fn a_split_plate_0_71_0_rounded_past_its_side_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-split-plate-rolled-past-0.71.0.sc");
    let saved = 37808.086087762276;
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as 0.71.0 saved it at first: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (_, want) = PAST_THE_SIDE[1];
    assert!(rel(volume(&mut s), want) < 1e-9, "{} vs {want}", volume(&mut s));
}

/// #39728: a line that leans across the faces beside a bevel that two rounds use up. With the bevel gone
/// one ball touches the top and the left side's foot, and the volume is that of the section by hand. The
/// line on the side stopped short of the new edge and the round was trimmed at it.
#[test]
fn a_leaning_line_beside_a_used_up_bevel_changes_nothing() {
    let want = 21508.570314489723;
    for lines in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [46, 0], [46, 29], [10, 29], [0, 23]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 22, "operation": "new", "body_name": "Block"}));
        if lines {
            for face in [[23.0, -1.0, 0.0], [46.0, -1.0, 14.5], [28.0, -1.0, 29.0], [5.0, -1.0, 26.0], [0.0, -1.0, 11.5]] {
                run(
                    &mut s,
                    "solid.split_face",
                    json!({"faces": [face], "body": "Block", "plane": {"origin": [23, -13, 15], "normal": [0.06, 1, 0.013]}}),
                );
            }
        }
        run(&mut s, "solid.fillet", json!({"edges": [[10, -2, 29], [0, -2, 23]], "radius": 48}));
        assert!(rel(volume(&mut s), want) < 1e-9, "lines {lines}: {} vs {want}", volume(&mut s));
    }
}

/// #39429: `fillet-foot-ledge-0.71.0.sc`, saved by SolidCraft 0.71.0, is a block 30 x 14 x 8 with a wall
/// 8 thick and 14 high on it, which leaves a step 6 wide. Its front edge has a radius of 4 (Front) and
/// the wall's foot one of 4 (Foot). The foot's ball reaches past the 2 mm left flat and rolls on over the
/// front round. 0.71.0 let it run on level instead, up to a ledge: 6709.5868 mm³.
///
/// By hand: the ball's centre is 4 from the wall, 2 past the front round's axis and 4 + 4 from it, so it
/// is √60 - 4 above the step. The section is 224, less 16 (1 - π/4) for the front round, and the area the
/// ball leaves between the wall, the step and the front round: 6697.1370 in all.
///
/// The design opens as saved, the note says it came out differently, and Undo shows the right foot.
#[test]
fn a_foot_round_0_71_0_ended_in_a_ledge_rolls_over_the_front_round() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-foot-ledge-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 6709.5868).abs() < 1e-3, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - 6709.5868).abs() < 1e-3, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(refusal(&s, "Foot"), None);
    assert!((volume(&mut s) - 6697.1370).abs() < 1e-3, "built again: {}", volume(&mut s));
}

/// #45784: `fillet-under-a-narrow-overhang-0.79.0.sc`, saved by SolidCraft 0.79.0, is a wall 30 high with a
/// block on it that overhangs it by 6 at one end and 6.3 at the other, 24 further on. The block's lower
/// edge has a radius of 4 (Rim), and the edge where the wall meets the underside one of 4 (Foot). The ball
/// of Foot reaches past the flat left between them and rolls on over Rim. 0.79.0 let it run on level
/// instead, up to a step: 48365.4050 mm³.
///
/// By hand, with the ball of Foot against the wall and the round of Rim at every station and the volume that
/// none of them reaches integrated over the overhang: 48355.9867 (the kernel case
/// `foot-round-over-a-slanted-rim-round-1` writes it out).
///
/// The design opens as saved, the note says it came out differently, and Undo shows the right round.
#[test]
fn a_round_under_an_overhang_0_79_0_ended_in_a_step_rolls_over_the_slanted_rim() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-under-a-narrow-overhang-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 48365.4050).abs() < 1e-3, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(refusal(&s, "Foot"), None);
    assert!((volume(&mut s) - 48355.9867).abs() < 1e-3, "built again: {}", volume(&mut s));
}
