use super::*;

/// #37969: `join-touching-cylinders-0.70.0.sc`, saved by SolidCraft 0.70.0, joins two cylinders of
/// radius 450 and height 1390 that overlap by 1e-6 mm, and holds only one of them, pi * 450² * 1390
/// mm³. The design opens as saved, stays so once rechecked, with a word, and Undo shows both cylinders,
/// each whole: they overlap by less than the Boolean's tolerance, so they touch and share no material.
#[test]
fn a_join_that_lost_a_cylinder_in_0_70_0_holds_both_once_rechecked() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-touching-cylinders-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let one = std::f64::consts::PI * 450.0 * 450.0 * 1390.0;
    let volumes = |s: &mut Session| -> Vec<f64> {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect()
    };
    let opened = volumes(&mut s);
    assert!(opened.len() == 1 && rel(opened[0], one) < 1e-9, "opened as saved: {opened:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volumes(&mut s);
    assert!(kept.len() == 1 && rel(kept[0], one) < 1e-9, "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    let refused = s.model.results.iter().find_map(|r| r.error.clone());
    assert!(refused.is_none(), "{refused:?}, said: {said}");
    let now = volumes(&mut s);
    assert!((now.iter().sum::<f64>() / one - 2.0).abs() < 1e-7, "both cylinders: {now:?}, each {one}, said: {said}");
}
