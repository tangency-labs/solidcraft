//! Offset Face on the inside of a bend, where the bend's inside corner without its round reaches
//! past the round on the outside of the bend.

use super::*;
use std::f64::consts::PI;

fn volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// A 2.5 thick plate `w` x `h` with a flange 15 high along its front edge, bent with radius 2.5
/// inside and 5 outside.
fn flanged_plate(w: f64, h: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [w, h]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[w / 2.0, 0, 2.5]], "height": 15}));
    s
}

/// The same section as a plain part: a plate 80 x 50 x 2.5 with a wall 2.5 thick and 15 high along
/// its front edge, and one along its back edge too with `both`, rounded `inside` and `outside`.
fn walled_plate(both: bool, inside: f64, outside: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 80, "width": 50, "height": 2.5, "body_name": "A"}));
    let (mut inner, mut outer) = (vec![], vec![]);
    for (at, foot, edge) in [(0.0, 2.5, 0.0), (47.5, 47.5, 50.0)].into_iter().take(if both { 2 } else { 1 }) {
        run(&mut s, "solid.box", json!({"corner": [0, at, 0], "length": 80, "width": 2.5, "height": 15, "operation": "join", "targets": ["A"]}));
        inner.push([40.0, foot, 2.5]);
        outer.push([40.0, edge, 0.0]);
    }
    run(&mut s, "solid.fillet", json!({"edges": inner, "radius": inside}));
    run(&mut s, "solid.fillet", json!({"edges": outer, "radius": outside}));
    s
}

/// The volume of [`walled_plate`], its plate moved to `thick`: the sharp section, with what a round
/// of radius r leaves of the square on it, (1 - π/4) r², added inside and taken off outside.
fn walled(both: bool, inside: f64, outside: f64, thick: f64) -> f64 {
    let n = if both { 2.0 } else { 1.0 };
    80.0 * (n * 2.5 * 15.0 + (50.0 - n * 2.5) * thick + n * (1.0 - PI / 4.0) * (inside * inside - outside * outside))
}

/// The plate's top moved in takes the bend's inside round along, on the wall's line, and its outside
/// round stays: the plate's 47.5 (or 57.5) behind the wall times the depth comes off. The sharp
/// inside corner is √(2.5² + (2.5 + d)²) from the outside round's axis, past its radius 5 from
/// d = 1.830 on, and from there on the move was refused.
#[test]
fn a_flanged_plates_top_is_moved_in_past_where_its_sharp_corner_leaves_the_bend() {
    for (w, h) in [(80.0, 50.0), (100.0, 60.0)] {
        for d in [1.0, 1.8, 1.85, 2.0, 2.2, 2.4] {
            let mut s = flanged_plate(w, h);
            let before = volume(&mut s);
            run(&mut s, "solid.offset_face", json!({"faces": [[w / 2.0, 0.7 * h, 2.5]], "distance": -d}));
            let (now, want) = (volume(&mut s), before - w * (h - 2.5) * d);
            assert!(rel(now, want) < 1e-9, "{w} x {h} moved in {d}: {now} against {want}");
            assert_eq!(run(&mut s, "inspect.measure", json!({}))["bodies"][0]["faces"], 10);
        }
    }
}

/// The same on a part that is no sheet metal, with one wall and with two, and with rounds that are
/// not concentric.
#[test]
fn a_walled_plates_top_is_moved_in_past_where_its_sharp_corner_leaves_the_round() {
    for (both, inside, outside) in [(false, 2.5, 5.0), (true, 2.5, 5.0), (false, 1.0, 4.0), (false, 0.5, 5.0)] {
        for d in [1.5, 1.9, 2.0] {
            let mut s = walled_plate(both, inside, outside);
            assert!(rel(volume(&mut s), walled(both, inside, outside, 2.5)) < 1e-9);
            run(&mut s, "solid.offset_face", json!({"faces": [[40, 35, 2.5]], "distance": -d}));
            let (now, want) = (volume(&mut s), walled(both, inside, outside, 2.5 - d));
            assert!(rel(now, want) < 1e-9, "both {both}, rounds {inside} and {outside}, moved in {d}: {now} against {want}");
        }
    }
}

/// With an inside round of 0.3 the finished shape would cross itself: moved in 2, that round
/// reaches √(2.2² + 4.2²) + 0.3 = 5.041 from the outside round's axis, past its radius 5. It is
/// refused, and the part stays as it was.
#[test]
fn a_plate_whose_inside_round_would_leave_the_outside_one_is_refused() {
    let mut s = walled_plate(false, 0.3, 5.0);
    let e = s.execute("solid.offset_face", &json!({"faces": [[40, 35, 2.5]], "distance": -2}));
    assert!(e.is_err(), "{}", volume(&mut s));
    assert!(rel(volume(&mut s), walled(false, 0.3, 5.0, 2.5)) < 1e-9);
}

/// `offset-flanged-plate-0.69.0.sc`, saved by SolidCraft 0.69.0: the 80 x 50 plate, its top moved in
/// 1.8. It opens and rebuilds the same, and takes 2, which 0.69.0 refused.
#[test]
fn a_flanged_plate_moved_in_by_0_69_0_takes_a_deeper_move() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-flanged-plate-0.69.0.sc");
    let whole = volume(&mut flanged_plate(80.0, 50.0));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    assert!(rel(volume(&mut s), whole - 80.0 * 47.5 * 1.8) < 1e-9);
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(rel(volume(&mut again), whole - 80.0 * 47.5 * 1.8) < 1e-9);
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": "-2"}}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(rel(volume(&mut s), whole - 80.0 * 47.5 * 2.0) < 1e-9);
}
