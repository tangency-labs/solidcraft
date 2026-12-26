use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{when}");
    let (v, f) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-9 && f == faces, "{when}: {v} with {f} faces, not {volume} with {faces}");
}

/// #37198: `fillet-thin-round-end-<version>.sc`, saved by SolidCraft 0.69.0 and 0.70.0, is a bar whose
/// side leans and turns upright through an arc, with a slanted step cut across it. Four edges along
/// its end are rounded at once, by 0.027 (0.69.0) and by 0.02 (0.70.0). Where the round on the arc
/// ends, the curve in which it meets the side runs along the round's own rail, where the two are
/// almost tangent. Later builds stopped that curve at a knot of the round and refused the fillet at
/// some sizes, these two among them.
///
/// The volumes are those of the versions that saved the designs. 0.69.0 gives the second one too, to
/// the last digit. Each design opens as saved, and building it again in the background gives
/// the same part, so nothing is said.
#[test]
fn a_thin_round_that_ends_on_an_arc_opens_and_builds_again() {
    for (version, want) in [("0.69.0", 22.276423713669672), ("0.70.0", 22.276680735501976)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/fillet-thin-round-end-{version}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, "shown as saved", want, 16);
        let said = s.settle_recheck(true).join(" ");
        assert!(said.is_empty(), "{version}: {said}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{version}: {:?}", s.model.results);
        holds(&mut s, "checked again", want, 16);
    }
}
