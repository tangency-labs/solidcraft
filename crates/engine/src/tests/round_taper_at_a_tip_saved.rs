use super::*;

/// #16003: `round-taper-at-a-tip-0.77.0.sc`, saved by SolidCraft 0.77.0: an outline 5 mm wide whose
/// side x = 5 runs up to a tip at (5, 7.5), where an arc of radius 2.5 about (2.5, 7.5) leaves it
/// tangentially, extruded 1 mm with a taper of 1° inward and round corners. The two walls at the tip
/// meet along a curved seam; 0.77.0 gave them a straight one, so its solid is 0.0082 mm³ too large.
///
/// The section at the run d of the walls is what lies under the arc, `w = 2.5 - d` wide with the arc
/// grown to `r = 2.5 + d`, and the block beside it: integrated here over s with d = tan 1° s², in
/// which it is smooth.
#[test]
fn a_round_taper_at_a_tip_saved_by_0_77_0_is_rebuilt_with_its_curved_seam() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-taper-at-a-tip-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 26.1447512687043;
    let shown = volume(&mut s);
    assert!(rel(shown, saved) < 1e-9, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Boss came out differently") && said.contains("Undo"), "{said}");
    // (the saved solid stays shown until Undo)
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let section = |d: f64| {
        let (w, r) = (2.5 - d, 2.5 + d);
        let under = w * (10.0 * d).sqrt() + r * r * cad_geom::det::asin(w / r);
        w * (5.0 - 2.0 * d) + w * (7.5 - d) - 0.5 * under
    };
    let top = cad_geom::det::tan(1.0_f64.to_radians());
    let of = |s: f64| 2.0 * s * section(top * s * s);
    let step = 1.0 / 2000.0;
    let sum: f64 = (0..2000).map(|i| f64::from(i) * step).map(|s| of(s) + 4.0 * of(s + 0.5 * step) + of(s + step)).sum();
    let rebuilt = volume(&mut s);
    // (the sketch gives the arc's middle to seven digits)
    assert!(rel(rebuilt, sum * step / 6.0) < 1e-7, "{rebuilt}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!((&m["bodies"][0]["faces"], &m["bodies"][0]["edges"], &m["bodies"][0]["vertices"]), (&json!(7), &json!(15), &json!(10)), "{m}");
}
