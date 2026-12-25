use super::*;

/// #35860: `import-cone-past-its-apex-0.69.0.sc`, saved by the 0.69.0 release CLI, holds one
/// imported STEP solid (`frustum`): from a floor of radius 2 at z = 0 to a lid of radius 5 at
/// z = 3, its cone written from the far side of its tip (radius 4 at z = -6, axis down, 45
/// degrees). 0.69.0 left the cone's face out, so it saved an open body of the floor and the lid
/// alone, `π (2² + 5²)` of area. This build reads the face (the exchange family's pending result
/// version, `exchange-step-cone-past-its-apex.txt`). Opened, the design is shown as saved, the
/// rebuild says the import came out differently and keeps the saved body, and Undo shows it
/// rebuilt: one closed solid of `π h (R² + R r + r²) / 3 = 39 π` = 122.522 mm³.
#[test]
fn an_import_with_a_cone_past_its_apex_saved_open_by_0_69_0_rebuilds_closed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/import-cone-past-its-apex-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let shown_as_saved = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        assert!(bodies[0]["closed"] == false && bodies[0]["faces"] == 2, "{when}: {m}");
        assert!(rel(bodies[0]["area_mm2"].as_f64().unwrap(), 29.0 * PI) < 1e-9, "{when}: {m}");
    };
    shown_as_saved(&mut opened, "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("frustum came out differently") && said[0].contains("Undo shows the rebuilt one"), "{said:?}");
    shown_as_saved(&mut opened, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let m = run(&mut opened, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    assert!(bodies[0]["closed"] == true && bodies[0]["faces"] == 3, "one closed solid: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), 39.0 * PI) < 1e-9, "{m}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
