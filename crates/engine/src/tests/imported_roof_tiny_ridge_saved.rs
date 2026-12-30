use super::*;

/// The roof's faces, edges and vertices, whether it is closed, and its volume.
fn roof(s: &mut Session, when: &str) -> ([u64; 3], bool, f64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{when}: {m}");
    let count = |what: &str| bodies[0][what].as_u64().unwrap();
    (["faces", "edges", "vertices"].map(count), bodies[0]["closed"] == true, bodies[0]["volume_mm3"].as_f64().unwrap())
}

/// #42664: `imported-roof-tiny-ridge-0.76.0.sc`, saved by the 0.76.0 release CLI, holds one imported
/// STEP solid (`roof`, made up): five flat faces, about 2 mm by 20 mm and 8 mm high, whose ridge is an
/// edge 0.0046 mm long beside one that lies a little off its faces. 0.76.0 read it as needing repair and
/// refused a cut away from the ridge. This build makes the ridge a point (the exchange family's
/// pending result version, `exchange-short-edge-beside-a-loose-one.txt`), in the check that runs beside
/// the import. The design opens as it was saved; rebuilt, with that check ended, it is the same roof
/// without the ridge, which takes the cut.
#[test]
fn an_import_with_a_tiny_ridge_saved_by_0_76_0_keeps_its_shape() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-roof-tiny-ridge-0.76.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let (counts, closed, saved) = roof(&mut opened, "shown as 0.76.0 saved it");
    assert_eq!((counts, closed), ([5, 9, 6], true));
    assert!(rel(saved, 107.03465780408399) < 1e-9, "{saved}");
    let said = opened.settle_recheck(true);
    for (_, checks) in opened.model.running_import_checks() {
        checks.wait();
    }
    opened.settle_import_checks();
    let (counts, closed, whole) = roof(&mut opened, "rebuilt");
    assert_eq!((counts, closed), ([5, 8, 5], true), "{said:?}");
    // (each end of the ridge moves by half its length)
    assert!((whole - saved).abs() < 0.3, "{whole}");
    let far = json!({"length": 0.4, "width": 2.0, "height": 2.0, "corner": [0.8, 2.0, -1.0], "operation": "cut", "targets": ["roof"]});
    run(&mut opened, "solid.box", far);
    let (_, closed, left) = roof(&mut opened, "cut");
    assert!(closed && (whole - left - 0.8).abs() < 2e-3, "{} went", whole - left);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
