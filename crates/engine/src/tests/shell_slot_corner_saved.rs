use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `shell-slot-corner-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): a
/// 30 x 24 x 20 block with a turned slot through it and a turned one inside, shelled by 3 with the
/// bottom open. A corner of the one grown by the wall goes through a side of the other at a small
/// angle, and 0.70.0 cut the hollow into the wall there: 9505.669, where 12566.989 of solid less a
/// hollow of 3042.253 (the outlines grown by the wall, layer by layer) leaves 9524.735. Opened, it
/// is shown as saved and said not to come out so any more. Undo shows the rebuild: the shell
/// refused, which leaves the block solid, or the right one.
#[test]
fn a_shell_0_70_0_cut_into_its_wall_at_a_slots_corner_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-slot-corner-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 9505.669).abs() < 1e-3, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("no longer builds") || said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 9505.669).abs() < 1e-3, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    let refused = s.model.results.iter().any(|r| r.error.is_some());
    let want = if refused { 12566.989 } else { 9524.735 };
    assert!((got - want).abs() < 1e-2, "rebuilt: {got}, refused: {refused}, said: {said}");
}
