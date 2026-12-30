//! Rounds along an edge a hole parts in two, or almost does: designs saved by 0.69.0 and 0.70.0,
//! the hole just clear of the edge, and the hole that reaches out past the round.

use super::*;

/// The one body is the part 0.69.0 saved: 35942.56621209096 mm³ in 8 faces.
#[track_caller]
fn as_saved(s: &mut Session, when: &str) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (volume, faces) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(volume, 35942.56621209096) < 1e-9 && faces == 8, "{when}: {volume}, {faces} faces");
}

/// A box 60 x 30 x 20 with a bore of radius 0.602 through the middle of its top edge at y = 0, 20
/// degrees off that face, and a round of 1.304 mm on one of the edge's two pieces, tangent chain
/// off. 0.69.0 rounded both pieces. This build refuses the round, since it cannot stop at the end
/// of the picked piece: the design opens with the part as it was saved, and says so.
#[test]
fn a_round_over_an_unpicked_piece_saved_by_0_69_0_stays_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-both-pieces-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    as_saved(&mut s, "when opened");
    let said = s.settle_recheck(true).join(" ");
    as_saved(&mut s, "after the recheck");
    assert!(said.contains("came out differently") && said.contains("The body as it was saved is kept"), "{said}");
}

/// `round-beside-a-nicking-hole-0.69.0.sc`, saved by the 0.69.0 release CLI: a block 30 x 65 x 12
/// under z = 0 with a block 30 x 25 x 22 on it from y = 0 on, a hole of radius 1 cut from z = -3 to
/// 0.4 with its axis 0.998 from the upright wall, and a round of 3 on both pieces of the wall's
/// foot. The hole nicks the wall by 0.002, and 0.69.0 filled its mouth and 0.3 of its depth: 30 *
/// 9 (1 - pi/4) = 57.9425 of round and 0.3 pi of hole over the part's 39890.5752.
///
/// By hand the part with the hole kept is 39945.7276: 39900, less 3 pi of hole, less the nick's
/// (acos a - a sqrt(1 - a^2)) 0.4 with a = 0.998, plus 57.9425, less the hole's column through the
/// round, the integral over u from 0 to 1.998 of (3 - sqrt(9 - (3 - u)^2)) 2 sqrt(1 - (u - a)^2),
/// 2.7901. The design opens as saved, the note says that it came out differently, and Undo shows it
/// with the hole.
#[test]
fn a_round_that_filled_a_nicking_hole_in_0_69_0_keeps_it_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-beside-a-nicking-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 39949.46019571799;
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - 39945.7276).abs() < 1e-3, "rebuilt with the hole: {}", volume(&mut s));
}

/// `round-beside-a-hole-past-it-0.70.0.sc`, saved by the 0.70.0 release CLI: the same part with the
/// hole's axis 0.9 from the wall and a round of 1.6 on both pieces of the foot, so the hole reaches
/// 0.3 past the round. 0.70.0 covered the hole over its top at z = 0.4, by 0.2571. (0.69.0 refuses
/// this round, so no design it saved has it.)
///
/// By hand, as above with a = 0.9 and radius 1.6, u from 0 to 1.6: 39906.1922.
#[test]
fn a_round_that_covered_a_hole_past_it_in_0_70_0_keeps_it_open_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-beside-a-hole-past-it-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 39906.44931264863;
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as 0.70.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - 39906.1922).abs() < 1e-3, "rebuilt with the hole open: {}", volume(&mut s));
}

