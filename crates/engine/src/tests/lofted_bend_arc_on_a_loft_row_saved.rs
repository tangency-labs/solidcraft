use super::*;

/// The import's warning, empty where it has none.
fn import_warning(s: &Session) -> String {
    let import = s.model.results.iter().find(|r| r.name == "part").expect("the import");
    assert!(import.error.is_none(), "{:?}", import.error);
    import.warning.clone().unwrap_or_default()
}

/// #38593: `lofted-bend-arc-on-a-loft-row-0.71.0.sc`, saved by SolidCraft 0.71.0, is an imported STEP
/// file that SolidCraft 0.71.0 wrote: a bracket bent through a loft. The loft's face ends at z = 57 on
/// the extrusion's circle of radius 5, which is the face's end row, the same arc at another pace.
/// 0.71.0 gave that edge the row's straight line in (u, v) as its trim, 0.041 mm off the circle at
/// equal parameter, and raised its tolerance to cover it: the import says the edge lies off its faces
/// and the part needs repair, and Midsurface refused it.
///
/// The design is first shown as saved, with that warning. Rebuilt, it is the same shape, the circle's
/// pcurve the row's line at the circle's own pace, proved within 1e-3 mm: the part no longer needs
/// repair, and Midsurface builds its middle surface, which it refuses on the body as saved.
#[test]
fn a_lofted_bend_0_71_0_read_with_an_edge_off_its_face_is_rebuilt_with_it_on_the_face() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/lofted-bend-arc-on-a-loft-row-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = import_warning(&s);
    assert!(saved.contains("1 edges lie off their faces' surfaces"), "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("no longer built"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = import_warning(&s);
    assert!(!rebuilt.contains("needs repair"), "{rebuilt}");
    run(&mut s, "component.activate", json!({"component": "lofted-bend"}));
    run(&mut s, "surface.midsurface", json!({"body": "Part", "body_name": "Mid"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.iter().any(|b| b["name"] == "Mid"), "{m}");
}
