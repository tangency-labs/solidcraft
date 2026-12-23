use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `shell-lost-top-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): the part
/// of #37404, a 24 x 16 x 14 block with a slot through its front and one along the bottom that
/// leaves a thin leg, shelled by 2.7 with the top open. 0.69.0 left the open hollow (612.468)
/// solid: 4590.544 where 3978.076 is left by hand. Opened, it is shown as saved and said to come
/// out differently; undo shows the rebuild, with that hollow.
#[test]
fn a_shell_0_69_0_left_solid_under_its_opening_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-lost-top-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 4590.544).abs() < 1e-6, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Slotted") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 4590.544).abs() < 1e-6, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 3978.076).abs() < 1e-6, "rebuilt: {got}");
}
