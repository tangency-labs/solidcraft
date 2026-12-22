//! A shell of a loft from a circle to a circle moved sideways, in a design saved by 0.69.0
//! (#36906). The volumes are held against a closed form in solidcore-ops `shell_leaning_loft.rs`,
//! which gives 6782.92897 and 5257.15245 mm³ for these two walls.

use super::*;

#[track_caller]
fn holds(s: &mut Session, want: f64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    assert_eq!(body["faces"], 4, "{m}");
    let got = body["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-6, "{got} against {want}");
}

/// From a circle of 20 to one of 16, 16 mm up and 6 mm aside, open at both ends, 4 mm thick: it
/// opens and rebuilds as saved, and builds again with a 3 mm wall.
#[test]
fn a_leaning_loft_s_shell_saved_by_0_69_0_rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-loft-shell-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 6782.929339170642;
    holds(&mut s, saved);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    holds(&mut s, saved);
    run(&mut s, "parameters.change", json!({"name": "wall", "expression": "3 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, 5257.152868987241);
}
