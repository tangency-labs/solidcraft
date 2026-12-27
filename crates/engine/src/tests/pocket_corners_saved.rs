//! Rounds in the corners of a pocket whose rim is already rounded, in a design saved by 0.69.0.

use super::*;

/// The one body's volume and face count.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// A block 40 x 30 x 20 with a pocket 10 mm deep, its rim rounded 2 mm, and a 2 mm round on the four
/// upright corners below it, which 0.69.0 refused. Each corner of radius 2 and height 8 gains
/// `(1 - pi/4) 2² 8`. Opened, it is shown as saved, the rebuild says it came out differently and keeps it,
/// and Undo shows it built.
#[test]
fn four_pocket_corners_refused_by_0_69_0_build_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pocket-corners-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "when opened", 20508.86133772513, 16);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", 20508.86133772513, 16);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 20508.86133772513 + 4.0 * (1.0 - PI / 4.0) * 4.0 * 8.0, 24);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
