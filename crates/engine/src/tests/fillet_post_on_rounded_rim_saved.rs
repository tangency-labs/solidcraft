//! #43150: a post on a disc whose rim is rounded, the post's foot rounded a little larger than the post
//! is high. SolidCraft 0.75.0 built it, 0.76.0 refused it, and Reduce there made the round too small.
use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

fn open(file: &str) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// The volumes are by hand: the section between post, disc, the rim's round and the ball, turned about
/// the axis. A post 4.5 mm high takes a foot round of up to 4.6875 mm here, one 4 mm high 4.0833 mm.
#[test]
fn a_post_0_75_0_rounded_beside_a_rounded_rim_opens_and_changes() {
    let (mut s, said) = open("fillet-post-on-rounded-rim-0.75.0.sc");
    assert!(!said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 3_391.177_744).abs() < 1e-3, "as saved: {got}");
    for (name, text, want) in
        [("R", "4.68 mm", 3_396.021_599), ("R", "4.541 mm", 3_387.594_9), ("R", "4.03 mm", 3_356.186_394), ("H", "4 mm", 3_279.217_4)]
    {
        run(&mut s, "parameters.change", json!({"name": name, "expression": text}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-3, "{name} = {text}: {got}, want {want}");
    }
}

/// A design keeps the size Reduce once gave it, 3.5 mm. With another radius asked for it is worked out
/// again: a disc of radius 12 with a post of radius 8.5, 4 mm high, takes 4.0357 mm by hand, and
/// Reduce makes it 4.035 mm. 0.76.0 did so up to about 4.23 mm asked for and gave 3.5 mm above.
#[test]
fn reduce_finds_the_largest_foot_round_a_post_takes() {
    let (mut s, said) = open("fillet-post-foot-reduced-0.76.0.sc");
    assert!(!said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 5_132.738_078).abs() < 1e-3, "as saved: {got}");
    for text in ["4.2 mm", "4.4 mm", "4.8 mm"] {
        run(&mut s, "parameters.change", json!({"name": "R", "expression": text}));
        let got = volume(&mut s);
        assert!((got - 5_177.300_251).abs() < 1e-3, "{text} asked for: {got}");
    }
}
