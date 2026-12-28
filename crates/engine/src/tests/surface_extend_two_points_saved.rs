//! A design whose Surface Extend was given two points on one edge, which 0.74.0 moved once for each,
//! opens as saved and says what came out differently (#41871).
use super::*;

/// `surface-extend-two-points-on-an-edge-0.74.0.sc`, saved by SolidCraft 0.74.0, three sheets extended
/// by 2. `Flat`, 40 × 20, in Tangent mode at (10, 20) and (30, 20) on its top: 0.74.0 moved the top by
/// 4, 40 · 24 = 960 mm²; by 2 it is 40 · 22 = 880. `Round`, of radius 20, at two points on its rim:
/// 24² π = 1809.557 as saved, 22² π = 1520.531 by 2. `Once`, 40 × 20, at one point on its top: 880, the
/// same in both, and nothing is said of it.
#[test]
fn two_points_on_one_edge_saved_by_0_74_0_open_as_saved() {
    let pi = std::f64::consts::PI;
    let check = |s: &mut Session, want: [(&str, f64); 3], when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        for (name, want) in want {
            let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap();
            let got = body["area_mm2"].as_f64().unwrap();
            assert!(rel(got, want) < 1e-6, "{name}, {when}: {got} vs {want}");
        }
    };
    let saved = [("Flat", 960.0), ("Round", 576.0 * pi), ("Once", 880.0)];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-two-points-on-an-edge-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    check(&mut s, saved, "opened");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Flat") && said.contains("Round") && said.contains("came out differently"), "{said}");
    assert!(!said.contains("Once"), "{said}");
    check(&mut s, saved, "kept as saved");

    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    check(&mut s, [("Flat", 880.0), ("Round", 484.0 * pi), ("Once", 880.0)], "rebuilt");
}