/// #38494, review: the part with that hole in the floor and one in the wall as well, of radius 0.6 with
/// its axis 0.8 above the floor, so 0.2 clear of the edge. Both pieces of the foot are blended.
///
/// By hand, with both holes open: 39900.2421 for a round of 1.6, 39908.7862 for one of 2, and
/// 39940.2038 for a chamfer of 2. The larger two are right or refused, as before. A round of 1.6
/// that covered the wall's hole held 39900.7183. It leaves that hole open, and may cover the floor
/// hole's top as 0.70.0 did (39900.4992).
#[test]
fn a_blend_over_a_hole_in_the_floor_never_covers_one_in_the_wall() {
    for (command, size, by_hand, most) in [
        ("solid.fillet", json!({"radius": 1.6}), 39900.2421, 39900.4992),
        ("solid.fillet", json!({"radius": 2}), 39908.7862, 39908.7862),
        ("solid.chamfer", json!({"distance": 2}), 39940.2038, 39940.2038),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -40, -12], "length": 30, "width": 65, "height": 12, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 25, "height": 22, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 3.4, "base": [8, -0.9, -3], "axis": [0, 0, 1], "operation": "cut"}));
        run(&mut s, "solid.cylinder", json!({"radius": 0.6, "height": 6, "base": [22, 5, 0.8], "axis": [0, -1, 0], "operation": "cut"}));
        let mut params = size.clone();
        params["edges"] = json!([[3.782_055_053, 0, 0], [19.217_944_947, 0, 0]]);
        if s.execute(command, &params).is_ok() {
            let built = volume(&mut s);
            assert!(built > by_hand - 1e-3 && built < most + 1e-3, "{command} {size}: {built} against {by_hand}");
        }
    }
}

/// The same part with the hole's axis 1.002 from the wall, so 0.002 clear of it: the foot is one
/// edge, and the round runs over the hole's mouth and keeps the hole open, as in 0.70.0.
///
/// By hand, as above but with no nick and radius `r`: 39900, less 3 pi, plus 30 r^2 (1 - pi/4), less
/// the integral over u from 0.002 to 2.002 of (r - sqrt(r^2 - (r - u)^2)) 2 sqrt(1 - (u - 1.002)^2).
#[test]
fn a_round_over_a_hole_just_clear_of_the_wall_keeps_the_hole() {
    for (radius, by_hand) in [(3.0, 39945.7416), (5.0, 40044.8048), (5.776, 40096.9596)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -40, -12], "length": 30, "width": 65, "height": 12, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 25, "height": 22, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 3.4, "base": [10, -1.002, -3], "axis": [0, 0, 1], "operation": "cut"}));
        run(&mut s, "solid.fillet", json!({"edges": [[3, 0, 0]], "radius": radius}));
        let built = volume(&mut s);
        assert!((built - by_hand).abs() < 1e-3, "{radius}: {built} against {by_hand}");
    }
}

/// A hole that cuts into the wall and reaches out further than the round (#38494), through the
/// whole command: the axis `off` from the wall, both pieces of the foot picked or one, and the hole
/// up to z = 0.4 in the wall or right through its top at z = 22.
///
/// By hand: 39900, less 3 pi, less (acos a - a sqrt(1 - a^2)) times the hole's height in the wall,
/// plus r^2 (1 - pi/4) times the picked length, less the hole's column through the round, as above
/// with u from 0 to r. One piece runs 10 or 20 mm to the hole's axis and meets half the column.
#[test]
fn a_round_beside_a_hole_that_reaches_past_it_leaves_the_hole_open() {
    let (left, right) = ([3, 0, 0], [25, 0, 0]);
    for (off, top, radius, picks, by_hand) in [
        (0.9, 0.4, 1.6, vec![left, right], 39906.1922),
        (0.99, 0.4, 1.6, vec![left, right], 39906.3176),
        (0.7, 0.4, 1.6, vec![left, right], 39905.9652),
        (0.9, 0.4, 1.6, vec![left], 39895.6251),
        (0.9, 0.4, 1.6, vec![right], 39901.1189),
        (0.9, 23.0, 1.6, vec![left, right], 39904.9237),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -40, -12], "length": 30, "width": 65, "height": 12, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 25, "height": 22, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 3.0 + top, "base": [10, -off, -3], "axis": [0, 0, 1], "operation": "cut"}));
        run(&mut s, "solid.fillet", json!({"edges": picks, "radius": radius}));
        let built = volume(&mut s);
        assert!((built - by_hand).abs() < 1e-3, "{off} {top} {picks:?}: {built} against {by_hand}");
    }
}
