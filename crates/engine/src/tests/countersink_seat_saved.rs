use super::*;
use std::f64::consts::PI;

/// Opens `fixture`, saved by the 0.69.0 release CLI: a 40 x 40 x 12 block with a hole of radius 2
/// through it, a well of radius 4 up to z = 4.5, and a 45 degree seat between them (z = 4.5 to
/// 6.5), whose cone Offset Face moved by `d`. The seat then stands `d sqrt 2` lower, the hole and
/// the well running to it, so the block gains the ring between them, `12 pi d sqrt 2`.
///
/// `offset-radical-piece-certificate-fallback.txt` has every saved Offset Face made again on
/// open. 0.69.0 built these right, and they must come out the same: the rebuild says nothing, no
/// feature fails, and the volume is the closed form as saved and as rebuilt. These moves do not
/// reach the reach pieces that change is about (no saved design found does); solidcore-ops'
/// `a_countersinks_cone_moves_*` tests do.
fn a_moved_seat_reopens_the_same(fixture: &str, d: f64) {
    let seat = PI * 2.0 / 3.0 * (16.0 + 8.0 + 4.0);
    let want = 40.0 * 40.0 * 12.0 - (4.0 * PI * 5.5 + 16.0 * PI * 4.5 + seat) + 12.0 * PI * d * 2f64.sqrt();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let saved = volume(&mut opened);
    assert!((saved - want).abs() < 1e-9 * want, "{fixture}: saved {saved} vs {want}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{fixture}: {said}");
    let now = volume(&mut opened);
    assert!((now - want).abs() < 1e-9 * want, "{fixture}: rebuilt {now} vs {want}");
    let failed: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
    assert!(failed.is_empty(), "{fixture}: {failed:?}");
}

/// `countersink-seat-deepened-0.69.0.sc`: the seat moved 2 into the material.
#[test]
fn a_seat_deepened_by_0_69_0_reopens_the_same() {
    a_moved_seat_reopens_the_same("countersink-seat-deepened-0.69.0.sc", -2.0);
}

/// `countersink-seat-lowered-0.69.0.sc`: the seat moved 1 off the material.
#[test]
fn a_seat_lowered_by_0_69_0_reopens_the_same() {
    a_moved_seat_reopens_the_same("countersink-seat-lowered-0.69.0.sc", 1.0);
}
