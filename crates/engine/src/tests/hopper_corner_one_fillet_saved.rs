use super::*;

/// `hopper-corner-one-fillet-0.77.0.sc`, saved by SolidCraft 0.77.0 (`solidcraft-cli run --save`):
/// the hopper of #43921, a 60 x 60 x 48 block with a 24 x 24 outlet 16 high and walls sloping up to
/// 40 x 40, an upright edge of the outlet and the sloping one above it rounded `corner` = 3 mm in
/// one Fillet. 0.77.0 added 80.954 mm3 there.
///
/// By hand the part has 130133 1/3 mm3 without the rounds. They add 87.9679 mm3 at 3 mm and 61.0898 at
/// 2.5, integrated layer by layer (told at solidcore-ops' test of this hopper).
///
/// The design opens as saved, says that the body comes out differently, and keeps the saved one;
/// Undo shows the one built now.
#[test]
fn a_hopper_corner_in_one_fillet_saved_by_0_77_0_is_kept_until_rebuilt() {
    #[track_caller]
    fn holds(s: &mut Session, when: &str, added: f64, close: f64) {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{when}: {errors:?}");
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["closed"] == true, "{when}: {m}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap() - 390_400.0 / 3.0;
        assert!((got - added).abs() < close, "{when}: {got} against {added}");
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hopper-corner-one-fillet-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 80.954_072;
    holds(&mut s, "shown as saved", saved, 1e-5);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Hopper came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved, 1e-5);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "built now", 87.9679, 4e-4);
    run(&mut s, "parameters.change", json!({"name": "corner", "expression": "2.5 mm"}));
    holds(&mut s, "at 2.5 mm", 61.0898, 4e-4);
}
