//! A shell beside a wall that is short over a part of its height only, in a design saved by
//! 0.71.0, which made its wall too thin (#38871).

use super::*;

/// The one body's volume.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, volume) < 1e-8, "{when}: {got} against {volume}");
}

/// A 30 x 24 x 20 block with three slots that cross, two 3 high and one 2 high, shelled 2 with
/// the bottom open. 0.71.0 made 5660.8336 mm³, with a wall of 1.635 mm beside the lower slot. The
/// block less its hollow, every slot moved out by 2, is 5661.299498 mm³ (`shell_slots_meet.rs` in
/// solidcore-ops works it out). Opened, the body is shown and kept as saved, the note says it came
/// out differently, and Undo shows the right one.
#[test]
fn a_wall_made_too_thin_by_0_71_0_is_right_when_its_design_is_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-short-wall-part-height-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let saved = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((saved - 5660.8336).abs() < 1e-3, "{saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 5_661.299_497_698);
}
