use super::*;

/// The volume of the design's one body, `Part`.
fn part(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!((m["body_count"].as_u64(), m["bodies"][0]["name"].as_str()), (Some(1), Some("Part")), "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `leg-foot-cut-removes-nothing-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// the part of #37496, a block with a leg on it that twists by 5° over 30 mm, and a cut
/// (`Trim cut`) whose front line lies 5e-7 mm inside the block's back edge. The cut takes the wedge
/// of the leg behind that line, 67.584604 mm³ (the integral over the leg's sections,
/// `leg_part_behind` in solidcore-ops' `tests/boolean.rs`). 0.69.0 took nothing off.
///
/// The body before the cut is the block, 1947.25 x 50, and the leg, 47 x 21 x 30 x (2 + cos 5°) / 3.
/// On open the body shows as saved. The rebuild gives another one, so the saved body is kept and
/// the message says so; undoing that takes the rebuilt body, with the wedge gone.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_cut_a_hair_inside_a_twisted_legs_foot_0_69_0_saved_whole_takes_the_wedge() {
    let whole = 1947.25 * 50.0 + 47.0 * 21.0 * 30.0 * (2.0 + 5f64.to_radians().cos()) / 3.0;
    let cut = whole - 67.584_604;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leg-foot-cut-removes-nothing-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = part(&mut s);
    assert!((shown - whole).abs() < 1e-4, "shown as saved: {shown}, {whole}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = part(&mut s);
    assert!((kept - whole).abs() < 1e-4, "kept as saved: {kept}, {whole}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = part(&mut s);
    assert!((rebuilt - cut).abs() < 1e-4, "rebuilt: {rebuilt}, {cut}");
}
