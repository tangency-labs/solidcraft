//! Drafted extrudes whose saved results change on open.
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

/// `draft-rib-creases-rounded-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI from
/// bherbruck's review of tangency-labs/solidcraft#34515: a 60 × 40 × 10 plate and a rib 10 wide
/// with a half-round top (r 5 about z = 25), its sides drafted `a` = 2° about XY, then the two
/// creases where the drafted sides meet the round rounded by `w` = 0.5 mm. 0.69.0 kept the round
/// as it was, so a crease was left on each side, at 34551.94264414226 mm³. Its Draft has no mark
/// (`rounds_follow`): opened now, it drafts as 0.69.0 did, the Fillet finds its creases, nothing
/// came out differently, and a changed angle rebuilds without an error. A Draft made now has the
/// mark, so its round follows.
#[test]
fn a_rib_with_its_creases_rounded_saved_by_0_69_0_opens_and_takes_a_new_angle() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-rib-creases-rounded-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 34551.94264414226), "as 0.69.0 saved it: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let marked = |s: &Session| {
        s.doc
            .features
            .iter()
            .filter_map(|f| match f.kind {
                solidcraft_doc::FeatureKind::Draft { rounds_follow, .. } => Some(rounds_follow),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(marked(&opened), [false], "saved before the mark");
    let all_built = |s: &Session| s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none()));
    assert!(all_built(&opened));
    assert!(near(volume(&opened), 34551.94264414226), "rebuilt as saved");
    run(&mut opened, "parameters.change", json!({"name": "a", "expression": "3 deg"}));
    assert!(all_built(&opened), "the creases are still there to round at 3°");
    assert!(volume(&opened) < saved, "a steeper draft takes more off");
    // a Draft made now has the mark
    let mut fresh = crate::session();
    run(&mut fresh, "solid.box", json!({"corner": [-30, -20, -10], "length": 60, "width": 40, "height": 10, "operation": "new", "body_name": "A"}));
    run(&mut fresh, "solid.draft", json!({"faces": [[0, 20, -5]], "neutral": "XY", "angle": 2}));
    assert_eq!(marked(&fresh), [true]);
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
