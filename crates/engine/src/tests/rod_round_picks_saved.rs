//! Steps that picked a face or an edge of a round on a rod with a flat, in designs saved by 0.70.0
//! (#34350). The rod has radius 5 and height 20, its flat is 0.5 deep, and its top arc is rounded
//! 0.5, exactly as deep as the flat. 0.70.0 made that round in two faces with two edges on top; it
//! is one face with one edge there now.

use super::*;
use cad_geom::det::DetMath;

/// Opens a fixture as the app does.
fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The bodies are exactly `want`, each with its size (a solid's volume, a surface's area) within
/// 1e-6 of it, and its number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().or(b["area_mm2"].as_f64()).unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-6));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The rod's volume, and the area of its whole round. At the angle `p` up the round its radius is
/// `r = 4.5 + 0.5 cos p` and its height `19.5 + 0.5 sin p`. The flat at 4.5 takes `acos(4.5 / r)`
/// off the circle on each side, and off its disc the segment `r² acos(4.5 / r) - 4.5 sqrt(r² - 4.5²)`.
/// Both are summed over `p` by the midpoint rule.
fn rod_and_round() -> (f64, f64) {
    let half = |r: f64| (4.5 / r).det_acos();
    let slice = |r: f64| PI * r * r - (r * r * half(r) - 4.5 * (r * r - 4.5 * 4.5).sqrt());
    let steps = 20000;
    let dp = PI / 2.0 / f64::from(steps);
    let (mut volume, mut area) = (19.5 * slice(5.0), 0.0);
    for i in 0..steps {
        let c = ((f64::from(i) + 0.5) * dp).det_cos();
        let r = 4.5 + 0.5 * c;
        volume += slice(r) * 0.5 * c * dp;
        area += (2.0 * PI - 2.0 * half(r)) * r * 0.5 * dp;
    }
    (volume, area)
}

/// `rod-round-picks-kept-0.70.0.sc`: `Skin` copies the round's long face and `Fin` is a strip 1
/// wide on the long edge on top. Both picks land right: the design opens as it was saved, the note
/// says that `Skin` and `Fin` came out differently, and Undo shows `Skin` over the whole round and
/// `Fin` on the whole circle of radius 4.5. The rod is the same solid in fewer faces, so it opens as
/// rebuilt and nothing is said of it.
#[test]
fn steps_on_the_long_part_of_a_round_saved_by_0_70_0_take_the_whole_round() {
    let (rod, round) = rod_and_round();
    let mut s = opened("rod-round-picks-kept-0.70.0.sc");
    let saved = [("Rod", rod, 6), ("Skin", 20.127682683387352, 1), ("Fin", 25.51538044095942, 1)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    for body in ["Skin", "Fin"] {
        assert!(said.contains(&format!("{body} came out differently")), "{body}: {said}");
    }
    assert!(!said.contains("Rod came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("Rod", rod, 5), saved[1], saved[2]]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Rod", rod, 5), ("Skin", round, 1), ("Fin", 9.0 * PI, 1)]);
}

/// `rod-round-pick-gone-0.70.0.sc`: `Skin` copies the round's short face, which is part of the one
/// face now. The step (`Copy`) says that the face it picked is gone and asks for a new pick, and
/// the design keeps `Skin` as it was saved.
#[test]
fn a_step_on_the_short_part_of_a_round_saved_by_0_70_0_asks_for_a_new_pick() {
    let (rod, _) = rod_and_round();
    let mut s = opened("rod-round-pick-gone-0.70.0.sc");
    let saved = [("Rod", rod, 6), ("Skin", 0.9905749293251012, 1)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    for body in ["Rod", "Skin"] {
        assert!(said.contains(&format!("{body} came out differently")), "{body}: {said}");
    }
    holds(&mut s, "kept as saved", &saved);
    let refused: Vec<(&str, &str)> = s.model.results.iter().filter_map(|r| Some((r.name.as_str(), r.error.as_deref()?))).collect();
    assert!(matches!(refused[..], [("Copy", why)] if why.contains("no longer exists as it was picked; reselect it")), "{refused:?}");
}

/// `rod-round-short-rim-0.70.0.sc`: `Fin` is a strip 1 wide on the short edge on top, at
/// (4.29, 1.36, 20). That edge is part of the whole circle of radius 4.5 now, and the pick lies on
/// it: rebuilt, `Fin` stands on the whole circle, not on the flat's edge beside it.
#[test]
fn a_strip_on_the_short_edge_of_a_round_saved_by_0_70_0_takes_the_whole_circle() {
    let (rod, _) = rod_and_round();
    let mut s = opened("rod-round-short-rim-0.70.0.sc");
    let saved = [("Rod", rod, 6), ("Fin", 2.7589466842313533, 1)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Fin came out differently") && !said.contains("Rod came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("Rod", rod, 5), saved[1]]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Rod", rod, 5), ("Fin", 9.0 * PI, 1)]);
}
