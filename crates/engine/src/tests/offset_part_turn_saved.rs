use super::*;

/// #36371: `offset-part-turn-refused-0.70.0.sc`, saved by SolidCraft 0.70.0, is a quarter turn about
/// Z whose top is an arc of radius 25, with Offset Face moving that top by the parameter `lift`.
/// It was built with `lift` 0 and then set to 1 mm, where 0.70.0 refused the feature ("no certified
/// bound") and kept the revolve's body.
///
/// It opens with that error and the revolve's body, and the rebuild beside the window builds the
/// move. By Pappus the volume is 12.5 pi times the area under the arc of radius `r`, 15 either
/// side of its middle, 15 sqrt(r² - 15²) + r² asin(15 / r): r = 25 before the move and 26 after.
#[test]
fn a_quarter_turns_top_0_70_0_refused_to_move_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-part-turn-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert!(m["body_count"] == 1 && m["bodies"][0]["faces"] == 6, "{m}");
        m["bodies"][0]["volume_mm3"].as_f64().unwrap()
    };
    let want = |r: f64| 12.5 * std::f64::consts::PI * (15.0 * (r * r - 225.0).sqrt() + r * r * (15.0 / r).det_asin());
    let saved = errors(&s);
    assert!(saved.len() == 1 && saved[0].contains("no certified bound"), "refused by 0.70.0: {saved:?}");
    let v = volume(&mut s);
    assert!((v - want(25.0)).abs() < 0.02, "the revolve's body: {v}");

    let said = s.settle_recheck(true);
    println!("said {said:?} dirty {}", s.is_dirty());
    assert_eq!(errors(&s), Vec::<String>::new(), "built by this one: {said:?}");
    let v = volume(&mut s);
    assert!((v - want(26.0)).abs() < 0.02, "the moved top: {v}, {said:?}");
}
