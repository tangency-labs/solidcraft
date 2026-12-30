//! #41868: a loft from a circle through a heptagon to a circle, in a design saved by 0.74.0, which refused
//! its shell at walls 0.73.0 builds.

use super::*;

/// `loft-shell-refused-0.74.0.sc`: 0.74.0 refused the 1 mm wall and saved the design so (`solidcraft-cli run
/// --save --allow-errors`), as the solid loft. It opens as saved; the shell now builds, which is said, and
/// the hollow loft is shown, with 0.73.0's volume. Undo shows the solid loft as saved, kept beside the
/// timeline.
#[test]
fn a_loft_s_shell_refused_by_0_74_0_builds_when_opened_and_keeps_the_saved_loft() {
    let error = |s: &Session| {
        let id = s.doc.find_feature("Hollow").unwrap().id;
        s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
    };
    let holds = |s: &mut Session, want: f64| {
        let got = volume(s);
        assert!(rel(got, want) < 1e-6, "{got} against {want}");
    };
    let solid = 1730.594772;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-refused-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = error(&s);
    assert!(refused.as_deref().is_some_and(|e| e.contains("no longer meet at their corner")), "0.74.0 refused it: {refused:?}");
    holds(&mut s, solid);
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "P");
    assert!(s.doc.find_feature("P Saved Model").is_some(), "{said}");
    assert_eq!(error(&s), None, "the shell builds now");
    holds(&mut s, solid);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(error(&s), None);
    holds(&mut s, 758.651_583);
}
