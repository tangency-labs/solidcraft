//! A dogbone at a corner a hair more open than its largest angle, in a design saved by 0.69.0.

use super::*;

/// The one body's volume and face count.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// One wall of the pocket is 0.0028° off square, so 0.69.0 relieved three of its four corners.
/// Opened, it is shown as saved, the rebuild says it came out differently and keeps it, and Undo
/// shows all four relieved.
#[test]
fn a_dogbone_corner_skipped_by_0_69_0_is_relieved_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/dogbone-corner-off-square-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "when opened", 10296.852974498, 14);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", 10296.852974498, 14);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 10289.147892320, 15);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
