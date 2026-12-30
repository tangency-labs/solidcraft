use super::*;

/// #37607: `slot-across-two-breaks-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is the imported
/// block of `spline_wall_two_breaks_a_hair_apart.step` with a box cut (Box1) 6 long and 4 high that
/// stopped short of the spline wall, whose width was then changed from 10 to 50, across the wall.
/// 0.69.0 refused that cut, and saved the block whole.
///
/// Cut, the slot takes 4 times the area under the wall between x = 17 and x = 23 from the block's
/// 8707 mm³, which leaves 8217.327126182356 mm³. The design opens as saved, then shows it cut, the
/// note naming the step that builds now, and Undo shows it as saved.
#[test]
fn a_slot_0_69_0_refused_across_two_breaks_builds_when_its_design_is_opened() {
    let near = |s: &mut Session, want: f64, when: &str| {
        let got = volume(s);
        assert!((got - want).abs() < 1e-3, "{when}: {got} against {want}");
    };
    let refused = |s: &Session| s.model.results.iter().any(|r| r.name == "Box1" && r.error.is_some());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/slot-across-two-breaks-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    near(&mut s, 8707.0, "shown as saved");
    assert!(refused(&s), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!refused(&s), "it builds now: {:?}", s.model.results);
    near(&mut s, 8217.327126182356, "cut");
    crate::tests::rebuilt_then_undone(&mut s, &said, "W");
    near(&mut s, 8707.0, "Undo: as saved");
    run(&mut s, "edit.redo", json!({}));
    near(&mut s, 8217.327126182356, "cut again");
}
