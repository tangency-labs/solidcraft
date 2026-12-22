//! Offset Face on the end of a prism whose upright rounds meet each other at a very blunt edge
//! (#36673).

use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

/// A pentagon's corners, 7.7 from the centre.
fn corners() -> Vec<[f64; 2]> {
    (0..5).map(|i| 0.3 + 2.0 * PI * f64::from(i) / 5.0).map(|t| [7.7 * t.det_cos(), 7.7 * t.det_sin()]).collect()
}

/// The area the five rounds of radius 6.3 leave of that pentagon. They are larger than the circle
/// that fits in it (6.229), so no flat is left: each side is met by two rounds, whose centres lie
/// `c` past the axis from their corners. A round is the sector of half angle `b` about its centre
/// less the two triangles between that centre and the axis: `r² b - c r sin b`.
fn outline() -> f64 {
    let (r, a) = (6.3_f64, PI / 5.0);
    let c = r / a.det_cos() - 7.7;
    let b = a - (c * a.det_sin() / r).det_asin();
    5.0 * (r * r * b - c * r * b.det_sin())
}

/// The only body's volume and number of faces.
fn prism(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
}

fn extent(height: u32) -> Value {
    json!({"convention": "total_distance", "direction": "positive", "distance": height.to_string()})
}

/// The end moved out 1 makes the same outline 1 taller, whatever the height. Neighbouring rounds
/// meet at about 1 degree, and the moved arcs end on the upright edge between them. Before, each arc
/// ended where it crossed the next round to within the tolerance, up to 6.5e-5 apart in a corner, and
/// the check refused the body at about half of these heights.
#[test]
fn a_prism_whose_large_rounds_meet_is_offset_at_every_height() {
    for height in [5, 10, 12, 20, 25, 30, 31, 35, 40, 50, 80] {
        let mut s = Session::default();
        let ends = corners();
        let mut points = vec![json!({"fixed": true, "id": "origin", "pos": [0, 0]})];
        points.extend(ends.iter().enumerate().map(|(i, p)| {
            let id = if i == 0 { "l1.start".to_owned() } else { format!("l{i}.end") };
            json!({"fixed": false, "id": id, "pos": p})
        }));
        let curves: Vec<Value> =
            (0..5).map(|i| json!({"a": i + 1, "b": (i + 1) % 5 + 1, "construction": false, "id": format!("l{}", i + 1), "type": "line"})).collect();
        run(
            &mut s,
            "timeline.add",
            json!({"feature": {"id": 1, "name": "S", "type": "sketch", "suppressed": false, "plane": {"name": "XY", "type": "origin"},
                "sketch": {"constraints": [], "counters": {"l": 5}, "points": points, "curves": curves}}}),
        );
        run(
            &mut s,
            "timeline.add",
            json!({"feature": {"id": 2, "name": "E", "type": "extrude", "suppressed": false, "operation": "new_body", "body_names": ["B"],
                "param_names": ["d1"], "profiles": {"type": "all"}, "sketch": 1, "extent": extent(height)}}),
        );
        let edges: Vec<[f64; 3]> = ends.iter().map(|p| [p[0], p[1], f64::from(height) / 2.0]).collect();
        run(&mut s, "solid.fillet", json!({"body": "B", "edges": edges, "radius": 6.3, "fit": "reduce"}));
        run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, height]], "distance": 1}));
        let (volume, faces) = prism(&mut s);
        let want = outline() * f64::from(height + 1);
        assert!(rel(volume, want) < 1e-6 && faces == 7, "{height} high: {volume} with {faces} faces, against {want}");
    }
}

/// `offset-prism-large-rounds-0.69.0.sc`, saved by SolidCraft 0.69.0: that prism 12 high, its end
/// moved out 1. 0.69.0 reduced the rounds to the circle that fits, 6.229, and left flats between
/// them; this build makes them the size asked for, 6.3. Opened, the prism is shown as saved, the
/// rebuild says it came out differently and keeps it, and Undo shows it rebuilt. Then it builds
/// at every height it is given. Before, the Offset Face was refused at some.
#[test]
fn a_prism_with_large_rounds_offset_by_0_69_0_takes_another_height() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-prism-large-rounds-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = prism(&mut s);
    assert_eq!(saved.1, 12, "as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert_eq!(prism(&mut s), saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    for height in [12, 5, 10, 25, 31, 80] {
        if height != 12 {
            run(&mut s, "timeline.edit", json!({"feature": "E", "set": {"extent": extent(height)}}));
        }
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{height} high: {errors:?}");
        let (volume, faces) = prism(&mut s);
        let want = outline() * f64::from(height + 1);
        assert!(rel(volume, want) < 1e-6 && faces == 7, "{height} high: {volume} with {faces} faces, against {want}");
    }
}
