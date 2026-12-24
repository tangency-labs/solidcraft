use super::*;

/// #38652: `cylinder-cut-by-a-thinner-touching-one-0.69.0.sc`, saved by SolidCraft 0.69.0: a
/// cylinder of radius 7.006 and height 60 cut by a crossing one 5.5e-5 thinner that touches its wall
/// from inside. 0.69.0 kept one of the two ends that are left. The saved part is shown as it was
/// saved, a note says it came out differently, and Undo shows it rebuilt, with both ends.
///
/// By hand: the cut leaves two ends that are mirror images of each other through the middle, so the
/// whole is twice the end that was saved.
#[test]
fn a_cylinder_that_lost_an_end_to_a_touching_cut_saved_by_0_69_0_gets_it_back() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinder-cut-by-a-thinner-touching-one-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum::<f64>()
    };
    let end = volume(&mut opened);
    assert!((end - 3619.809).abs() < 1e-3, "shown as saved: {end}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - end).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - 2.0 * end).abs() < 1e-3, "both ends: {rebuilt} against twice {end}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
