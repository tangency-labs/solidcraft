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

/// The volume of body `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap();
    body["volume_mm3"].as_f64().unwrap()
}

/// The volume of `Body1` in `design` rebuilt, every step having worked.
fn rebuilt(design: &str) -> f64 {
    rebuilt_body(design, "Body1")
}

/// The volume of body `name` in `design` rebuilt, every step having worked.
fn rebuilt_body(design: &str, name: &str) -> f64 {
    let (mut s, errors) = reopened(design);
    assert!(errors.is_empty(), "{design}: {errors:?}");
    volume_of(&mut s, name)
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

/// `patch-slot-end-0.69.0.sc`: a slot of two sides 30 long and two half circles of radius 5, patched and thickened by 2,
/// with a round of 0.5 on the top edge of its left end. 0.69.0 rounded that end alone. It saved the end as edge 1, and
/// the exact end is edge 1 too: the round still has to be kept from running on along the sides.
///
/// Volume: 2·(300 + 25π) less the round along a half circle, π·(5·`ROUND` − 0.125·(5/6 − π/4)) by Pappus.
#[test]
fn a_round_on_an_end_whose_number_does_not_change_stays_on_that_end() {
    let got = rebuilt("patch-slot-end-0.69.0.sc");
    let pi = std::f64::consts::PI;
    let want = 2.0 * (300.0 + 25.0 * pi) - pi * (5.0 * ROUND - 0.125 * (5.0 / 6.0 - pi / 4.0));
    assert!(rel(got, want) < 1e-6, "{got} against {want}");
    let doc = solidcraft_doc::format::read(&fixture_text("patch-slot-end-0.69.0.sc")).unwrap();
    assert_eq!(picks(&serde_json::to_string(&doc).unwrap()), picks(&fixture_text("patch-slot-end-0.69.0.sc")), "the same number");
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
    assert!(matches!(errors.as_slice(), [e] if e.contains("a side of `Patch1`") && e.contains("select the rest of those outlines")), "{errors:?}");
}

/// A boss that cuts the smooth side of a patch in two leaves the half that was rounded on that side.
///
/// - `patch-side-boss-0.69.0.sc`: the plate with a block of 4 by 4 by 6 across its side, from the bottom of the plate
///   up, and a round of 0.5 on the 13 mm between the block and the rounded corner. The edge's name lists the edges
///   beside it, one of them the patch's. The block adds 4·4·6 − 4·2·2 = 80.
/// - `patch-side-two-steps-0.69.0.sc`: the slot of 20 with a block of 4 by 4 by 6 across one side, from 1 up, which adds
///   96 − 8 = 88, a round of 0.5 on the left 8 mm of that side and a chamfer of 0.5 on the right 8 mm, whose names end
///   in their number along the side. Past the end of the side the chamfer takes
///   ∫ ½·(0.5 − s)² dx = 0.147462735, `s = 5 − √(25 − x²)`, up to `s = 0.5`. A round all the way round would leave the
///   chamfer no edge.
#[test]
fn a_blend_on_half_of_a_side_a_boss_cuts_in_two_stays_on_that_half() {
    let got = rebuilt_body("patch-side-boss-0.69.0.sc", "T");
    let want = plate() + 80.0 - 13.0 * ROUND - RUN_OUT;
    assert!(rel(got, want) < 1e-7, "boss: {got} against {want}");

    let got = rebuilt_body("patch-side-two-steps-0.69.0.sc", "T");
    let slot = 2.0 * (200.0 + 25.0 * std::f64::consts::PI);
    let want = slot + 88.0 - (8.0 * ROUND + RUN_OUT) - (8.0 * 0.125 + 0.147_462_735);
    assert!(rel(got, want) < 1e-7, "two steps: {got} against {want}");
}

/// Split Face cuts the same side of the plate in two pieces that touch, and one is picked: 0.69.0 rounded both, the
/// one by the tangent chain of the other, and so does this build. The side is 35 long.
///
/// - `patch-side-split-0.69.0.sc`: a round of 0.5 on one piece's top edge
/// - `patch-side-split-face-0.69.0.sc`: a round of 0.4 on one piece picked as a face, so on the side's top and
///   bottom edge. It takes 0.16·(1 − π/4) per mm, and 0.029099287 past the end of the side.
#[test]
fn a_round_on_a_piece_of_a_split_side_takes_the_whole_side() {
    let got = rebuilt_body("patch-side-split-0.69.0.sc", "T");
    let want = plate() - 35.0 * ROUND - RUN_OUT;
    assert!(rel(got, want) < 1e-7, "edge: {got} against {want}");

    let got = rebuilt_body("patch-side-split-face-0.69.0.sc", "T");
    let want = plate() - 2.0 * (35.0 * 0.16 * (1.0 - std::f64::consts::FRAC_PI_4) + 0.029_099_287);
    assert!(rel(got, want) < 1e-7, "face: {got} against {want}");
}

/// `patch-side-split-two-0.69.0.sc`: a chamfer of two distances on one piece of that split side. The other piece can't
/// be added with its distances on the right faces, so the step asks for its edges and does not leave half the side
/// sharp.
#[test]
fn a_chamfer_that_cannot_take_the_whole_split_side_asks_for_its_edges() {
    let (_, errors) = reopened("patch-side-split-two-0.69.0.sc");
    assert!(matches!(errors.as_slice(), [e] if e.contains("a side of `Patch1`") && e.contains("select the rest of those outlines")), "{errors:?}");
}

/// `patch-two-slots-0.69.0.sc`: two such slots, each patched and thickened in steps of its own, and one round of 0.5
/// on a side of both. The round stays on the two sides: each slot is 2·(200 + 25π) less 20·`ROUND` and both ends.
#[test]
fn one_round_on_the_sides_of_two_patches_stays_on_both() {
    let (mut s, errors) = reopened("patch-two-slots-0.69.0.sc");
    assert!(errors.is_empty(), "{errors:?}");
    let want = 2.0 * (200.0 + 25.0 * std::f64::consts::PI) - 20.0 * ROUND - 2.0 * RUN_OUT;
    for name in ["Body1", "Body2"] {
        let got = volume_of(&mut s, name);
        assert!(rel(got, want) < 1e-6, "{name}: {got} against {want}");
    }
}

/// `patch-rolled-sketch-0.69.0.sc` and `patch-suppressed-0.69.0.sc`: the half disc with its round, saved rolled back to
/// just after the sketch, and saved with the Patch suppressed. Neither shows the patch when it opens, and the round
/// still finds its side once the design is brought back.
#[test]
fn a_design_saved_rolled_back_or_with_the_patch_suppressed_finds_its_side() {
    for (design, command, params) in [
        ("patch-rolled-sketch-0.69.0.sc", "timeline.roll_to_end", json!({})),
        ("patch-suppressed-0.69.0.sc", "timeline.suppress", json!({"feature": "Patch", "suppressed": false})),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(design);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s.settle_recheck(true);
        run(&mut s, command, params);
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{design}: {errors:?}");
        let got = volume_of(&mut s, "Body1");
        assert!(rel(got, 313.086_370_272_342_55) < 1e-7, "{design}: {got}");
    }
}

/// `patch-joint-0.69.0.sc`: a block that slides on the straight side of the half disc, each in a component of its own.
/// The joint finds the side: it holds the block to its one direction, where it was, from the moment the design
/// opens, and moves it by what it is driven. The model 0.69.0 saved has another face by the side's new number (a sample
/// of the arc, 10 away), so it is not shown before the rebuild; kept after it, the joint is on the side still.
#[test]
fn a_joint_on_the_straight_side_of_a_patch_saved_by_0_69_0_finds_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-joint-0.69.0.sc");
    let centre = |s: &mut Session| -> Vec<f64> {
        let m = run(s, "inspect.measure", json!({}));
        let block = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Body2").unwrap();
        block["center_of_mass"].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect()
    };
    let apart = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt();
    // As a window opens it, and as a script does.
    for windowed in [true, false] {
        let mut s = Session::default();
        if windowed {
            s.open_stale = Some(Box::new(|_| {}));
        }
        let opened = run(&mut s, "doc.open", json!({"path": path}));
        for settled in [false, true] {
            if settled {
                s.settle_recheck(true);
            }
            let joints = run(&mut s, "joint.list", json!({}));
            assert_eq!(joints["errors"], json!([]), "windowed {windowed}, settled {settled}: {opened}");
            let free: Vec<_> = joints["dof"].as_array().unwrap().iter().map(|d| d["dof"].as_u64().unwrap()).collect();
            assert_eq!(free, [0, 0, 1], "the slider's one direction");
            let side = joints["joints"][0]["frame_b"]["origin"].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect::<Vec<_>>();
            assert!(apart(&side, &[0.0, 0.0, 1.0]) < 1e-9, "windowed {windowed}, settled {settled}: the side's middle, {side:?}");
        }
        let before = centre(&mut s);
        run(&mut s, "joint.drive", json!({"joint": "Slide", "value": 5}));
        let after = centre(&mut s);
        assert!((apart(&before, &after) - 5.0).abs() < 1e-9, "{before:?} to {after:?}");
    }
}

