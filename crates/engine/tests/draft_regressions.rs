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

/// Two plates with a keyhole slot, extruded with a deep inward taper, each saved by a SolidCraft
/// release CLI as a wrong body it gave without a message (#39691). The slot's round is drawn as
/// two arcs, and it is where they join that the round reaches the plate's far side:
///
/// - `taper-keyhole-0.72.0.sc`: 5,254.555 mm³ for 5,286.638.
/// - `taper-keyhole-turned-0.71.0.sc`: 3,148.431 mm³ for 3,400.494.
///
/// Both right volumes were also worked out without the kernel, from the outline moved in step by
/// step. Opened now, each is shown and kept as saved with a message that it came out differently;
/// Undo shows the right body.
#[test]
fn tapered_keyhole_plates_saved_wrong_open_as_saved_and_say_so() {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    for (file, was, right) in [("taper-keyhole-0.72.0.sc", 5_254.554523, 5_286.637_7), ("taper-keyhole-turned-0.71.0.sc", 3_148.431345, 3_400.493_6)]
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
