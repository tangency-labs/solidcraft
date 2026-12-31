use super::*;

/// `round-beside-a-duct-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run --save`): a
/// block with a square window, the feet of two of its walls chamfered 1 and 0.8 mm, a duct of
/// 0.4 x 0.4 mm through one of these walls between the two chamfers' planes, and the upright edge between
/// them rounded `corner` = 3 mm. 0.76.0 ended the round on one chamfer alone and left out 0.94 mm3.
///
/// That round is refused now (told at solidcore-ops' test of this duct). The design opens with the
/// body as saved and the feature says what to do; Undo shows the part without the round.
#[test]
fn a_round_beside_a_duct_saved_by_0_76_0_is_kept_with_the_reason() {
    #[track_caller]
    fn holds(s: &mut Session, when: &str, want: f64) {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["closed"] == true, "{when}: {m}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, want) < 1e-9, "{when}: {got} against {want}");
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-beside-a-duct-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 8_393.516_665_568_7;
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Fillet1 can't be rebuilt in this version") && said.contains("then cut the opening"), "{said}");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.len() == 1 && errors[0].contains("then cut the opening"), "{errors:?}");
    holds(&mut s, "without the round", saved - 19.951_332_235_4);
}
