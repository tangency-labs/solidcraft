use super::*;

/// #42935: a part cut out of one turned from the same profile 0.00002 mm further out, as 0.77.0 saved
/// it. Check Body called that shell wrong. Its shape was right and stays: worked out again it has the
/// same volume, and Check Body finds nothing. (How many faces its two thin sides come in isn't asked:
/// a build with debug checks parts them otherwise than a release does, before this change too.)
#[test]
fn a_shell_between_close_turned_parts_saved_by_0_77_0_is_sound_once_rebuilt() {
    let measured = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Q"]}));
        let found = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        // the volume by hand, from `close_turned_parts_cut_off_between_two_points_leave_a_sound_shell`
        assert!((found - 9.64705).abs() < 2e-3 * 9.64705, "{when}: {found}");
    };
    let errors = |s: &mut Session| run(s, "inspect.check_body", json!({"bodies": ["Q"]}))["bodies"][0]["errors"].clone();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/close-turned-parts-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    measured(&mut s, "shown as saved");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, "rebuilt");
    assert_eq!(errors(&mut s), json!(0));
}
