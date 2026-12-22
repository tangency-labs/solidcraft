//! A step on a straight side of a Patch whose arcs 0.69.0 patched as samples still finds it (#36574).
use super::*;

/// `patch-half-discs-0.69.0.sc`, saved by SolidCraft 0.69.0: three half discs of radius 10, each a 3D sketch of an
/// arc and the line that closes it, patched and thickened by 2. On the straight side of each: a round of 0.5 on
/// its top edge, a chamfer of 0.5 there, and Offset Face by 1.
///
/// 0.69.0 patched each arc as its 112 samples and saved the straight side as edge 57 of 113. The exact patch has
/// two edges. Every step still finds its side, and the volumes are those of the
/// exact shapes: a slice of the half disc at `y` from the straight side is `2·√(100 − y²)` long, and `h` high where
/// the step took material away:
/// - half disc: 100π
/// - round: 100π − ∫₀^0.5 2·√(100 − y²)·(0.5 − √(0.25 − (0.5 − y)²)) dy
/// - chamfer: 100π − ∫₀^0.5 2·√(100 − y²)·(0.5 − y) dy
/// - offset: 100π + 2·∫₀¹ 2·√(100 − y²) dy = 2·(50π + √99 + 100·asin 0.1)
#[test]
fn steps_on_the_straight_side_of_a_patch_saved_by_0_69_0_find_it() {
    let volumes = |s: &mut Session| -> Vec<f64> {
        let m = run(s, "inspect.measure", json!({}));
        let mut solid: Vec<(&str, f64)> =
            m["bodies"].as_array().unwrap().iter().filter_map(|b| Some((b["name"].as_str()?, b["volume_mm3"].as_f64()?))).collect();
        solid.sort_unstable_by_key(|b| b.0);
        solid.into_iter().map(|b| b.1).collect()
    };
    let holds = |got: &[f64], want: [f64; 3], tol: f64, when: &str| {
        assert!(got.len() == 3 && got.iter().zip(want).all(|(g, w)| rel(*g, w) < tol), "{when}: {got:?} against {want:?}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-half-discs-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [313.045_240_280_148_85, 311.618_753_717_943_43, 354.146_122_063_389_1];
    holds(&volumes(&mut s), saved, 1e-9, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("no longer exists"), "{said}");
    assert!(said.contains("came out differently"), "{said}");
    holds(&volumes(&mut s), saved, 1e-9, "kept as saved");

    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "every step finds its side: {errors:?}");
    let exact = [313.086_370_272_342_55, 311.659_786_322_608_3, 354.092_498_333_423_63];
    holds(&volumes(&mut s), exact, 1e-7, "rebuilt");

    // An edit before the picks rebuilds them too.
    run(&mut s, "timeline.edit", json!({"feature": "ThickenR", "set": {"thickness": "4"}}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "after an edit: {errors:?}");
}

/// `design`, saved by SolidCraft 0.69.0, rebuilt by this build, and what its steps report.
fn reopened(design: &str) -> (Session, Vec<String>) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(design);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    run(&mut s, "edit.undo", json!({}));
    let errors = s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect();
    (s, errors)
}

/// The volume of `Body1` in `design` rebuilt, every step having worked.
fn rebuilt(design: &str) -> f64 {
    let (mut s, errors) = reopened(design);
    assert!(errors.is_empty(), "{design}: {errors:?}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Body1").unwrap();
    body["volume_mm3"].as_f64().unwrap()
}

/// `patch-slot-0.69.0.sc`: a slot of two sides 20 long and two half circles of radius 5, patched and thickened by 2,
/// with a round of 0.5 on one side's top edge and a chamfer of 1 on the other's. The samples of each half
/// circle turned more than a tangent chain follows, so each step took its side and the first sample at each end. On
/// the exact arcs, which run smoothly into the sides, the round would go all the way round and leave the chamfer no
/// edge.
///
/// Each step now takes its side alone and runs out over the half circles, `s = 5 − √(25 − x²)` in from its side's
/// line at `x` past the end:
/// - slot: 2·(200 + 25π)
/// - chamfer: 20·½ + 2·∫₀³ ½·(1 − s)² dx = 10 + 114 − 8·(6 + 12.5·asin 0.6)
/// - round: 20·0.25·(1 − π/4) + 2·∫ G(s) dx = 1.073009 + 0.101508, `G(s)` being what the round takes of a section
///   deeper than `s`, up to `s = 0.5`
#[test]
fn a_blend_on_a_side_of_a_slot_saved_by_0_69_0_stays_on_that_side() {
    let got = rebuilt("patch-slot-0.69.0.sc");
    // asin 0.6
    let angle = 0.643_501_108_793_284_4;
    let want = 2.0 * (200.0 + 25.0 * std::f64::consts::PI) - (124.0 - 8.0 * (6.0 + 12.5 * angle)) - (1.073_009_183 + 0.101_507_627);
    assert!(rel(got, want) < 1e-6, "{got} against {want}");
}

/// `patch-two-loops-0.69.0.sc`: a 40 mm square and the circle of radius 5 inside it, patched in one step as a plate
/// with a hole and a disc; the plate thickened by 2 and one side of its top rounded by 0.5. Both sheets have an edge
/// of the saved number, and the one Thicken was given is meant.
/// Volume: 2·(1600 − 25π) − 40·0.25·(1 − π/4).
#[test]
fn a_side_of_one_of_two_loops_patched_together_by_0_69_0_is_found() {
    let got = rebuilt("patch-two-loops-0.69.0.sc");
    let pi = std::f64::consts::PI;
    let want = 2.0 * (1600.0 - 25.0 * pi) - 10.0 * (1.0 - pi / 4.0);
    assert!(rel(got, want) < 1e-7, "{got} against {want}");
}

/// What a round of 0.5 takes of a square edge, per mm: 0.25·(1 − π/4).
const ROUND: f64 = 0.25 * (1.0 - std::f64::consts::FRAC_PI_4);
/// What it takes past the end of a side that runs smoothly into an arc of radius 5 (half of the slot's two ends).
const RUN_OUT: f64 = 0.101_507_627 / 2.0;

/// A plate of 40 by 20 by 2 with one corner rounded by 5.
fn plate() -> f64 {
    2.0 * (800.0 - 25.0 * (1.0 - std::f64::consts::FRAC_PI_4))
}

/// `patch-boss-round-0.69.0.sc`: the plate, patched and thickened, with a boss on it: a slot 18 by 8, 3 high. One
/// round of 0.5 on a side of the plate that runs into the rounded corner, 15 long, and on the boss's rim.
///
/// The round stays on the side of the plate, and still goes all the way round the rim, whose other three edges it
/// took by their tangent chain. Rim: 20·`ROUND` + 2π·(4·`ROUND` − 0.125·(5/6 − π/4)), its ends by Pappus.
#[test]
fn a_round_on_a_smooth_side_and_a_rim_keeps_to_the_side_and_the_whole_rim() {
    let pi = std::f64::consts::PI;
    let got = rebuilt("patch-boss-round-0.69.0.sc");
    let rim = 20.0 * ROUND + 2.0 * pi * (4.0 * ROUND - 0.125 * (5.0 / 6.0 - pi / 4.0));
    let want = plate() + 3.0 * (80.0 + 16.0 * pi) - rim - 15.0 * ROUND - RUN_OUT;
    assert!(rel(got, want) < 1e-6, "{got} against {want}");
}

/// `patch-face-side-left-0.69.0.sc`: the plate with one round of 0.5 on the whole of that side, picked as a face, and
/// on the top edge of the side across. The face's edges are its top and bottom, 15 long, and its sharp corner, 2
/// high. At each end of the corner two rounds meet in a mitre, and what both take is counted once:
/// ∫₀^0.5 (0.5 − √(0.25 − u²))² du = 5/24 − π/16.
#[test]
fn a_round_on_a_smooth_side_picked_as_a_face_stays_on_that_side() {
    let got = rebuilt("patch-face-side-left-0.69.0.sc");
    let mitre = 5.0 / 24.0 - std::f64::consts::PI / 16.0;
    let side = 32.0 * ROUND + 2.0 * RUN_OUT - 2.0 * mitre;
    let want = plate() - side - 20.0 * ROUND;
    assert!(rel(got, want) < 1e-6, "{got} against {want}");
}

/// `patch-boss-two-0.69.0.sc`: the plate and its boss with a chamfer of two distances on the same edges. The rest of
/// the rim can't be added with its distances on the right faces, so the step asks for its edges.
#[test]
fn a_chamfer_that_cannot_keep_to_its_edges_asks_for_them() {
    let (_, errors) = reopened("patch-boss-two-0.69.0.sc");
    assert!(matches!(errors.as_slice(), [e] if e.contains("no longer exists")), "{errors:?}");
}
