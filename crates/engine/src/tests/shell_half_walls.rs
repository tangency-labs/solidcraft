use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #36836: a 64 x 20 x 20 block, two bottom edges notched 5 x 5 up to 4 before one end, shelled
/// by 2, half of that end, with the top open. By hand 25600 - 2 * 60 * 25 = 22600, less a cavity
/// of 60 * 16 * 18 - 2 * 60 * 5 * 5 = 14280. It was refused.
#[test]
fn a_shell_wall_of_half_the_narrow_end_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-64, -10, 0], "length": 64, "width": 20, "height": 20}));
    for y in [-10, 5] {
        run(&mut s, "solid.box", json!({"corner": [-64, y, 0], "length": 60, "width": 5, "height": 5, "operation": "cut"}));
    }
    run(&mut s, "solid.shell", json!({"faces": [[-30, 0, 20]], "thickness": 2}));
    let got = volume(&mut s);
    assert!((got - 8320.0).abs() < 1e-6, "{got}");
}

/// `shell-lost-hollow-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): a
/// 24 x 16 x 14 block with a slot 2 high under its top and a small cut across the slot's corner,
/// shelled by 2 with the top open. 0.69.0 left the hollow above the slot (20 * 12 * 2) solid:
/// 4770 - 944 = 3826. Opened, it is shown as saved and said to come out differently; undo shows
/// the rebuild, with that hollow.
#[test]
fn a_shell_0_69_0_left_part_solid_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-lost-hollow-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 3826.0).abs() < 1e-6, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Slotted") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 3826.0).abs() < 1e-6, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 3346.0).abs() < 1e-6, "rebuilt: {got}");
}
