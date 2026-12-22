//! An inside round that ends on a slanted wall where it bends away, in a design saved by 0.69.0.

use super::*;

/// The one body's volume and face count.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// The round's radius was changed from 3 to 8 mm, which 0.69.0 refused: it saved the part without
/// the round. The volume with it is the one 0.69.0 gives where the round is made before the wall
/// is cut. Opened, it is shown as saved, the rebuild says it came out differently and keeps it,
/// and Undo shows it built.
#[test]
fn a_round_past_a_slanted_wall_refused_by_0_69_0_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-past-slanted-wall-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "when opened", 33891.1479385595, 10);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", 33891.1479385595, 10);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 33963.69072113101, 11);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
