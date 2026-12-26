use super::*;

/// #39366: `imported-ball-pocket-0.71.0.sc`, saved by the 0.71.0 release CLI, holds one imported STEP
/// solid: a block of 27.4386 x 27.4386 x 25.0935 mm with a ball of radius r = 9.1462 cut out of its
/// top, the ball's centre 6.8011 mm below it. The ball is written as a turned half circle, and 0.71.0
/// gave its face the rest of the ball: the whole ball and the cap above the top once more, where the
/// pocket is the ball less that cap. Faces, edges and corners are the same in both. So the saved
/// volume is the block, the ball and the cap, 22241.700 mm³, and the rebuilt one the block less the
/// ball and plus the cap, 15831.956 mm³. The saved B-rep can't be brought back, since it reads as the
/// pocket too, so the design shows the rebuilt body, and the message gives both volumes.
#[test]
fn an_import_whose_ball_pocket_was_the_rest_of_the_ball_is_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-ball-pocket-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (r, deep) = (9.1462_f64, 6.8011_f64);
    let ball = 4.0 / 3.0 * PI * r * r * r;
    let cap = PI * (r - deep) * (r - deep) * (2.0 * r + deep) / 3.0;
    let block = 27.4386 * 27.4386 * 25.0935;
    let (saved, rebuilt) = (block + ball + cap, block - ball + cap);
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true);
    let volumes = "volume 22241.700 mm³ saved, 15831.956 mm³ rebuilt";
    assert!(matches!(said.as_slice(), [one] if one.starts_with("B came out differently") && one.contains(volumes)), "{said:?}");
    assert!(rel(volume(&mut s), rebuilt) < 1e-9, "the rebuild: {}", volume(&mut s));
}
