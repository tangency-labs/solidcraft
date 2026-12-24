use super::*;

/// An L-shaped block with a round of varying radius in its inner corner (#39489).
fn inner_corner_round() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 57.47, "width": 30.21, "height": 57.57, "body_name": "P"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [28.735, 15.105, -1], "length": 57.47, "width": 30.21, "height": 59.57, "operation": "cut", "targets": ["P"]}),
    );
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[28.735, 15.105, 28.785]], "type": "variable", "start": [28.735, 15.105, 0], "radius": 3.445, "radius2": 5.291, "tangent_chain": false}),
    );
    s
}

/// The volume and the number of faces of the one body, with every step built.
fn measured(s: &mut Session, when: &str) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    assert_eq!(m["body_count"].as_u64(), Some(1), "{when}: {m}");
    (m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["faces"].as_u64().unwrap())
}

/// The area of the bottom: the L's, and what the round, of radius 3.445 there, fills.
fn bottom() -> f64 {
    57.47 * 30.21 - 28.735 * 15.105 + (1.0 - std::f64::consts::FRAC_PI_4) * 3.445 * 3.445
}

/// Its bottom face pushed in by 0.483: an upright slice over the bottom is taken off, and the round,
/// which widens upwards, keeps the hair outside it. The round starts upright, so its wall and the
/// slice's are tangent along the edge they share; the curve they cross in beside it is a cut there
/// and not a second reading of the edge.
#[test]
fn a_face_beside_a_round_in_an_inner_corner_is_pushed_in() {
    let mut s = inner_corner_round();
    let (whole, _) = measured(&mut s, "rounded");
    run(&mut s, "solid.press_pull", json!({"face": [17.241, 10.5735, 0], "distance": -0.483}));
    let (volume, faces) = measured(&mut s, "pushed in");
    let slice = 0.483 * bottom();
    assert!(rel(whole - volume, slice) < 1e-5, "{} against {slice}", whole - volume);
    // 0.70.0 and 0.71.0
    assert!(rel(volume, 74572.413696) < 1e-8, "{volume}");
    assert_eq!(faces, 11);
}

/// The same part saved by SolidCraft 0.71.0 opens and rebuilds as saved, with nothing said, and
/// takes a deeper push: 0.017 mm more of the same slice.
#[test]
fn a_face_pushed_in_beside_a_round_saved_by_0_71_0_rebuilds_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pushed-in-beside-a-varying-round-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (saved, faces) = measured(&mut s, "as saved");
    assert!(rel(saved, 74572.413696) < 1e-8 && faces == 11, "{saved}, {faces} faces");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    let (rebuilt, faces) = measured(&mut s, "rebuilt");
    assert!(rel(rebuilt, saved) < 1e-8 && faces == 11, "{rebuilt}, {faces} faces");
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "0.5"}}));
    let (deeper, _) = measured(&mut s, "pushed in further");
    assert!(rel(saved - deeper, 0.017 * bottom()) < 1e-4, "{} against {}", saved - deeper, 0.017 * bottom());
}
