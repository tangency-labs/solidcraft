use super::*;

/// #32256: `needle-top-taper-0.70.0.sc`, saved by SolidCraft 0.70.0, is a square of 30.00002 mm extruded by the
/// parameter `h` with a taper of `-atan(3 / 4)`, and a hole of diameter 2 and depth 3 (`3 pi`) in the middle of
/// its base. It was made with `h` = 19.9 and then set to 20, where 0.70.0 refused the extrude ("not a closed
/// solid"), so the hole had nothing to go into and the file holds no body.
///
/// Each side goes in by `3 / 4 * 20` = 15, which leaves a top `u` = 0.00002 mm wide. Opened, the design builds
/// that: `20 / 3 * (t^2 + t u + u^2)` for a base of `t` = 30.00002, less the hole, which finds its face again.
#[test]
fn a_taper_to_a_very_narrow_top_0_70_0_refused_builds_with_its_hole_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/needle-top-taper-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(errors.is_empty(), "{errors:?} {said}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["name"] == "B" && b["closed"] == true, "{said} {m}");
    // the base, four sides and the narrow top, and the hole's wall and floor
    assert_eq!(b["kernel"]["faces"], 8, "{b}");
    let (t, u) = (30.00002, 0.00002);
    let want = 20.0 / 3.0 * (t * t + t * u + u * u) - 3.0 * PI;
    let got = b["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-9, "{got} against {want}");
}
