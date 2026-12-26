use super::*;
use solidcraft_derive::json;

/// The volume of all the design's bodies.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// `shell-both-hollow-touching-round-pocket-0.70.0.sc`, saved by SolidCraft 0.70.0
/// (`solidcraft-cli run --save`): the part of #38844, a 40 x 34 x 16 block with a round pocket
/// and a closed hollow whose corner lies on the pocket's rim, shelled by 1.2 in direction both
/// with the bottom open. 0.70.0 left out walls round the hollow: 4555.830. With them 4735.039 is
/// left: the volumes of solidcore-ops' `faces_move_apart_where_a_hollow_touches_a_round_pocket`,
/// moved out less moved in. Opened, it is shown as saved and said to come out differently; undo
/// shows the rebuild, with those walls.
#[test]
fn a_shell_both_ways_0_70_0_made_without_walls_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-both-hollow-touching-round-pocket-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 4555.830).abs() < 1e-3, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 4555.830).abs() < 1e-3, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 4735.039).abs() < 1e-3, "rebuilt: {got}");
}