/// `patch-joint-0.69.0.sc` again: the half disc came out differently (0.69.0 made it of samples), so it is kept as it
/// was saved, as any body is (decision 135), and the joint is on the side there: at (0, 0, 1), not on the sample of
/// the arc that had the side's new number. Undo shows the rebuild, with the joint on its side.
#[test]
fn a_patch_saved_by_0_69_0_with_a_joint_on_it_is_kept_and_the_joint_with_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-joint-0.69.0.sc");
    let mut s = Session::default();
    let opened = run(&mut s, "doc.open", json!({"path": path})).to_string();
    let kept = |s: &Session| s.doc.features.iter().any(|f| f.name.ends_with("Saved Model"));
    assert!(kept(&s) && opened.contains("The body as it was saved is kept"), "{opened}");
    for undone in [false, true] {
        if undone {
            run(&mut s, "edit.undo", json!({}));
            assert!(!kept(&s), "the rebuild");
        }
        let joints = run(&mut s, "joint.list", json!({}));
        assert_eq!(joints["errors"], json!([]), "undone {undone}: {opened}");
        let side: Vec<f64> = joints["joints"][0]["frame_b"]["origin"].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect();
        assert!(side[0].abs() < 1e-9 && side[1].abs() < 1e-9 && (side[2] - 1.0).abs() < 1e-9, "undone {undone}: {side:?}");
    }
}

