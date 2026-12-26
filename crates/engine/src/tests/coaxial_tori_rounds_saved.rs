use super::*;

/// Fourteen designs saved by the 0.70.0 CLI: two tori about the z axis, joined, cut (A less
/// B) or intersected, and then one of the two circles where they cross rounded. Outer and inner
/// name the circle rounded. By ring and tube:
///
/// - tori: both 30 and 8, B's middle 15 above A's, rounded by 0.5, the intersections by 0.3;
/// - tori3, tori4 and tori5: A 20 and 5, B 14 and 4 and 3 above it, 17 and 4 and 4 below it, or as
///   A and 6 above it, rounded by 0.3. Here a join and a cut can take the circles in opposite
///   orders, so one that holds for the one shows nothing of the other;
/// - tori6: a reviewer's join, A 27.7 and 2.1, B 30.4 and 3.8 and 4.0 above it, rounded by 0.101;
/// - tori7 and tori8: A 30 and 5, joined with B 33 and 4 and 3 above it, and cut by B 27 and 4 and
///   4 above it, rounded by 0.3: the second ring the larger in a join, the smaller in a cut.
///
/// The round finds its circle by its place among the edges, and this build makes the circles in
/// closed form (#29892). In another order than 0.70.0's, or run the other way, the round would go
/// to the other circle. Which way each runs comes from where the general intersector starts its
/// trace, not from the tori alone, so each design must rebuild to the volume 0.70.0 saved, with
/// nothing said.
#[test]
fn rounds_of_coaxial_tori_saved_by_0_70_0_stay_on_their_circles() {
    let saved = [
        ("tori-join-outer", 75144.69951800852),
        ("tori-join-inner", 75134.71979656185),
        ("tori-cut-outer", 37194.30720784758),
        ("tori-cut-inner", 37194.44563860963),
        ("tori-intersect-outer", 662.5981973791799),
        ("tori-intersect-inner", 668.4334344507387),
        ("tori3-cut-inner", 8897.51648005882),
        ("tori3-intersect-inner", 967.7044210824254),
        ("tori4-cut-inner", 7491.148621291547),
        ("tori4-intersect-inner", 2373.2243737025387),
        ("tori5-join-inner", 16929.59560948122),
        ("tori6-join-outer", 10479.141288877316),
        ("tori7-join-inner", 19916.43577492568),
        ("tori8-cut-outer", 11114.718878967327),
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
