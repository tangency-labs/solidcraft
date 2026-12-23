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
