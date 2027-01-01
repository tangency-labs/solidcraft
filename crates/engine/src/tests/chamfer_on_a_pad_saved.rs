//! A chamfer larger than the pad it is on, in a design saved by SolidCraft 0.79.0.

use super::*;

/// Every body's volume, in the order of the bodies.
#[track_caller]
fn hold(s: &mut Session, when: &str, want: [f64; 2]) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    assert!(got.len() == 2 && got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-9), "{when}: {got:?}, not {want:?}");
}

/// #46121: `chamfer-on-a-pad-0.79.0.sc`, saved by SolidCraft 0.79.0: two plates 40 x 30 x 10, each
/// with a pad 20 x 10 x 3 whose long top edge is chamfered 4, the first with Keep edges and the
/// second without. 0.79.0 cut both past the pad's foot into the plate, 4 x 4 / 2 x 20 = 160 of
/// 12600. Kept, the chamfer ends on the foot and takes 4 x 3 / 2 x 20 = 120.
///
/// It opens as saved, the rebuild says that the first plate came out differently and keeps it, and
/// Undo keeps the foot. The second plate, which asked for no kept edge, stays as it was throughout.
#[test]
fn a_chamfer_on_a_pad_saved_by_0_79_0_is_kept_and_keeps_the_foot_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-on-a-pad-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let past = 12_600.0 - 160.0;
    hold(&mut s, "shown as saved", [past; 2]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Kept came out differently"), "{said}");
    hold(&mut s, "kept as saved", [past; 2]);
    run(&mut s, "edit.undo", json!({}));
    hold(&mut s, "rebuilt", [12_600.0 - 120.0, past]);
}
