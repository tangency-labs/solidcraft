use super::*;
use solidcraft_math::det::DetMath;

/// Each body's name, volume, area and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["area_mm2"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len()
        && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.3 == w.3 && rel(g.1, w.1) < 1e-10 && rel(g.2, w.2) < 1e-10));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #32209: `cube-hair-notch-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cube of side 20 with a corner at
/// (1000, -2000, 500), turned 45 degrees about x. A second one is cut from it: its edge stands
/// `e = 0.000015` inside the first cube's edge on both sides, and it is turned 1 degree about that edge.
/// 0.69.0 left the notch out: the design holds a cube of 6 faces, not exactly the plain one, its area
/// measured as 2399.99982620 there.
///
/// Test change: that area was main's kernel's reading of the saved body. scx reads the cube's own, `6 * 20^2`.
/// The notch is about as wide as scx's zone, so whether the two cubes differ can't be shown: the message says
/// that the rebuild could not be verified, not that it came out differently, with both face counts.
///
/// Rebuilt, the notch is there. From above it has two sides of `e / cos(1 deg)`, and it takes `e` in all
/// from each of the cube's two walls (`e (1 - tan(1 deg))` and `e (1 + tan(1 deg))`) and `e^2` from both
/// ends. So the area is `6 * 20^2 - 2 e^2 + 2 * 20 e (1 / cos(1 deg) - 1) = 2400.00000009`. The volume,
/// `20^3 - 20 e^2`, is too coarse to show it. The area hardly shows it either, so the faces are counted:
/// the cube's 6 and the notch's 2 sides.
#[test]
fn a_hairline_notch_0_69_0_left_out_of_a_cube_is_cut() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cube-hair-notch-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("A", 8000.0, 2400.0, 6)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("could not be verified against the saved body") && said.contains("6 faces saved, 8 rebuilt"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let e = 1.5e-5;
    let area = 2400.0 - 2.0 * e * e + 2.0 * 20.0 * e * (1.0 / 1.0_f64.to_radians().det_cos() - 1.0);
    holds(&mut s, "rebuilt", &[("A", 8000.0 - 20.0 * e * e, area, 8)]);
}
