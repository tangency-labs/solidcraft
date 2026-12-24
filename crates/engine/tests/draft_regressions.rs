//! Drafts and drafted extrudes whose saved results change on open.
use serde_json::json;
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: serde_json::Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or(f64::NAN)).sum()
}

/// `draft-notch-split-0.67.1.sc` was saved by the SolidCraft 0.67.1 release CLI: the 10 × 4
/// profile notched down to (5, 1), `(0,0) (10,0) (10,4) (6,4) (5,1) (4,4) (0,4)`, extruded 1 with
/// a 45° inward taper and `corner: preserve_curvature`. 0.67.1 built it at 21.651561819869034 mm³,
/// a body whose section crossed itself where the notch's tip reaches the base (#33619). Opened
/// now, the rebuild says the part came out differently and keeps it as saved; Undo shows it
/// rebuilt as the two parts the section pinches into, at the closed form 22.495725 mm³
/// (solidcore-ops `tests/sweep.rs`, `a_drafted_notch_that_splits_the_section_extrudes_to_both_parts`).
#[test]
fn a_drafted_notch_saved_by_0_67_1_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-notch-split-0.67.1.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 21.651561819869034), "shown as 0.67.1 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 21.651561819869034), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 22.495725), "rebuilt: {rebuilt}");
}

/// A 26.1 × 55 × 55.7 block with a hole of radius 4.7 through it, its side at x = 26.1 drafted
/// by `angle` degrees about the XY plane, and the volume that leaves.
fn drafted_into_a_hole(angle: f64) -> f64 {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 26.1, "width": 55.0, "height": 55.7, "corner": [0, 0, 0], "body_name": "A"}));
    let hole = json!({"base": [14.06, 27.5, -1], "axis": "Z", "radius": 4.7, "height": 57.7, "operation": "cut", "targets": ["A"]});
    run(&mut s, "solid.cylinder", hole);
    run(&mut s, "solid.draft", json!({"faces": [[26.1, 27.5, 27.85]], "angle": angle, "neutral": "XY"}));
    volume(&s)
}

// Near the top the drafted face cuts into the hole (#37554). At height z the face stands at
// X(z) = 26.1 − z·tan a, which reaches the hole's side, x = 18.76, at z = 7.34/tan a. The part's
// volume is 55·(26.1·55.7 − tan a·55.7²/2) − π·4.7²·55.7, and with it the piece of the hole beyond
// the face, the integral from there to 55.7 of r²·acos(d/r) − d·√(r² − d²), d = X(z) − 14.06.

/// At 8° the face reaches the hole at z = 52.226814 and the piece beyond it is 1.915098.
#[test]
fn a_drafted_face_that_cuts_into_a_through_hole_builds() {
    let got = drafted_into_a_hole(8.0);
    assert!((got - 64103.078965).abs() < 1e-4, "{got}");
}

/// At 7.9° the face reaches the hole at z = 52.896529 and the piece beyond it is 1.102338.
#[test]
fn a_drafted_face_that_cuts_slightly_less_into_a_through_hole_builds() {
    let got = drafted_into_a_hole(7.9);
    assert!((got - 64254.079157).abs() < 1e-4, "{got}");
}

/// `draft-into-hole-refused-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: the block
/// and hole above, drafted by the parameter `taper`, built at 7.9° and then changed to 8°, where
/// 0.70.0 refused the draft. So the design holds the block with its hole and no draft. Opened
/// now, the rebuild says the part came out differently and keeps it as saved; Undo shows it
/// drafted.
///
/// As saved: 26.1·55·55.7 − π·4.7²·55.7 = 79957.35 − 3865.456442 = 76091.893558.
///
/// Drafted, with t = tan 8° = 0.1405408347: the block is 55·(26.1·55.7 − t·55.7²/2)
/// = 55·(1453.77 − 218.013267) = 67966.620308. The face stands d = 26.1 − 55.7·t − 14.06
/// = 4.2118755 from the hole's axis at the top. At each height the part of the hole beyond the
/// face has the area r²·acos(d/r) − d·√(r² − d²), with r = 4.7, and dz = −dd/t, so over the
/// heights it is (r²·s − r²·d·acos(d/r) − s³/3)/t with s = √(r² − d²) = 2.0856905 and
/// acos(d/r) = 0.4597945, which is 1.915098. That volume is missing from the hole, so the part is
/// 67966.620308 − 3865.456442 + 1.915098 = 64103.078964.
#[test]
fn a_draft_into_a_hole_refused_by_0_70_0_builds_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-into-hole-refused-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-4;
    let saved = volume(&opened);
    assert!(near(saved, 76091.893558), "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 76091.893558), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 64103.078965), "rebuilt: {rebuilt}");
}

/// Two tapered extrudes saved by the SolidCraft 0.71.0 release CLI, each a wrong body it gave
/// without a message (#38852):
///
/// - `taper-slots-crossing-0.71.0.sc`: a sharp comb outline leaning out, whose slots close on the
///   way up. 0.71.0 let their walls run through each other, 267,639.080 mm³ for 246,989.621.
/// - `taper-round-past-a-side-0.71.0.sc`: a comb outline with rounds leaning in, whose sections
///   part on the way up, 35,708.301 mm³ for 1,318.596.
///
/// Both right volumes were also worked out without the kernel, from the outline moved in or out
/// step by step. Opened now, each is shown and kept as saved with a message that it came out
/// differently; Undo shows the right body.
#[test]
fn tapered_extrudes_saved_wrong_by_0_71_0_open_as_saved_and_say_so() {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    for (file, was, right) in
        [("taper-slots-crossing-0.71.0.sc", 267_639.0797328142, 246_989.621), ("taper-round-past-a-side-0.71.0.sc", 35_708.30100975355, 1_318.596)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let shown = volume(&opened);
        assert!(near(shown, was), "{file}: shown as saved at first: {shown}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("B came out differently"), "{file}: {said}");
        let kept = volume(&opened);
        assert!(near(kept, was), "{file}: kept as saved: {kept}");
        run(&mut opened, "edit.undo", json!({}));
        let rebuilt = volume(&opened);
        assert!(near(rebuilt, right), "{file}: rebuilt: {rebuilt}");
    }
}
