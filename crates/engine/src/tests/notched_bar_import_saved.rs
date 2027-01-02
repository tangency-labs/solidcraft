use super::*;

/// #43429: `import-notched-bar-0.77.0.sc`, saved by the 0.77.0 release CLI, holds one imported STEP
/// solid: a bar 26 x 26 x 34 with a notch 2.6 deep in one side. Its wall is one spline face, and a
/// bowed edge of the notch crosses that face's start line twice. 0.77.0 left the wall out, so it
/// saved an open body of the six other faces.
///
/// The design opens as saved. The body follows its STEP file (#41275), so once rebuilt it is shown as
/// rebuilt, and the notes say so: the bar's section, a square less 2/3 at each corner, less the
/// notch, `∮ y dz = 137/3`, both before the scaling by 1.3 across and 1.7 along the bar.
#[test]
fn a_notched_bar_0_77_0_saved_open_after_its_import_rebuilds_closed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/import-notched-bar-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "shown as 0.77.0 saved it: {m}");
    assert!(bodies[0]["closed"] == false && bodies[0]["faces"] == 6, "shown as 0.77.0 saved it: {m}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    assert!(bodies[0]["closed"] == true && bodies[0]["faces"] == 7, "one closed solid: {m}");
    let want = ((400.0 - 8.0 / 3.0) * 20.0 - 137.0 / 3.0 * 2.0) * 1.3 * 1.3 * 1.7;
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), want) < 1e-9, "{m}");
    assert!(s.undo.is_empty());
}

/// #43429: `import-touching-bar-0.80.0.sc`, saved by the 0.80.0 release CLI, holds one imported STEP
/// solid: a bar 24 x 24 x 30 with a notch 2.4 deep in one side. A bowed edge of the notch touches the
/// wall's start line in one point and stays on one side of it. 0.80.0 left the wall out.
/// The design stays as it was saved, and Undo shows the body rebuilt with the wall.
///
/// The notch before the scaling by 1.2 across and 1.5 along the bar, `∫ y dz` over its far side less
/// its near side: `12 (3.24 + 5.5) / 2 - (3 (1.44 - 4) / 2 + 9 (1.44 - 0.96 - 0.36 + 3.24) / 4)`.
#[test]
fn a_bar_whose_notch_touches_the_start_line_saved_open_by_0_80_0_rebuilds_closed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/import-touching-bar-0.80.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "shown as 0.80.0 saved it: {m}");
    assert!(bodies[0]["closed"] == false && bodies[0]["faces"] == 6, "shown as 0.80.0 saved it: {m}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one instead"), "{said}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!(m["bodies"][0]["closed"] == false && m["bodies"][0]["faces"] == 6, "kept as 0.80.0 saved it: {m}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    assert!(bodies[0]["closed"] == true && bodies[0]["faces"] == 7, "one closed solid: {m}");
    let want = ((400.0 - 8.0 / 3.0) * 20.0 - 48.72 * 2.0) * 1.2 * 1.2 * 1.5;
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), want) < 1e-9, "{m}");
}
