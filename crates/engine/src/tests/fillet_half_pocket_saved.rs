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

/// #37447: `fillet-half-pocket-past-its-wall-<version>.sc`, saved by SolidCraft 0.69.0 and 0.70.0, is a
/// 28 x 28 x 8 box with a half-round pocket of radius 10, 1 deep. The rim is rounded by 0.8, then the
/// floor's edge by 0.5, which rolls past the 0.2 left of the wall onto the rim's round. A side of the
/// box is then moved out by 2.
///
/// The volume is 28 * 28 * 8 less half a turn of the pocket's section, 6111.801558076189, and the
/// 2 * 28 * 8 the last step adds. The design opens as saved, and building it again
/// in the background gives the same part, so nothing is said.
#[test]
fn a_half_pocket_rounded_past_its_wall_opens_and_builds_again() {
    let want = 6111.801558076189 + 2.0 * 28.0 * 8.0;
    for version in ["0.69.0", "0.70.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("src/tests/fixtures/fillet-half-pocket-past-its-wall-{version}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, "shown as saved", want, 12);
        let said = s.settle_recheck(true).join(" ");
        assert!(said.is_empty(), "{version}: {said}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{version}: {:?}", s.model.results);
        holds(&mut s, "checked again", want, 12);
    }
}
