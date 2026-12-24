use super::*;

/// #37969: saved by the 0.70.0 release CLI: two upright cylinders `A` (at the origin) and `B`,
/// of one radius and height, overlapping by less than the Boolean's tolerance, `B` joined to `A`.
/// 0.70.0 gave back one cylinder without an error.
///
/// Opened, the one cylinder is shown as it was saved, and the rebuild brings back the cylinder
/// that was lost: two solids that touch, each the whole `pi r^2 h`. In the first design `A` is
/// saved as this build makes it, so nothing came out differently and both are shown. The other
/// two saved its wall in two faces: `A` came out differently, which is said, it is kept as saved,
/// and Undo shows both.
#[test]
fn a_join_that_lost_a_cylinder_in_0_70_0_holds_both_once_opened() {
    for (name, r, h, differs) in [
        ("450", 450.0_f64, 1390.0_f64, false),
        ("758", 757.764_251_065_141_8, 668.352_968_530_400_6, true),
        ("172", 171.795_417_586_037_98, 603.541_476_702_777_2, true),
    ] {
        let whole = PI * r * r * h;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/cylinders-overlap-a-hair-join-{name}-0.70.0.sc"));
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({ "path": path }));
        let each = |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().map(|b| b.measure().unwrap().volume / whole).collect() };
        let shown = each(&opened);
        assert!(shown.len() == 1 && (shown[0] - 1.0).abs() < 1e-7, "{name}: shown as 0.70.0 saved it: {shown:?}");
        let said = opened.settle_recheck(true).join(" ");
        assert_eq!(said.contains("A came out differently"), differs, "{name}: {said}");
        if differs {
            let kept = each(&opened);
            assert!(kept.len() == 1 && (kept[0] - 1.0).abs() < 1e-7, "{name}: kept as saved: {kept:?}");
            run(&mut opened, "edit.undo", json!({}));
        } else {
            assert!(said.is_empty(), "{name}: {said}");
        }
        let now = each(&opened);
        assert!(now.len() == 2 && now.iter().all(|v| (v - 1.0).abs() < 1e-7), "{name}: both cylinders: {now:?}, {said}");
        let errors: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{name}: {errors:?}");
    }
}
