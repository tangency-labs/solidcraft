use super::*;
use std::f64::consts::PI;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "A" && bodies[0]["faces"] == 8, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {m} against {volume}");
}

/// The volume of the 40 x 40 x 10 plate and its boss (radius 8, 0.5 high) with the boss's top rim
/// rounded `r` past its foot. In the half plane through the axis the round's circle has its centre
/// `r` in from the rim and `r` down from the top, and meets the plate `s = sqrt(r^2 - (r - h)^2)`
/// out from the centre. What is left of the boss is the disc of radius `8 - r` and, over each
/// height, the circle's reach `x` past it, so the boss is `int pi (8 - r + x)^2 dz` for `z` from
/// `r - h` to `r` above the centre, with `x^2 = r^2 - z^2`.
fn rounded(r: f64) -> f64 {
    let (h, c) = (0.5_f64, 8.0 - r);
    let low = r - h;
    let segment = 0.5 * (r * r * (PI / 2.0 - cad_geom::det::asin(low / r)) - low * (r * r - low * low).sqrt());
    let squares = r * r * h - (r * r * r - low * low * low) / 3.0;
    16000.0 + PI * (c * c * h + 2.0 * c * segment + squares)
}

/// `reduced-rim-round-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): a plate
/// with a boss 0.5 high, the boss's top rim rounded 0.8904 with `fit: "reduce"` (Rim). 0.70.0 could
/// not build a round wider than the boss is high, so it made a smaller one, which takes 2.659 mm³.
///
/// The design opens as saved and, built again, keeps the round it was saved with. An edit of the
/// radius says that the round now gets the size asked for, and it does: at 1 mm, and at 0.8904 again.
#[test]
fn a_rim_round_0_70_0_reduced_is_kept_as_saved_and_has_its_full_size_once_edited() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reduced-rim-round-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 16097.871846896032;
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    holds(&mut s, "built again", saved);
    let edited = run(&mut s, "timeline.edit", json!({"feature": "Rim", "set": {"radius": "1 mm"}}));
    assert!(edited["note"].as_str().is_some_and(|n| n.contains("had kept the smaller radius it was saved with")), "{edited}");
    holds(&mut s, "at 1 mm", rounded(1.0));
    run(&mut s, "timeline.edit", json!({"feature": "Rim", "set": {"radius": "0.8904 mm"}}));
    holds(&mut s, "at 0.8904 mm", rounded(0.8904));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
}
