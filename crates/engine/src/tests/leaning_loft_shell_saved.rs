//! A shell of a loft from a circle to a circle moved sideways, in designs saved by 0.69.0, which
//! built it, and by 0.70.0, which refused it (#36906). The volumes are held against a closed form in solidcore-ops `shell_leaning_loft.rs`,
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

/// The same loft in `leaning-loft-shell-refused-0.70.0.sc`: 0.70.0 hollowed it 3 mm thick,
/// refused 4 mm, and saved it so (`solidcraft-cli run --save --allow-errors`), as the solid loft
/// of `16 pi / 3 (20^2 + 20 * 16 + 16^2)` mm³. It opens as saved; the shell now builds, which is
/// said, and the hollow loft is shown. Undo shows the solid loft as saved, kept beside the timeline.
#[test]
fn a_leaning_loft_s_shell_refused_by_0_70_0_builds_when_opened_and_keeps_the_saved_loft() {
    let error = |s: &Session| {
        let id = s.doc.find_feature("Hollow").unwrap().id;
        s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
    };
    let solid = |s: &mut Session| {
        let want = 16.0 * std::f64::consts::PI / 3.0 * (400.0 + 320.0 + 256.0);
        let got = volume(s);
        assert!(rel(got, want) < 1e-9, "{got} against {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-loft-shell-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = error(&s);
    assert!(refused.as_deref().is_some_and(|e| e.contains("Bad CurveCusp")), "0.70.0 refused it: {refused:?}");
    solid(&mut s);
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Cone");
    assert!(s.doc.find_feature("Cone Saved Model").is_some(), "{said}");
    assert_eq!(error(&s), None, "the shell builds now");
    solid(&mut s);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(error(&s), None);
    holds(&mut s, 6782.929339170642);
}
