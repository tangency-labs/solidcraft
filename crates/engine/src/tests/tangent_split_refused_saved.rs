use super::*;

/// The volumes of the bodies, sorted, with the name of each.
fn volumes(s: &mut Session) -> Vec<(f64, String)> {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let mut all: Vec<_> = bodies.iter().map(|b| (b["volume_mm3"].as_f64().unwrap(), b["name"].as_str().unwrap().to_string())).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all
}

/// #35235: `tangent-split-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a board (B) of
/// 700 x 60 x 7 with a Split Body by a circle of radius 250 that touches its top along the middle.
/// 0.69.0 refused that split, so the board was saved whole.
///
/// The circle is centred 243 below the board, so its height is `sqrt(250² - y²) - 243` and it cuts
/// off a sliver on each side of the middle: 700 times the integral of `250 - sqrt(250² - y²)` from
/// 0 to 30, which is `700 (7500 - (30 sqrt(61600) + 62500 asin(0.12)) / 2)` = 12627.3569559311.
///
/// The design opens with the board as saved, the rebuild says the split builds now and shows the
/// three pieces, and Undo shows the board as saved.
#[test]
fn a_split_by_a_touching_circle_0_69_0_refused_is_built() {
    let whole = 700.0 * 60.0 * 7.0;
    let sliver = 12627.3569559311;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tangent-split-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = volumes(&mut s);
    assert!(shown.len() == 1 && shown[0].1 == "B" && rel(shown[0].0, whole) < 1e-9, "shown as saved: {shown:?}");

    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "B");
    let kept = volumes(&mut s);
    assert!(kept.iter().any(|(volume, name)| name == "B" && rel(*volume, whole) < 1e-9), "kept as saved: {kept:?}");

    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let built = volumes(&mut s);
    let want = [sliver, sliver, whole - 2.0 * sliver];
    assert!(built.len() == 3 && built.iter().zip(want).all(|(got, want)| rel(got.0, want) < 1e-7), "rebuilt: {built:?} against {want:?}");
}
