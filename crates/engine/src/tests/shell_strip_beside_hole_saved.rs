//! Shell on a part with a hole where a cut leaves a very thin strip standing (#38060).

use super::*;

/// `shell-strip-beside-hole-0.69.0.sc`, saved by SolidCraft 0.69.0: a 30 x 12 x 5 block cut 1
/// deep over x 6 to 21 and y from 1.5e-5 out past its side, with a hole of radius 1.5 through it
/// at (26, 6), shelled 0.3 open at the bottom. Rebuilt, that shell was refused.
///
/// The cavity is 29.4 x 11.4 x 4.7 less the cut grown by the wall, 15.6 x 11.4 x 1, and the hole
/// grown to 1.8. 0.69.0 took the 1.5e-5 left along y for nothing: 2.25e-4 mm³.
#[test]
fn a_shell_of_a_strip_beside_a_hole_saved_by_0_69_0_rebuilds() {
    use std::f64::consts::PI;
    let strip = 15.0 * 1.5e-5;
    let dropped = 1800.0 - 15.0 * 12.0 - PI * 2.25 * 5.0 - (29.4 * 11.4 * 4.7 - 15.6 * 11.4 - PI * 3.24 * 4.7);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-strip-beside-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - dropped).abs() < 1e-8, "as saved: {saved} against {dropped}");
    let said = s.settle_recheck(true);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(said.join(" ").contains("came out differently"), "{said:?}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!((rebuilt - dropped - strip).abs() < 1e-8, "rebuilt: {rebuilt} against {}", dropped + strip);
}
