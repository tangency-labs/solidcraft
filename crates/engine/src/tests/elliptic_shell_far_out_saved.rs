//! A thin shell of an imported elliptic block far from the origin, in a design saved by 0.69.0.

use super::*;

/// The one body's volume and face count.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// A block 40 x 30 x 20 with elliptic walls, imported 1 m from the origin on each axis, and a shell
/// whose wall was changed from 0.03 to 0.06 mm. 0.69.0 refused that wall and saved the block
/// whole. Opened, it is shown as saved, the rebuild says it came out differently and keeps it,
/// and Undo shows it built.
#[test]
fn a_thin_shell_refused_by_0_69_0_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-elliptic-shell-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "when opened", 23999.58796447372, 10);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", 23999.58796447372, 10);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 238.95947631017316, 19);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
