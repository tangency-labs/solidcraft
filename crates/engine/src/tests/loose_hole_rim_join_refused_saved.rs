use super::*;

/// Each body's name, volume, and number of faces, in any order.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The error the step `name` was left with.
fn refusal(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}")).error.clone()
}

/// #32857: `loose-hole-rim-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is the plate of
/// `examples/regressions/plate_hole_rim_spline_18_points.step`: 30 x 20 x 10 with a hole of radius
/// 4, its rim on the top a spline up to 2.26e-3 off the hole's wall. Its top was extruded by 5 as a
/// body of its own (Rise), 2 above the plate, and joined to it (Combine1). The distance between
/// them, `Gap`, was then changed to 0, which 0.69.0 refused to join, and it saved the two apart.
///
/// The plate has `6000 - 160 pi` mm³ and the part above it `5 (600 - A)`, with `A` the area inside the
/// spline, 50.25996686776741 mm² (derived at
/// `a_top_raised_round_a_hole_whose_rim_lies_off_its_wall_joins`). Joined, the four sides are whole
/// faces again: 7 + 7 faces less the two that meet and the four sides. The design opens as saved, then
/// shows it joined, the note naming the step that builds now, and Undo shows it as saved.
#[test]
fn a_join_round_a_loose_hole_rim_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loose-hole-rim-join-refused-0.69.0.sc");
    let (plate, rise) = (6000.0 - 160.0 * PI, 5.0 * (600.0 - 50.25996686776741));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", plate, 7), ("Rise", rise, 7)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Combine1").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Combine1"), None, "it builds now");
    assert!(said.contains("Rise is no longer a body of its own"), "{said}");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Plate");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Plate", plate + rise, 8)]);
}
