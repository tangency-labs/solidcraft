use super::*;

/// #3058: `import-half-ball-inside-out-0.72.0.sc`, saved by the 0.72.0 release CLI, holds one
/// imported STEP solid, `half ball`: half a ball of radius 7 written inside out, its flat side in
/// two half discs and tilted. 0.72.0 kept it inside out, with no volume it could measure. This
/// build turns it as it reads it (the exchange family's pending result version,
/// `exchange-solid-with-a-pole-turned-outward.txt`). Opened, the design is shown as saved, and the
/// rebuild then gives it its volume, `2/3 π 7³`, and says so. The saved body, which no later step
/// could use, is not kept.
#[test]
fn a_half_ball_saved_inside_out_by_0_72_0_rebuilds_with_its_volume() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/import-half-ball-inside-out-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let m = run(&mut opened, "inspect.measure", json!({}));
    assert!(m["bodies"][0]["error"].as_str().unwrap().contains("nonpositive mass or volume"), "shown as 0.72.0 saved it: {m}");
    let said = opened.settle_recheck(true);
    let [line] = said.as_slice() else { panic!("one line: {said:?}") };
    assert!(line.starts_with("half ball came out differently") && line.contains("718.378 mm³ rebuilt"), "{line}");
    assert!(line.ends_with("it is shown as rebuilt"), "{line}");
    let m = run(&mut opened, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    assert!(bodies[0]["closed"] == true && bodies[0]["kernel"]["faces"] == 3, "one closed solid: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), 2.0 / 3.0 * PI * 343.0) < 1e-9, "{m}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
