use super::*;

/// #42952: `import-scaled-ball-without-corner-0.76.0.sc`, saved by the 0.76.0 release CLI, holds one
/// imported STEP solid: a ball of radius 19.387 with one corner cut out, scaled 1.05 times along Y.
/// 0.76.0 left the ball's own face out, so it saved an open body of the three flat faces alone. Each
/// is a quarter of an ellipse: `π r² (1 + 2 * 1.05) / 4` together.
///
/// The design opens as saved. The body follows its STEP file (#41275), so once rebuilt it is shown as
/// rebuilt, seven eighths of the ball, `7/8 * 4/3 π r³ * 1.05`, and the notes say so. No saved body is
/// put beside it, so there is nothing to undo.
#[test]
fn a_scaled_ball_0_76_0_saved_open_after_its_import_rebuilds_closed() {
    let r: f64 = 19.387;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/import-scaled-ball-without-corner-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "shown as 0.76.0 saved it: {m}");
    assert!(bodies[0]["closed"] == false && bodies[0]["faces"] == 3, "shown as 0.76.0 saved it: {m}");
    assert!(rel(bodies[0]["area_mm2"].as_f64().unwrap(), PI * r * r * 3.1 / 4.0) < 1e-6, "shown as 0.76.0 saved it: {m}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    assert!(bodies[0]["closed"] == true && bodies[0]["faces"] == 4, "one closed solid: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), 7.0 / 6.0 * PI * r * r * r * 1.05) < 1e-7, "{m}");
    assert!(s.undo.is_empty());
}
