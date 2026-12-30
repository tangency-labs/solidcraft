use super::*;

/// #43144: `moved-flat-curvature-fillet-0.77.0.sc`, saved by the 0.77.0 release CLI, holds a
/// 60 x 40 x 30 block with a curvature fillet of 4 on one top edge, read from a STEP file, its top
/// moved 6 down. 0.77.0 left the fillet behind on a strip 4 x 6 x 40. The block 24 high with the
/// fillet has 40 (1 - pi/4) 16 less than its box.
///
/// The design is first shown as saved. The rebuild then says it came out differently and shows the
/// block with its fillet: the part is a component linked to its STEP file, so its saved shape isn't
/// kept in front of it.
#[test]
fn a_flat_0_77_0_moved_away_from_a_curvature_fillet_takes_it_along_when_rebuilt() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/moved-flat-curvature-fillet-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 60.0 * 40.0 * 24.0 - 40.0 * (1.0 - PI / 4.0) * 16.0 + 4.0 * 6.0 * 40.0;
    measured(&mut s, saved, 1e-3, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 60.0 * 40.0 * 24.0 - 40.0 * (1.0 - PI / 4.0) * 16.0, 1e-3, "rebuilt");
}
