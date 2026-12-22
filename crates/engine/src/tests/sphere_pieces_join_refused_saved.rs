use super::*;

/// Each body's name, volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9);
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The error the step `name` was left with.
fn refusal(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}")).error.clone()
}

/// #33723: `sphere-pieces-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, holds two pieces of
/// one ball of radius 480 about (2400, 480, 600), and their join (Joined): Lower, the quarter of
/// its lower half from 345 to 75 degrees, and Upper, its upper half, turned about Z by a
/// parameter. 0.69.0 joined them at 0 degrees. Changed to 180, the seam of Upper's sphere runs
/// through Lower's, and it refused the join and saved the two pieces.
///
/// Together they are 1/8 + 1/2 of the ball whichever way Upper is turned: one body with the
/// sphere, the quarter's two sides and the rest of the flat face. The design opens as saved, the
/// note says it came out differently, and Undo shows the pieces joined.
#[test]
fn sphere_pieces_join_refused_saved_by_0_69_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sphere-pieces-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Lower", 57905835.790967084, 4), ("Upper", 231623343.16386825, 2)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Joined").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Lower came out differently"), "{said}");
    assert_eq!(refusal(&s, "Joined"), None, "it builds now");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let ball = 4.0 / 3.0 * PI * 480.0 * 480.0 * 480.0;
    assert!(rel(saved[0].1, ball / 8.0) < 1e-9 && rel(saved[1].1, ball / 2.0) < 1e-9);
    holds(&mut s, "rebuilt", &[("Lower", ball * 5.0 / 8.0, 4)]);
}
