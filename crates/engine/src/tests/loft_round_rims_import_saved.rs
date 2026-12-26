use super::*;

/// #33440: `import-loft-uneven-arcs-0.69.0.sc`, saved by the 0.69.0 release CLI, holds one imported
/// STEP solid (`loft`): four ruled spline faces between a round rim of radius 40 at z = 0 and one
/// of radius 30 at z = 400, whose nets write the rims as arcs of 11.25 degrees and of 5e-6 rad in
/// turn (the loft of solidcore-step's
/// `a_loft_whose_nets_write_their_round_rims_as_uneven_arcs_is_read_with_no_kernel`, 400 long).
/// 0.69.0 left all four out, so it saved an open body of the two flat ends alone, `π (40² + 30²)`
/// of area. This build has the faces' exact pcurves (the exchange family's pending result version,
/// `exchange-circle-rim-on-a-net-of-arcs.txt`). Opened, the design is shown as saved, the rebuild
/// says the import came out differently and keeps the saved body, and Undo shows it rebuilt: one
/// closed solid of six faces and 1546629.103244 mm³, the volume integrated over the ruled faces
/// from the rims' points alone (Gauss-Legendre, 40 points a span), with no kernel.
#[test]
fn a_loft_import_saved_open_by_0_69_0_rebuilds_closed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/import-loft-uneven-arcs-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let shown_as_saved = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        assert!(bodies[0]["closed"] == false && bodies[0]["faces"] == 2, "{when}: {m}");
        assert!(rel(bodies[0]["area_mm2"].as_f64().unwrap(), 2500.0 * PI) < 1e-9, "{when}: {m}");
    };
    shown_as_saved(&mut opened, "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("loft came out differently") && said[0].contains("Undo shows the rebuilt one"), "{said:?}");
    shown_as_saved(&mut opened, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let m = run(&mut opened, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    assert!(bodies[0]["closed"] == true && bodies[0]["faces"] == 6, "one closed solid: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), 1546629.103244) < 1e-9, "{m}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
