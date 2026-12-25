use super::*;
use solidcraft_derive::json;

/// Opens `fixture`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`), rebuilds it, then
/// edits its fillet's first radius to `edited` and back. Nothing is said about it, no feature
/// fails, and it holds `volume`, as 0.70.0 made it, before and after.
fn keeps_its_round(fixture: &str, volume: f64, edited: &str, first: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let holds = |s: &mut Session, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{fixture}, {when}: {:?}", s.model.results);
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{fixture}, {when}: {m}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((got - volume).abs() < 1e-9 * volume, "{fixture}, {when}: {got} against {volume}");
    };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{fixture}: {said}");
    holds(&mut s, "built again");
    run(&mut s, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": edited}}));
    run(&mut s, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": first}}));
    holds(&mut s, "after an edit and back");
}

/// #38310: a round from 2.6 to 10.646 along the straight edge at the foot of a boss, whose two
/// curved sides bulge out past the ends of that edge.
#[test]
fn a_varying_round_between_bulging_sides_saved_by_0_70_0_builds_when_opened() {
    keeps_its_round("varying-round-beside-bulging-side-0.70.0.sc", 364_283.264_994_332_04, "2.5 mm", "2.6 mm");
}

/// #38190: a round of a spline radius along such an edge still builds.
///
/// Its 6 control radii on 9 knots make a law of degree 2 with each end knot there four times, one too
/// many (#38536): the first and the last control radius, 1.53 and 0.605, have no effect, and the law
/// is the one of 3.1, 4.027, 4.4 and 1.1. 0.70.0 took 1.53 and 0.605 for the ends instead. So the
/// design is shown as saved, says that it came out differently, and Undo shows the round described.
///
/// By hand: the plate 219.6 x 219.6 x 10 and the boss on it, 7.5 high over a rectangle 36.2 x 21.8 with
/// an arc of radius 26.8925 on either end, hold 488667.932. The round fills `(1 - pi / 4) r^2` along
/// the 36.2 long edge, 100.043 for the law described, but for its ends on the bulging sides, about 1.
/// 0.70.0 filled 84.173.
#[test]
fn a_spline_round_at_a_curved_corner_saved_by_0_70_0_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spline-round-at-curved-corner-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let measured = |s: &mut Session| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().unwrap().len(), 1, "{m}");
        m["bodies"][0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = 488_752.104_948_953_6;
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = measured(&mut s);
    assert!((shown - saved).abs() < 1e-9 * saved, "as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    let kept = measured(&mut s);
    assert!((kept - saved).abs() < 1e-9 * saved, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let described = |s: &mut Session, when: &str| {
        let filled = measured(s) - 488_667.932;
        assert!(filled > 100.043 - 1.5 && filled < 100.043, "{when}: the round fills {filled}");
    };
    described(&mut s, "after Undo");
    run(&mut s, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": "1.5 mm"}}));
    described(&mut s, "another first radius, which has no effect");
}
