use super::*;

/// `surface-fillet-arch-rounded-foot-0.75.0.sc`, saved by SolidCraft 0.75.0: a box (x −8…8, y 2…8, z −10…0)
/// whose top is split at y = 5 and its half y > 5 again at x = 0; an arch over it (`Wall`, radius 5 about
/// the line x = 0, z = 1, y 2…8), its foot at x < 0 cut square 5° below the axis, the one at x > 0 14° above it
/// with its corners rounded by 1; and `Round`, the arch rounded by 0.5 onto the box, extended to meet it.
///
/// 0.75.0 extended the nearer foot alone. It could not extend a foot with rounded corners, so with every
/// short foot asked for (#36215) the round is refused, as the top has several faces. It has to be made at the
/// nearer foot then, before the farther one is extended as 0.75.0 could not. A ball of radius r on the box
/// and inside the arch touches it b = asin((1 − r) / (5 − r)) below the axis: the arch gains 30 (b − π/36), and the
/// round is 6 r (π/2 − b). The arch by itself is 89.010847, integrated from its outline too.
#[test]
fn an_arch_0_75_0_rounded_at_its_nearer_foot_alone_stays_so() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-fillet-arch-rounded-foot-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shows = |s: &mut Session, what: &str, r: f64| {
        let b = ((1.0 - r) / (5.0 - r)).det_asin();
        let want = 89.010_847_2 + 30.0 * (b - PI / 36.0) + 6.0 * r * (PI / 2.0 - b);
        let m = run(s, "inspect.measure", json!({"bodies": ["Wall"]}));
        let got = m["bodies"][0]["area_mm2"].as_f64().unwrap();
        assert!(rel(got, want) < 1e-6, "{what}: {got}, not {want}");
    };
    shows(&mut s, "as saved", 0.5);
    s.settle_recheck(true);
    assert!(s.model.recomputed > 0, "the saved round is another build's: evaluated again");
    shows(&mut s, "rebuilt", 0.5);
    for r in [0.3, 0.6] {
        run(&mut s, "timeline.edit", json!({"feature": "Round", "set": {"radius": r}}));
        shows(&mut s, "edited", r);
        run(&mut s, "timeline.edit", json!({"feature": "Round", "set": {"radius": 0.5}}));
        shows(&mut s, "edited back", 0.5);
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
