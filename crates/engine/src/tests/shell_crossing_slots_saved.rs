use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `shell-crossing-slots-0.72.0.sc`, saved by SolidCraft 0.72.0 (`solidcraft-cli run --save`): the
/// part of #40070, a 35.4 x 25.7 x 20.4 block with two crossed slots, its bottom split at y = 7.22,
/// shelled by 1 with the larger part of the bottom open. 0.72.0 left the hollow solid without a
/// word: 17377.833 of 17389.172. Opened, it is shown as saved and said to come out differently;
/// undo shows the rebuild, with the hollow.
///
/// By hand 4630.784 is left of the closed shell (the block's inset less each slot grown by the
/// wall, `solidcore-ops/tests/shell_slots_meet.rs`), less the opening: 33.4 x 17.48 x 1.
#[test]
fn a_shell_left_solid_beside_crossed_slots_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-crossing-slots-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 17377.832871).abs() < 1e-5, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 17377.832871).abs() < 1e-5, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    let want = 4630.784421 - 33.4 * (25.7 - 1.0 - 7.22);
    assert!((got - want).abs() < 1e-5, "rebuilt: {got}, not {want}");
}
