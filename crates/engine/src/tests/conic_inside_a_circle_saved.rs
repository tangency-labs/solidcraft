use super::*;

/// #46551: `conic-ending-inside-a-circle-0.80.0.sc`, saved by SolidCraft 0.80.0, is a sketch of
/// circles of radius 10 round the origin and 5 round (12, 0), and a conic (rho 0.5) from (6, 8) on
/// the first to (12, 5), the top of the second, with its apex at (9.99, 5): it runs at most 5.8e-6
/// inside the large circle and comes out of it 0.0193 from its start. All its profiles are
/// extruded 5 mm. 0.80.0 lost the region between the three curves and the large circle: the
/// design holds the small circle's disc alone, 25π times 5, 392.699 mm³.
///
/// Opened now, the design is shown as saved at first, the rebuild says the body came out
/// differently, and Undo shows it with both discs and the region: 5 times 125π less the lens,
/// r1² acos(219 / 240) + r2² acos(69 / 120) - √(3 · 17 · 7 · 27) / 2 = 17.0098001046, plus the
/// region, 3.4951851422 by Green's theorem over its exact boundary: 1895.9223 mm³.
#[test]
fn a_conic_a_hair_inside_a_circle_0_80_0_that_lost_a_circle_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/conic-ending-inside-a-circle-0.80.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let body = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "Body1" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = body(&mut s);
    assert!(rel(saved, 25.0 * PI * 5.0) < 1e-9, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    let kept = body(&mut s);
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = body(&mut s);
    let want = 5.0 * (125.0 * PI - 17.009800104552426 + 3.495185142227342);
    assert!(rel(rebuilt, want) < 1e-6, "rebuilt: {rebuilt} against {want}");
}
