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

/// `ball-post-whole-rim-round-0.71.0.sc`: a smaller ball of the same kind, whose whole rim 0.71.0
/// did round, in seven faces, with the radius from the parameter `rim`. It builds again as the
/// same seven faces, so nothing is said and the design is not marked changed, and with `rim` at
/// eight tenths the body follows. Both volumes are the part's before the round, 69.48246874900997
/// mm³, less what the round takes, integrated as above: 0.18344782037 and 0.11349716030 mm³.
///
/// Test change (r45, behaviour decision 144): scx splits no face where only a seam crosses it, so the
/// rebuild has the part's own five: the ball, the flat, the round, and the post's side and top.
#[test]
fn a_rim_round_0_71_0_built_whole_beside_a_post_rebuilds_and_follows_its_radius() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-post-whole-rim-round-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let whole = 69.29902092863531;
    holds(&mut s, "shown as saved", whole, 1e-10);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, "built again", whole, 1e-10);
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["faces"], 5, "{m}");
    run(&mut s, "parameters.change", json!({"name": "rim", "expression": "0.286635769 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "with a smaller round", 69.3689715887092, 1e-10);
}
