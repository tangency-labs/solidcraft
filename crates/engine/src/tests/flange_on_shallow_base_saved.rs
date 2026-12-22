//! An edge flange on a base shallower than its bend's setback, in a design saved by 0.69.0.

use super::*;

/// The one body's volume and face count.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// T = 2, R = 3: the bend starts 5 mm in from the edge, and the base is 4 mm deep. 0.69.0 built
/// the flange without its base, reaching to y = -1. Opened, it is shown as saved, the rebuild says
/// it came out differently and keeps it, and Undo shows the base alone with the flange's reason.
#[test]
fn a_flange_on_a_base_too_shallow_for_its_bend_saved_by_0_69_0_is_kept_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/flange-on-shallow-base-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // The bend 100·π/4·(5² − 3²) and the leg 100·2·15, without the base.
    let saved = 400.0 * std::f64::consts::PI + 3000.0;
    holds(&mut s, "when opened", saved, 8);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", saved, 8);
    run(&mut s, "edit.undo", json!({}));
    // The base alone: 100 × 4 × 2.
    holds(&mut s, "rebuilt", 800.0, 6);
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect();
    assert!(errors.len() == 1 && errors[0].contains("must reach at least 5.000 mm in from the edge"), "{errors:?}");
}