/// `patch-half-disc-nightly-20261222.sc`: the half disc with its round, saved by the nightly of 2026-12-22, which
/// already patched the exact arc: its straight side is edge 1 of 2. That number is not a sample's, and stays.
#[test]
fn a_pick_saved_on_an_exact_patch_is_left_alone() {
    let mut s = Session::default();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-half-disc-nightly-20261222.sc");
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let got = volume_of(&mut s, "Body1");
    assert!(rel(got, 313.086_370_272_342_55) < 1e-7, "{got}");
}

/// The text of `design`, a file in the fixtures, as its reader gets it.
fn saved_text(design: &std::path::Path) -> String {
    let mut container = zip::ZipArchive::new(std::fs::File::open(design).unwrap()).unwrap();
    std::io::read_to_string(container.by_name("document.json").unwrap()).unwrap()
}

/// Every patch design in the fixtures 0.69.0 or the nightly of 2026-12-22 saved.
fn saved_patches() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    let mut found: Vec<(String, String)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter_map(|path| Some((path.file_name()?.to_str()?.to_owned(), path)))
        .filter(|(name, _)| name.contains("patch") && (name.ends_with("-0.69.0.sc") || name.ends_with("-nightly-20261222.sc")))
        .map(|(name, path)| (name, saved_text(&path)))
        .collect();
    found.sort();
    found
}

/// A design 0.69.0 saved is upgraded a feature at a time, without the whole of it as JSON values: that gives the
/// design the upgrade of the whole gives, for every patch it saved.
#[test]
fn a_saved_patch_upgraded_feature_by_feature_is_the_one_upgraded_whole() {
    use solidcraft_doc::format::{DESIGN, read};
    let current: serde_json::Value = serde_json::from_str(&solidcraft_doc::Document::new("Now").to_json()).unwrap();
    let patches = saved_patches();
    assert!(patches.len() >= 19, "{}", patches.len());
    for (name, text) in patches {
        let mut whole: serde_json::Value = serde_json::from_str(&text).unwrap();
        let (version, applied) = DESIGN.take_version(&mut whole).unwrap();
        assert!(DESIGN.each_feature_steps(version, applied.as_deref()).is_some_and(|steps| !steps.is_empty()), "{name}");
        DESIGN.upgrade(&mut whole, version, applied.as_deref()).unwrap();
        for key in ["format", "format_pending"] {
            if let Some(header) = current.get(key) {
                whole[key] = header.clone();
            }
        }
        assert_eq!(read(&text).unwrap(), read(&whole.to_string()).unwrap(), "{name}");
    }
}

