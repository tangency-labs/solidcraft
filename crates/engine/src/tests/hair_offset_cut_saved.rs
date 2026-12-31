use super::*;

/// #38842: `hair-offset-cut-0.71.0.sc`, saved by SolidCraft 0.71.0 with validation off, is a box
/// 120 on a side less a triangular block (corners (0, 0), (6.781, 0) and (-0.28754465971028415,
/// 2.824), 3.593 high) grown by 0.005 with round edges. 0.71.0 turned a corner ball's largest arc
/// about the centre of the end arc of an edge's round, 3.1e-12 off the corner, so the ball was
/// off every sphere and the check refused it; with validation off the cut was saved all the same.
///
/// A model saved unchecked is shown view-only while the design is evaluated under the check, and
/// the cut is made. The box keeps 120³ less the block's parallel body, whose volume Steiner's
/// formula gives with the triangle's area `A`, perimeter `P`, the height `h` and the distance `d`:
/// `A h + (2 A + P h) d + (π h + P π / 2) d² + 4 π d³ / 3`.
#[test]
fn a_cut_by_a_hair_round_offset_saved_unchecked_by_0_71_0_rebuilds_under_the_check() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hair-offset-cut-0.71.0.sc");
    let shown = std::sync::Arc::new(std::sync::Mutex::new(None));
    let given = shown.clone();
    let open_stale: Box<dyn Fn(Session) + Send + Sync> = Box::new(move |provisional| {
        if let Ok(mut slot) = given.lock() {
            *slot = Some(provisional);
        }
    });
    let mut s = Session { open_stale: Some(open_stale), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let big = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "BIG" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let (b, c, h, d) = ([6.781, 0.0], [-0.287_544_659_710_284_15, 2.824], 3.593, 0.005);
    let area = (b[0] * c[1] - b[1] * c[0]) / 2.0;
    let side = |p: [f64; 2], q: [f64; 2]| ((q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1])).sqrt();
    let perimeter = side([0.0, 0.0], b) + side(b, c) + side(c, [0.0, 0.0]);
    let grown = area * h + (2.0 * area + perimeter * h) * d + (PI * h + perimeter * PI / 2.0) * d * d + 4.0 * PI * d * d * d / 3.0;
    let want = 120.0 * 120.0 * 120.0 - grown;
    assert!(shown.lock().unwrap().is_some(), "the saved model is shown, view-only, while the design is evaluated");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = big(&mut s);
    assert!(rel(rebuilt, want) < 1e-12, "{rebuilt} against {want}");
}
