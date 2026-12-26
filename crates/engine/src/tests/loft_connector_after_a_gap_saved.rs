use super::*;
use solidcraft_math::det::DetMath;

/// #38429: `surface-loft-connector-after-a-small-gap-0.71.0.sc`, saved by SolidCraft 0.71.0: a surface
/// loft through two lines each in two 3D sketches, with a connector at a quarter of the second lines.
/// In the lower sketch the second line is drawn from (10.0009, 0, 0) to (20, 6, 2), 0.0009 mm past the
/// end of the first, and the loft starts it at that end, (10, 0, 0). 0.71.0 took the quarter of the
/// started line, (12.5, 1.5, 0.5); it is now that of the line as drawn. The design opens as saved, a
/// note says the loft came out differently, and Undo shows it rebuilt.
///
/// By hand: the point is as far from (20, 6, 2) as three quarters of the drawn line are long, along the
/// line from (10, 0, 0).
#[test]
fn a_loft_connector_after_a_small_gap_saved_by_0_71_0_moves_to_the_line_as_drawn() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-loft-connector-after-a-small-gap-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // how far the loft's nearest corner is from `p`
    let off = |s: &Session, p: [f64; 3]| {
        let body = &s.model.state().bodies[0].body;
        (0..body.vertex_count())
            .filter_map(|i| body.vertex_point(i))
            .map(|q| (q.x - p[0]).det_hypot(q.y - p[1]).det_hypot(q.z - p[2]))
            .fold(f64::INFINITY, f64::min)
    };
    let saved = [12.5, 1.5, 0.5];
    let share = 0.75 * ((9.9991_f64 * 9.9991 + 40.0) / 140.0).sqrt();
    let drawn = [20.0 - 10.0 * share, 6.0 - 6.0 * share, 2.0 - 2.0 * share];
    assert!(off(&s, saved) < 1e-9, "shown as saved: {}", off(&s, saved));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("L came out differently") && said.contains("Undo"), "{said}");
    assert!(off(&s, saved) < 1e-9, "kept as saved: {}", off(&s, saved));
    run(&mut s, "edit.undo", json!({}));
    assert!(off(&s, drawn) < 1e-6 && off(&s, saved) > 5e-4, "rebuilt: {} and {}", off(&s, drawn), off(&s, saved));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
