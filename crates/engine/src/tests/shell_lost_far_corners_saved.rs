use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `shell-lost-far-corners-0.72.0.sc`, saved by SolidCraft 0.72.0 (`solidcraft-cli run --save`): a
/// 30.54 x 24.491 x 20.484 block with four slots, three of them turned, shelled by 1.043 with one
/// piece of its top open. 0.72.0 left a whole piece of the hollow solid: 9448.937, where
/// 11983.896 of solid less a hollow of 7597.210 (the outlines grown by the wall, layer by layer)
/// leaves 4386.686. Opened, it is shown as saved and said not to come out so any more. Undo shows
/// the rebuild: the shell refused, which leaves the block solid, or the right one.
#[test]
fn a_shell_0_72_0_left_solid_between_slots_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-lost-far-corners-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 9448.937).abs() < 1e-3, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Shell1"), "{said}");
    assert!(said.contains("no longer builds") || said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 9448.937).abs() < 1e-3, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    let refused = s.model.results.iter().any(|r| r.error.is_some());
    let want = if refused { 11983.896 } else { 4386.686 };
    assert!((got - want).abs() < 1e-2, "rebuilt: {got}, refused: {refused}, said: {said}");
}
