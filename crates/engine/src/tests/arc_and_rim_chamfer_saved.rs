use super::*;

/// The volume of the one body of `arc-and-rim-chamfer-refused-0.70.0.sc` with `low` at -20 mm
/// and the chamfer adding `gain`: a quarter cylinder of radius 30 and height 27.5, hollowed with
/// a wall of 2, its end on y = 0 open, and a notch 6 high cut 2 deep into the wall beside that
/// end, between the radii 28 and 30, away from the chamfered edges.
#[track_caller]
fn shell_with(s: &mut Session, gain: f64) {
    let under = |r: f64| (2.0 * (r * r - 4.0).sqrt() + r * r * solidcraft_math::det::asin(2.0 / r)) / 2.0;
    let notch = 6.0 * (under(30.0) - under(28.0));
    let want = 6283.308876054809 - notch + gain;
    let got = volume(s);
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// solidcraft#35737: a concave arc and the straight rim edge beside it chamfered together by
/// 0.5 at the corner (28, 0, -2). Drawn with the notch on that corner, where the two edges do
/// not meet, then moved off it by `low`: 0.70.0 refused the chamfer and saved the part without
/// it. Opened, the part is shown as saved, the rebuild says it came out differently, and Undo
/// shows it chamfered, by the volume `blend_chamfer_corner.rs` integrates.
#[test]
fn an_arc_and_rim_chamfer_refused_by_0_70_0_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/arc-and-rim-chamfer-refused-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    shell_with(&mut opened, 0.0);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    shell_with(&mut opened, 0.0);
    run(&mut opened, "edit.undo", json!({}));
    shell_with(&mut opened, 1.965130854659);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
