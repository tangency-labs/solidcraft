//! A round that ran on over a piece of the edge nobody picked, in a design saved by 0.69.0.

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
