//! Two mirrored halves of a nose stitched, in a design saved by 0.69.0, which left them open (#28764).

use super::*;

/// Whether the one body is closed. A closed one must hold 999.998121 mm³.
#[track_caller]
fn closed(s: &mut Session, when: &str) -> bool {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let b = &m["bodies"][0];
    let closed = b["closed"].as_bool().unwrap();
    if closed {
        let volume = b["volume_mm3"].as_f64().unwrap();
        assert!((volume - 999.998121).abs() < 1e-5, "{when}: {volume}");
    }
    closed
}

/// A half turn of a spline and its mirror image in XY, joined by Stitch with `allow_open`. 0.69.0
/// measured a gap between edges that coincide and saved the body open. Opened, it is shown as
/// saved, the rebuild says it came out differently and keeps it, and Undo shows it closed.
#[test]
fn a_mirrored_nose_saved_open_by_0_69_0_builds_closed_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-mirrored-nose-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(!closed(&mut s, "when opened"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    assert!(!closed(&mut s, "kept as saved"));
    run(&mut s, "edit.undo", json!({}));
    assert!(closed(&mut s, "rebuilt"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
