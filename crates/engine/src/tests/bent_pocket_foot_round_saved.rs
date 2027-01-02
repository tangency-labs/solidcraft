use super::*;

/// `foot-round-over-a-bent-pocket-0.78.0.sc`, saved by SolidCraft 0.78.0 (`solidcraft-cli run --save`):
/// a floor 40 x 30 x 10 with a step 10 deep and 12 high on it and an L-shaped pocket 2 deep in it, its
/// walls drafted 10 degrees, and the step's foot rounded `foot` = 5 mm over the pocket (#44952). 0.78.0
/// left the pocket open straight up through the round, 2.680 mm3 too large.
///
/// By hand, the pocket's walls carried on up at their lean: 16883.356068 mm3 at 5 mm and 16846.036518 at
/// 4.5 (the section times the length less what the pocket leaves open, as told at
/// `a_foot_blend_over_an_opening_of_any_shape_ends_on_its_leaning_walls`).
///
/// The design opens as saved, says that the body comes out differently, and keeps the saved one; Undo
/// shows the one built now.
#[test]
fn a_foot_round_over_a_bent_pocket_saved_by_0_78_0_is_kept_until_rebuilt() {
    #[track_caller]
    fn holds(s: &mut Session, when: &str, want: f64, faces: u64) {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{when}: {errors:?}");
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["closed"] == true && bodies[0]["faces"] == faces, "{when}: {m}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-5, "{when}: {got} against {want}");
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/foot-round-over-a-bent-pocket-0.78.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 16_886.035_808_5;
    holds(&mut s, "shown as saved", saved, 19);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved, 19);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "built now", 16_883.356_068, 16);
    run(&mut s, "parameters.change", json!({"name": "foot", "expression": "4.5 mm"}));
    holds(&mut s, "at 4.5 mm", 16_846.036_518, 16);
}
