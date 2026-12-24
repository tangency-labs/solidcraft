use super::*;

/// #35136: `graze-corner-intersect-0.69.0.sc`, saved by SolidCraft 0.69.0, is a bar 0.301 wide and
/// 2.3705 high with its top at z = 0, intersected with a tool that ends 7.0755 along it. The
/// tool's corner stands 5.9e-8 above the bar's top, between a slope and an arc of radius 100 that
/// both fall away from it. 0.69.0 took no part of the tool's end for a cut there, and kept the bar
/// far past the tool's end: 70.35 mm³, with no error.
///
/// The right volume is the tool's length in the bar times the section under both the bar's top
/// and the tool's, integrated from the sketch and not read from a build: 5.046569102.
///
/// The design opens as saved, the note says A came out differently, and Undo shows the right body.
#[test]
fn an_intersect_0_69_0_kept_too_much_of_beside_a_grazing_corner_is_put_right() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/graze-corner-intersect-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let saved = 70.351_832_644_221_67;
    let shown = volume(&mut s);
    assert!(rel(shown, saved) < 1e-9, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 5.046_569_102).abs() < 1e-5, "rebuilt: {rebuilt}");
}

/// #37653: `cone-foot-corners-uncut-0.71.0.sc`, saved by SolidCraft 0.71.0 from the commands of the
/// issue: a triangular prism intersected with a coned blank whose small circle, of radius 3.25,
/// just touches its flats. The cone trims all three corners, but 0.71.0 left two of them whole:
/// 162.6186 mm³, with no error.
///
/// The right volume is what the triangle and the cone share, integrated over the angle round the
/// axis from the sketches and not read from a build: 154.266456.
///
/// The design opens as saved, the note says N came out differently, and Undo shows the right body.
#[test]
fn corners_0_71_0_left_whole_beside_a_cone_that_touches_the_flats_are_trimmed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-foot-corners-uncut-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let saved = 162.618_602_470_218_24;
    let shown = volume(&mut s);
    assert!(rel(shown, saved) < 1e-9, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("N came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 154.266_456).abs() < 1e-3, "rebuilt: {rebuilt}");
}
