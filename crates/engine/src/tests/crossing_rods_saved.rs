use super::*;

/// The volume, in one body of three pieces with 180 faces, of `rods-with-heads-joined-0.71.0.sc`.
#[track_caller]
fn holds(s: &mut Session, when: &str) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let body = &m["bodies"][0];
    assert_eq!((body["closed"].as_bool(), body["faces"].as_u64()), (Some(true), Some(180)), "{when}: {m}");
    let volume = body["volume_mm3"].as_f64().unwrap();
    let expected = 18.0 * 1528.0 / 3.0 * PI - 27.0 * 16.0 * 8.0 / 3.0;
    assert!((volume - expected).abs() < 0.01, "{when}: {volume} mm3, expected {expected}");
}

/// Eighteen rods with heads, nine each way on a 14 mm grid and all a hair out of line, joined by
/// SolidCraft 0.71.0 at the finer tolerance their far-apart end discs give. The design opens as it
/// was saved and rebuilds to the same body, with nothing said and nothing unsaved. At the rods' own
/// tolerance the join is refused, and the rebuilt design would be 18 separate rods.
///
/// The volume: a rod is a cylinder of radius 2, 48 long, between two heads of radius 6, 3 long,
/// each with a cone from 6 to 4 over 2: 1528 pi / 3. The 27 crossings each hold 16 r^3 / 3 twice.
#[test]
fn rods_with_heads_joined_by_0_71_0_rebuild_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rods-with-heads-joined-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    holds(&mut s, "rebuilt");
}
