//! A shell of a quarter ring with a rounded open end, in a design saved by 0.69.0.

use super::*;

/// The one body's volume and face count.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// A quarter ring rounded 3 mm at its open end, and a shell whose wall was changed from 3.2 to 1.5
/// mm. 0.69.0 refused it and saved the ring whole. Opened, it is shown as saved, the rebuild says it came out differently and keeps it,
/// and Undo shows it built.
#[test]
fn a_ring_with_a_rounded_open_end_refused_by_0_69_0_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-ring-rounded-open-end-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "when opened", 5851.73570274224, 7);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", 5851.73570274224, 7);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 2335.981922435683, 14);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Behaviour decision 224: a block with a rounded end of radius 10.8, 36 x 21.6 x 12, shelled 2 mm outward with
/// that end open and saved by SolidCraft 0.76.0, whose opened end grew to a radius of 12.8. Here it stays
/// where it was. The part opens as saved, the message says it came out differently, and Undo shows the
/// rebuilt one. By hand: 38 x 25.6 and the half disc, 16 high, less 36 x 21.6 and the half disc, 12 high.
#[test]
fn a_shell_whose_opened_round_end_grew_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-outward-round-end-0.76.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((saved - 7486.5666401812405).abs() < 1e-6, "{saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-9, "the saved part stays shown");
    run(&mut opened, "edit.undo", json!({}));
    let end = std::f64::consts::PI * 10.8 * 10.8 / 2.0;
    let want = (38.0 * 25.6 + end) * 16.0 - (36.0 * 21.6 + end) * 12.0;
    let got = volume(&mut opened);
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
