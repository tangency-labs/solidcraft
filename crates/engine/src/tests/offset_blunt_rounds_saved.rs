//! Offset Face on the end of a prism whose upright rounds or arcs meet each other at a very blunt
//! edge (#36673, #37012).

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
/// them. A round keeps the size it was saved with while its edges and faces are the same (#36476),
/// so the design opens and rebuilds with 6.229 and nothing is said. Another height changes them:
/// the rounds then get the size asked for, 6.3, their warning names both sizes, and the Offset
/// Face builds at every height, where it was refused at some. Back at 12 the rounds are 6.229
/// again: 5 R² sin(2π/5) / 2 - r² (5 tan(π/5) - π) of the section.
#[test]
fn a_prism_with_large_rounds_offset_by_0_69_0_takes_another_height() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-prism-large-rounds-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    let fillet = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. })).unwrap().id;
    let reduced = 2.5 * 7.7 * 7.7 * (0.4 * PI).det_sin() - 6.229 * 6.229 * (5.0 * (PI / 5.0).det_tan() - PI);
    let built = |s: &mut Session, height: u32, section: f64, faces: u64| {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{height} high: {errors:?}");
        let (volume, count) = prism(s);
        let want = section * f64::from(height + 1);
        assert!(rel(volume, want) < 1e-6 && count == faces, "{height} high: {volume} with {count} faces, against {want}");
        s.model.result(fillet).and_then(|r| r.warning.clone()).unwrap_or_default()
    };
    built(&mut s, 12, reduced, 12);
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    built(&mut again, 12, reduced, 12);
    for height in [5, 10, 25, 31, 80] {
        run(&mut s, "timeline.edit", json!({"feature": "E", "set": {"extent": extent(height)}}));
        let warning = built(&mut s, height, outline(), 7);
        assert!(warning.contains("6.229") && warning.contains("6.3"), "{height} high: {warning}");
    }
    run(&mut s, "timeline.edit", json!({"feature": "E", "set": {"extent": extent(12)}}));
    built(&mut s, 12, reduced, 12);
}

/// Three arcs of radius about 9.3 that meet at about 6 degrees, turned `turn` degrees about the
/// origin, extruded 12.
fn blunt_arcs(s: &mut Session, turn: f64) {
    let t = turn * PI / 180.0;
    let at = |[x, y]: [f64; 2]| [x * t.det_cos() - y * t.det_sin(), x * t.det_sin() + y * t.det_cos()];
    let (a, b, c) = ([8.598, 2.66], [-6.602, 6.116], [-1.996, -8.776]);
    run(s, "sketch.create", json!({"plane": "XY"}));
    for (start, through, end) in [(a, [1.936, 8.515], b), (b, [-8.342, -2.58], c), (c, [6.406, -5.934], a)] {
        run(s, "sketch.arc.three_point", json!({"start": at(start), "end": at(end), "through": at(through)}));
    }
    run(s, "solid.extrude", json!({"distance": 12}));
}

/// The area those arcs enclose: the triangle of their ends, 105.220032 by the shoelace sum, and
/// each arc's segment `r^2 (t - sin t) / 2` (`r` the circle through its three points, `t` twice
/// the angle the chord leaves of a half turn at the middle point): 46.475387, 46.470453 and
/// 46.478657.
const BLUNT_AREA: f64 = 244.644_528_96;

/// The end moved is the same outline at the new height. Each upright edge was found again where two
/// arcs' walls cross at about 6 degrees, too poorly for the check, so small moves were refused at
/// some turns of the outline.
#[test]
fn an_end_of_a_prism_of_bluntly_meeting_arcs_is_offset_both_ways() {
    for turn in [0.0, 10.0, 90.0, 180.0] {
        for distance in [1.0, -1.0, 0.1, -0.1] {
            let mut s = Session::default();
            blunt_arcs(&mut s, turn);
            run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 12]], "distance": distance}));
            let (volume, faces) = prism(&mut s);
            let want = BLUNT_AREA * (12.0 + distance);
            assert!(rel(volume, want) < 1e-6 && faces == 5, "turned {turn}, moved {distance}: {volume} with {faces} faces, against {want}");
        }
    }
}

/// `offset-prism-blunt-arcs-0.69.0.sc`, saved by SolidCraft 0.69.0: that prism with its end moved
/// out 1, which 0.69.0 refused, so the file holds the prism 12 high and the step's error. Opened, it
/// is shown as saved, the rebuild says the body came out differently and keeps it, and Undo shows
/// it 13 high.
#[test]
fn a_blunt_arc_prism_offset_that_0_69_0_refused_builds_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-prism-blunt-arcs-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (volume, _) = prism(&mut s);
    assert!(rel(volume, BLUNT_AREA * 12.0) < 1e-6, "shown as saved: {volume}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1") && said.contains("came out differently"), "{said}");
    let (volume, _) = prism(&mut s);
    assert!(rel(volume, BLUNT_AREA * 12.0) < 1e-6, "kept as saved: {volume}");
    run(&mut s, "edit.undo", json!({}));
    let (volume, faces) = prism(&mut s);
    assert!(rel(volume, BLUNT_AREA * 13.0) < 1e-6 && faces == 5, "rebuilt: {volume} with {faces} faces");
}
