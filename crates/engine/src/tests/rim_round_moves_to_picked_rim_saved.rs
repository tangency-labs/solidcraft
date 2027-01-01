use super::*;
use cad_geom::det::DetMath;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-11));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #32929: `rim-round-moves-to-picked-rim-0.69.0.sc`, saved by SolidCraft 0.69.0, is a disc of
/// radius 500.008 and height 10 with one of radius 500 standing 5 out of its top. At z = 10 that
/// leaves two rims 0.008 apart, and a round of 0.1 is picked on the inner one. 0.69.0 measured the
/// pick against straight chords and rounded the outer rim.
///
/// The ledge is narrower than the round, so each round is a ring as wide as the ledge, under or over
/// an arc of radius `r` whose centre is `a = r - ledge` off the far side of it:
/// - outer rim: material taken off, `r - h(x)` high, with `h(x) = sqrt(r² - x²)` and x from `a` to `r`
///   measured outwards from the arc's centre;
/// - inner rim: material filled in, `h(a) - h(x)` high, x measured inwards from the arc's centre.
///
/// The design opens as saved, the note says A came out differently, and Undo shows the picked rim
/// rounded.
#[test]
fn a_round_0_69_0_put_on_the_rim_beside_the_picked_one_moves_to_the_picked_rim() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rim-round-moves-to-picked-rim-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (outer, inner, r, ledge) = (500.008_f64, 500.0_f64, 0.1_f64, 0.008_f64);
    let a = r - ledge;
    let ha = (r * r - a * a).sqrt();
    // The integrals of h(x) and of x h(x) from a to r.
    let (h0, h1) = ((r * r * (a / r).det_acos() - a * ha) / 2.0, ha * ha * ha / 3.0);
    let discs = PI * (outer * outer * 10.0 + inner * inner * 5.0);
    let taken = 2.0 * PI * ((outer - r) * (r * ledge - h0) + r * ha * ha / 2.0 - h1);
    let filled = 2.0 * PI * ((inner + r) * (ha * ledge - h0) - (ha * ha * ha / 2.0 - h1));
    let saved = [("A", discs - taken, 5)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("A", discs + filled, 5)]);
}
