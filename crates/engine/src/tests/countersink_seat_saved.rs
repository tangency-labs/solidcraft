//! A countersink's seat moved past its cone's tip with Offset Face, in designs saved by 0.69.0.

use super::*;

/// The one body's volume, against the closed form for the seat moved `d` off the material: a
/// block 40 x 30 x 16 with a hole r 2, a well r 4 up to 4.5 from its foot and a 45 degree seat
/// between them. Both the seat's circles drop `d√2`, so the ring r 2 to 4 gains `12 pi d√2`.
#[track_caller]
fn seat_moved(s: &mut Session, d: f64) {
    let whole = 19200.0 - 64.0 * PI;
    let seat = PI * 2.0 / 3.0 * (16.0 + 8.0 + 4.0) - 8.0 * PI;
    let want = whole - 12.0 * PI * 4.5 - seat + 12.0 * PI * d * 2f64.sqrt();
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-5, "{d}: {got} against {want}");
}

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    opened
}

/// Moved 1.4, which 0.69.0 built: the same solid when rebuilt, with nothing said. Its distance
/// changed to 2 mm, where the cone's tip is below the hole's old edge and 0.69.0 refused, builds.
#[test]
fn a_countersinks_seat_saved_by_0_69_0_reopens_and_moves_past_its_tip() {
    let mut opened = open("countersink-seat-0.69.0.sc");
    seat_moved(&mut opened, 1.4);
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    seat_moved(&mut opened, 1.4);
    run(&mut opened, "parameters.change", json!({"name": "drop", "expression": "2 mm"}));
    seat_moved(&mut opened, 2.0);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// Changed to 2 mm in 0.69.0, whose Offset Face failed and left the seat where it was: opened,
/// the part is shown as saved, the rebuild says it came out differently, and Undo shows it moved.
#[test]
fn a_countersinks_seat_refused_by_0_69_0_builds_when_opened() {
    let mut opened = open("countersink-seat-refused-0.69.0.sc");
    seat_moved(&mut opened, 0.0);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    seat_moved(&mut opened, 0.0);
    run(&mut opened, "edit.undo", json!({}));
    seat_moved(&mut opened, 2.0);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
