use super::*;

/// `ring-shell-uncut-0.69.0.sc`, saved by the 0.69.0 release CLI: a ring (radius 10 to 20, 5 high)
/// of two half turns joined, a bore of radius 1.5 at height 3 through the middle of one half and
/// one of radius 1 at height 2 where the halves meet, and a Shell of 0.7 with the top open.
/// 0.69.0 took no cavity out and saved the ring whole, with no message (#36910): 1500 pi less the
/// bores. Opened, it is shown as saved and says that it came out differently; Undo shows it hollowed:
/// the ring less the cavity (radius 10.7 to 19.3, from 0.7 up), more the tubes round the bores
/// inside it, less the bores.
#[test]
fn a_ring_0_69_0_left_uncut_is_hollowed_when_the_shell_runs_again() {
    let (whole, hollow) = (4_610.167_646_042, 1_326.974_164_234);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ring-shell-uncut-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), whole) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), whole) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), hollow) < 1e-9, "hollowed: {}", volume(&mut s));
}
