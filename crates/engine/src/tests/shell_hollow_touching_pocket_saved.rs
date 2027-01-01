use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `shell-hollow-touching-pocket-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --save`): the part of #38713, a 33 x 27 x 9 block with a closed hollow of 3 x 4 x 1 that
/// touches a pocket at the point (7, 4, 5), shelled by 1.99 with the top open. 0.70.0 left out
/// the walls round the hollow: 3459.277. With them, 3665.581 is left, added up box by box in
/// solidcore-ops' `shell_touching_corners`. Opened, it is shown as saved and said to come out
/// differently; undo shows the rebuild, with those walls.
#[test]
fn a_shell_0_70_0_made_without_the_walls_round_a_hollow_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-hollow-touching-pocket-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 3459.277).abs() < 1e-3, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Hollowed") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 3459.277).abs() < 1e-3, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 3_665.580_796).abs() < 1e-6, "rebuilt: {got}");
}
