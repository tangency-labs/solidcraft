use super::*;

/// #37630: `g2-setback-moved-corner-0.70.0.sc`, saved by SolidCraft 0.70.0: a 40 x 30 x 20 box
/// (parameters `L`, `W`, `H`) with the three edges at (40, 0, 20) rounded by 3 as a G2 corner,
/// set back 6. The setback's saved point stays at x = 40, so it must follow its three edges when
/// `L` moves the corner 4 away, and 20 away.
///
/// By hand: only the edge along `L` grows, and the corner and the two other rounds move whole.
/// Each mm adds the section `W H` less what the one round along `L` takes, `r^2 (1 - pi / 4)`.
#[test]
fn a_corner_setback_saved_by_0_70_0_follows_its_corner() {
    let grown = 30.0 * 20.0 - 9.0 * (1.0 - PI / 4.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/g2-setback-moved-corner-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    let volume = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        m["bodies"][0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = volume(&mut s, "as saved");
    for l in [44.0, 60.0, 40.0] {
        run(&mut s, "parameters.change", json!({"name": "L", "expression": format!("{l}")}));
        let got = volume(&mut s, &format!("L = {l}"));
        let want = saved + (l - 40.0) * grown;
        assert!((got - want).abs() < 1e-2, "L = {l}: {got}, want {want}");
    }
}
