use super::*;

/// #38848: `cylinder-cut-by-a-crossing-one-a-hair-past-its-wall-0.69.0.sc`, saved by SolidCraft
/// 0.69.0: a cylinder of radius 7.006 and height 60 cut by a crossing one 3e-5 thinner that reaches
/// 3e-6 past its wall. 0.69.0 kept one of the two ends that are left. The saved part is shown as it
/// was saved, a note says it came out differently, and Undo shows it rebuilt, with both ends.
///
/// By hand: at a height `y` square to both axes each cylinder is a strip, the strips share a
/// parallelogram, and the parallelograms add up to 1951.7 of the first cylinder's 9252.1 mm3:
/// 7300.389295 is left. The end that was saved is half of it but for 0.04, by which its own cut was off.
#[test]
fn a_cylinder_that_lost_an_end_to_a_cut_a_hair_past_its_wall_saved_by_0_69_0_gets_it_back() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinder-cut-by-a-crossing-one-a-hair-past-its-wall-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum::<f64>()
    };
    let end = volume(&mut opened);
    assert!((end - 3650.234265).abs() < 1e-3, "shown as saved: {end}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - end).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - 7300.389295).abs() < 1e-3, "both ends: {rebuilt}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