/// `text`, a design's, with 18 sketches of 5,000 lines after its own features.
pub(super) fn with_large_sketches(text: &str) -> String {
    const LINES: usize = 5_000;
    let mut points = vec![r#"{"id":"origin","pos":[0.0,0.0],"fixed":true}"#.to_string()];
    let mut curves = Vec::new();
    for i in 0..LINES {
        let (x, y) = ((i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0);
        points.push(format!(r#"{{"id":"p{}","pos":[{x:?},{y:?}],"fixed":false}}"#, 2 * i + 1));
        points.push(format!(r#"{{"id":"p{}","pos":[{:?},{:?}],"fixed":false}}"#, 2 * i + 2, x + 1.234567, y + 0.5));
        curves.push(format!(r#"{{"id":"l{}","type":"line","a":{},"b":{},"construction":false}}"#, i + 1, 2 * i + 1, 2 * i + 2));
    }
    let (points, curves) = (points.join(","), curves.join(","));
    let counters = format!(r#"{{"l":{LINES},"p":{}}}"#, 2 * LINES);
    let mut design: serde_json::Value = serde_json::from_str(text).unwrap();
    let mut features: Vec<String> = design["features"].as_array().unwrap().iter().map(ToString::to_string).collect();
    features.extend((100..118).map(|id| {
        format!(
            r#"{{"id":{id},"name":"Large{id}","suppressed":false,"type":"sketch","plane":{{"type":"origin","name":"XY"}},"sketch":{{"points":[{points}],"curves":[{curves}],"constraints":[],"counters":{counters}}}}}"#
        )
    }));
    design["next_id"] = json!(200);
    design["features"] = json!("HERE");
    design.to_string().replace(r#""HERE""#, &format!("[{}]", features.join(",")))
}

/// The numbers of the edges picked on a patch in a design's text, in order.
fn picks(design: &str) -> Vec<String> {
    design.split(":face:0~").skip(1).map(|p| p.chars().take_while(char::is_ascii_digit).collect()).collect()
}

pub(super) fn fixture_text(name: &str) -> String {
    saved_text(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name))
}

/// A design 0.69.0 saved with a patch in it opens however large it is, and its picks on the patch are found as in a
/// small one: 18 sketches of 5,000 lines take more memory as JSON values than an older design may.
#[test]
fn a_large_design_with_a_patch_saved_by_0_69_0_opens() {
    use solidcraft_doc::{format::read, json_budget};
    // Picks on the patch in later features, and in a joint, outside the timeline.
    for name in ["patch-slot-0.69.0.sc", "patch-joint-0.69.0.sc"] {
        let text = fixture_text(name);
        let large = with_large_sketches(&text);
        assert!(json_budget::from_str_bounded(&large, json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "{name}: larger than an older design may be");
        let (small, opened) = (read(&text).unwrap(), read(&large).unwrap());
        let own = small.features.len();
        assert_eq!(opened.features.len(), own + 18, "{name}");
        assert_eq!(opened.features[..own], small.features[..], "{name}");
        assert_eq!((&opened.assembly, &opened.faces_renumbered), (&small.assembly, &small.faces_renumbered), "{name}");
        assert!(!picks(&text).is_empty() && picks(&text) != picks(&serde_json::to_string(&small).unwrap()), "{name}: renumbered");
    }
}

/// One design that several changes since 0.69.0 rewrite gets all of them: the patch's edges are worked out while a
/// curve projected on a surface is still as 0.69.0 saved it, and its mark is not lost by that.
#[test]
fn a_patch_among_features_other_changes_rewrite_gets_every_change() {
    let text = fixture_text("patch-half-discs-0.69.0.sc");
    let mut design: serde_json::Value = serde_json::from_str(&text).unwrap();
    let link = json!({"id": "j1", "source": {"type": "on_surface", "sketch": 1, "curve": "w1", "body": "Body1", "at": [0.0, 0.0, 1.0]}});
    let sketch = json!({"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}], "curves": [], "constraints": [], "links": [link]});
    let rail = json!({"sketch": 20, "curves": ["l1"]});
    let section = json!({"sketch": 20, "profiles": {"type": "indices", "indices": [0]}});
    let features = design["features"].as_array_mut().unwrap();
    // Before the last patch, so the design worked out for its edges holds them too.
    let at = features.iter().position(|f| f["id"] == 10).unwrap();
    let plane = json!({"type": "origin", "name": "XY"});
    features.insert(at, json!({"id": 20, "name": "Projected", "type": "sketch", "plane": plane, "sketch": sketch}));
    features.insert(at + 1, json!({"id": 21, "name": "Railed", "type": "loft", "sections": [section, section], "rails": [rail, rail, rail]}));
    design["next_id"] = json!(30);

    let saved = |text: &str| serde_json::to_value(solidcraft_doc::format::read(text).unwrap()).unwrap();
    let (alone, among) = (saved(&text), saved(&design.to_string()));
    let of = |design: &serde_json::Value, id: u64| design["features"].as_array().unwrap().iter().find(|f| f["id"] == id).unwrap().clone();
    assert_eq!(of(&among, 20)["sketch"]["links"][0]["source"]["whole"], true);
    assert_eq!(of(&among, 21)["rails_leaning"], true);
    assert_eq!(of(&among, 12)["piece_face_names"], true);
    for id in 1..=12 {
        assert_eq!(of(&among, id), of(&alone, id), "feature {id}");
    }
    assert_ne!(picks(&text), picks(&alone.to_string()), "renumbered");

    // The mark that faces have new numbers is the upgrade's to give, not the file's.
    let own = format!(r#"{{"faces_renumbered":true,{}"#, text.trim_start().strip_prefix('{').unwrap());
    assert!(solidcraft_doc::format::read(&own).unwrap().faces_renumbered.is_empty());
}

/// Where the edges can't be worked out, here for a field too large to look through, the design opens with
/// each step on what it was on, and says that edges could not be matched.
///
/// Test change: main leaves all three picks as saved, and three steps lose theirs. The port also looks for the edges
/// former numbers meant (`solidcraft_doc::former_names`), field or not. It finds the round's and the chamfer's, the
/// same edges as in the design without the field, and the Offset's face by its saved point (decision 156).
#[test]
fn a_patch_whose_edges_cannot_be_worked_out_still_opens() {
    let text = fixture_text("patch-half-discs-0.69.0.sc");
    // An escape can spell a name, so the field has to be looked at; as JSON values it takes 80 times its length.
    let padding = vec![r#"{"":0}"#; 450_000].join(",");
    let crafted = format!(r#"{{"x":["\u0041",{padding}],{}"#, text.trim_start().strip_prefix('{').unwrap());
    let doc = solidcraft_doc::format::read(&crafted).unwrap();
    assert!(matches!(doc.load_warnings.as_slice(), [w] if w.contains("could not be matched")), "{:?}", doc.load_warnings);
    let fine = solidcraft_doc::format::read(&text).unwrap();
    assert!(fine.load_warnings.is_empty(), "{:?}", fine.load_warnings);
    let of = |doc: &solidcraft_doc::Document| picks(&serde_json::to_string(doc).unwrap());
    assert_eq!(of(&doc), of(&fine), "the same edges and the same face");
    // The edge each blend takes, by its place on the body before it.
    let edges = |doc: &solidcraft_doc::Document| -> Vec<(String, solidcraft_values::Vec3)> {
        let blends = doc.features.iter().enumerate().filter(|(_, f)| !f.edge_names.is_empty());
        blends
            .map(|(i, f)| {
                let mut before = doc.clone();
                before.features.truncate(i);
                let mut model = solidcraft_doc::Model::new();
                model.evaluate(&before);
                let state = model.state();
                let near = solidcraft_values::Vec3::ZERO;
                let at = state.bodies.iter().find_map(|b| solidcraft_doc::naming::find_edge(b, &f.edge_names[0], near).ok());
                (f.name.clone(), at.unwrap_or_else(|| panic!("{}: {:?}", f.name, f.edge_names)))
            })
            .collect()
    };
    let (here, there) = (edges(&doc), edges(&fine));
    assert_eq!(here.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Round", "Chamfer"]);
    assert!(here.iter().zip(&there).all(|(a, b)| a.0 == b.0 && a.1.dist(b.1) <= solidcraft_geom::LINEAR_TOL), "{here:?} against {there:?}");
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
}

/// `patch-half-disc-0.70.0.sc`: the half disc with its round, saved by the published 0.70.0, whose edges have their
/// new numbers already: the design opens unchanged, and the round finds its side.
#[test]
fn a_pick_on_a_patch_saved_by_0_70_0_is_left_alone() {
    let text = fixture_text("patch-half-disc-0.70.0.sc");
    let doc = solidcraft_doc::format::read(&text).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(picks(&text), ["1"], "the pick as 0.70.0 saved it");
    let mut opened: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    // The round was saved before how it ends was a choice: the word for that is written now (behaviour decision
    // 206). Test change: so is the mark that it was saved before a round of several edges kept a far edge
    // (decision 214). Nothing else is new.
    for (field, word) in [("ends", json!("as_before")), ("keeps_alone", json!(true))] {
        let written: Vec<_> = opened["features"].as_array_mut().unwrap().iter_mut().filter_map(|f| f.as_object_mut()?.remove(field)).collect();
        assert_eq!(written, [word], "{field}");
    }
    assert_eq!(opened["features"], saved["features"]);
    let mut s = Session::default();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-half-disc-0.70.0.sc");
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let got = volume_of(&mut s, "Body1");
    assert!(rel(got, 313.086_370_272_342_55) < 1e-7, "{got}");
}
