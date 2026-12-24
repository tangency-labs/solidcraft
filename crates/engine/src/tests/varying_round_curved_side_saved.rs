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

/// #38190: a round of a cubic radius law along such an edge.
#[test]
fn a_spline_round_at_a_curved_corner_saved_by_0_70_0_builds_when_opened() {
    keeps_its_round("spline-round-at-curved-corner-0.70.0.sc", 488_752.104_948_953_6, "1.5 mm", "1.53 mm");
}
