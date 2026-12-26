use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `shell-lost-pocket-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): the
/// part of #37129, a 24 x 16 x 14 block with two slots that meet, shelled by 1.9 with the top
/// open. 0.69.0 left the hollow under the slots (20.2 * 12.2 * 4.2 = 1035.048) solid: 4202.476
/// where 3167.428 is left by hand. Opened, it is shown as saved and said to come out
/// differently; undo shows the rebuild, with that hollow.
#[test]
fn a_shell_0_69_0_left_solid_under_two_slots_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-lost-pocket-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 4202.476).abs() < 1e-6, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Slotted") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 4202.476).abs() < 1e-6, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 3167.428).abs() < 1e-6, "rebuilt: {got}");
}

/// #38443: `shell-level-tab-refused-0.69.0.sc`, saved by the 0.69.0 release CLI, is a
/// 40 x 30 x 15 block with a tab 10 long, 6 wide and 10 high on its side, level with its bottom,
/// shelled 2.5 with the top open, whose tab was then made 4 wide. 0.69.0 refused a wall of half the
/// tab's width or more there, and saved the body solid: 18000 + 400.
///
/// The wall fills the tab, so the hollow is the block's alone, 35 * 25 * 12.5 = 10937.5. The
/// design opens as saved, the note says that it came out differently, and undo shows the hollow.
#[test]
fn a_shell_0_69_0_refused_for_a_level_tab_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-level-tab-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 18400.0).abs() < 1e-6, "as saved: {got}");
    assert!(s.model.results.iter().any(|r| r.error.is_some()), "0.69.0 refused the shell");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Tabbed") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 18400.0).abs() < 1e-6, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 7462.5).abs() < 1e-6, "rebuilt: {got}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
