//! A disc trimmed from a 16384 mm square sheet, thickened and shelled through its round wall, saved
//! by 0.69.0 (#34865). 0.69.0 makes that wall of two faces, and the Shell opens the one it picked;
//! were the wall one face, the Shell would open all of it and leave two plates.

use super::*;

/// The hollow disc as 0.69.0 made it: one body with one shell.
#[track_caller]
fn is_as_saved(s: &mut Session) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let disc: Vec<&Value> = bodies.iter().filter(|b| b["name"] == "T").collect();
    assert_eq!((bodies.len(), disc.len()), (2, 1), "{m}");
    assert_eq!((disc[0]["faces"].as_u64(), disc[0]["kernel"]["shells"].as_u64()), (Some(12), Some(1)), "{m}");
    let volume = disc[0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(volume, 36_604_344_462.0) < 1e-6, "{volume}");
}

#[test]
fn a_shelled_large_disc_saved_by_0_69_0_stays_one_hollow_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thickened-large-disc-shelled-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    is_as_saved(&mut s);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    is_as_saved(&mut s);
    run(&mut s, "timeline.compute_all", json!({}));
    is_as_saved(&mut s);
}
