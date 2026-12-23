use super::*;

/// Six designs saved by the 0.70.0 release CLI: two tori about the z axis, both with a ring of 30
/// and a tube of 8, B's middle 15 above A's, joined, cut (A less B) or intersected, and then one of
/// the two circles where they cross rounded (by 0.5, the intersections by 0.3). Outer and inner
/// name the circle rounded.
///
/// The round finds its circle by its place among the edges, and this build makes the circles in
/// closed form (#29892). In another order than 0.70.0's the round would go to the other circle, so
/// each design must rebuild to the volume 0.70.0 saved, with nothing said.
#[test]
fn rounds_of_coaxial_tori_saved_by_0_70_0_stay_on_their_circles() {
    let saved = [
        ("tori-join-outer", 75144.69951800852),
        ("tori-join-inner", 75134.71979656185),
        ("tori-cut-outer", 37194.30720784758),
        ("tori-cut-inner", 37194.44563860963),
        ("tori-intersect-outer", 662.5981973791799),
        ("tori-intersect-inner", 668.4334344507387),
    ];
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    let mut failures = Vec::new();
    for (name, want) in saved {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({ "path": fixtures.join(format!("{name}-0.70.0.sc")) }));
        let said = s.settle_recheck(true);
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        // (a body that came out differently is kept as saved: Undo shows the rebuilt one)
        if !s.undo.is_empty() {
            run(&mut s, "edit.undo", json!({}));
        }
        let now = volume(&mut s);
        if rel(now, want) > 1e-6 || !said.is_empty() || !errors.is_empty() {
            failures.push(format!("{name}: {now}, saved {want}; said {said:?}, errors {errors:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
