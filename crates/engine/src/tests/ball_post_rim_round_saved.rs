use super::*;

/// The one body's volume, within `within` relative of `want`.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: f64, within: f64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["closed"] == true, "{when}: {m}");
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < within, "{when}: {got} against {want}");
}

/// #39360: `ball-post-rim-round-0.71.0.sc`, saved by SolidCraft 0.71.0, is a ball of radius 20 cut
/// flat at 5 with a post of radius 3 on the flat, 1 from the rim, and a round of 2 on the rim. 0.71.0
/// left the rim sharp from the point opposite the ball's seam to the post, 48 degrees of it, and said
/// nothing.
///
/// The design opens as saved, the note says P came out differently, and Undo shows the whole rim
/// rounded. That volume is the part's before the round, `pi (2/3 20^3 + 20^2 5 - 5^3 / 3) + pi 3^2 6`,
/// less the 63.96385673449648 mm³ the round takes: the ring between the ball and the round, less
/// what lies under the post, integrated as in solidcore-ops `tests/blend.rs` (`round_into_wall`,
/// `ball_rim_taken` and `post_gives_back`).
#[test]
fn a_rim_round_0_71_0_left_partly_sharp_beside_a_post_opens_as_saved() {
    use std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-post-rim-round-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let partly_sharp = 23021.855201069684;
    holds(&mut s, "shown as saved", partly_sharp, 1e-9);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", partly_sharp, 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let before = PI * (2.0 / 3.0 * 8000.0 + 2000.0 - 125.0 / 3.0) + PI * 54.0;
    holds(&mut s, "rebuilt", before - 63.96385673449648, 1e-7);
}
