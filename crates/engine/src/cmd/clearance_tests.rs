use cad_geom::det::DetMath;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Aabb3;
use solidcraft_geom::mesh_distance::box_gap;
use solidcraft_geom::prelude::*;

use super::nearest_lists;
use crate::Session;

#[path = "clearance_reuse_tests.rs"]
pub(super) mod reuse;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn cube(s: &mut Session, name: &str, size: f64, corner: [f64; 3]) {
    run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "operation": "new", "body_name": name}));
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// The pair `{a, b}` of a list entry, sorted.
fn pair(v: &Value) -> [String; 2] {
    let mut p = [v["a"].as_str().unwrap_or("").to_string(), v["b"].as_str().unwrap_or("").to_string()];
    p.sort();
    p
}

/// Two 10 mm cubes sharing a 1 mm corner cube overlap by 1 mm³; a third, far off, is pruned.
#[test]
fn an_overlap_of_one_cubic_millimetre_is_reported() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [9.0, 9.0, 9.0]);
    cube(&mut s, "Far", 10.0, [100.0, 0.0, 0.0]);
    let r = run(&mut s, "inspect.clearance", json!({}));
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    assert_eq!(pair(&overlaps[0]), ["A", "B"]);
    assert!((f(&overlaps[0]["volume_mm3"]) - 1.0).abs() < 1e-6, "{r}");
    // Three faces of 1 x 1 from each cube: 6 mm².
    assert!((f(&overlaps[0]["area_mm2"]) - 6.0).abs() < 1e-6, "{r}");
    assert!((f(&overlaps[0]["center"][0]) - 9.5).abs() < 1e-6, "{r}");
    assert_eq!(r["pairs_checked"], 1, "{r}");
    assert_eq!(r["pairs_pruned"], 2, "{r}");
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(0), "{r}");
    // An overlap under min_volume is contact, not an overlap: with a clearance it is near, at 0.
    let r = run(&mut s, "inspect.clearance", json!({"min_volume": 2, "clearance": 0.1}));
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(0), "{r}");
    assert_eq!(f(&r["near"][0]["distance_mm"]), 0.0, "{r}");
    assert!((f(&r["near"][0]["overlap_mm3"]) - 1.0).abs() < 1e-6, "{r}");
}

/// Two cubes 0.5 mm apart are near with a clearance of 1 mm; 2 mm apart they are not.
#[test]
fn pairs_closer_than_the_clearance_are_near() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [10.5, 2.0, 3.0]);
    cube(&mut s, "C", 10.0, [-12.0, 0.0, 0.0]);
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 1, "{r}");
    assert_eq!(pair(&near[0]), ["A", "B"]);
    assert!((f(&near[0]["distance_mm"]) - 0.5).abs() < 1e-9, "{r}");
    assert!(near[0].get("exact").is_none(), "measured on the exact faces: {r}");
    // The points lie on the facing faces x = 10 and x = 10.5.
    let xs = [f(&near[0]["from"][0]), f(&near[0]["to"][0])];
    assert!(xs.iter().any(|x| (x - 10.0).abs() < 1e-9) && xs.iter().any(|x| (x - 10.5).abs() < 1e-9), "{r}");
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(0), "{r}");
    // With no clearance nothing is near; with 2.5 mm C (2 mm from A) is near too.
    let r = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(r["near"].as_array().map(Vec::len), Some(0), "{r}");
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 2.5}));
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 2, "{r}");
    assert_eq!(pair(&near[1]), ["A", "C"]);
    assert!((f(&near[1]["distance_mm"]) - 2.0).abs() < 1e-9, "{r}");
}

/// Distances where the nearest points are on edges, and on curved faces whose meshes are far
/// coarser than the answer: cube edge to cube edge, a cylinder's side to a cube's face, and a
/// large sphere (mesh chord about 1 mm) to a cube.
#[test]
fn distances_are_exact_on_edges_and_curved_faces() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    // Its vertical edge at (12, 13) faces A's at (10, 10): √(2² + 3²).
    cube(&mut s, "B", 10.0, [12.0, 13.0, 0.0]);
    run(&mut s, "solid.cylinder", json!({"base": [-30, 5, 0], "radius": 5, "height": 10, "operation": "new", "body_name": "Pin"}));
    run(&mut s, "solid.sphere", json!({"radius": 500, "center": [5, 5, 510.7], "operation": "new", "body_name": "Ball"}));
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 50, "against": ["A"], "bodies": ["B", "Pin", "Ball"]}));
    let near = r["near"].as_array().cloned().unwrap_or_default();
    let d = |other: &str| near.iter().find(|n| pair(n).contains(&other.to_string())).map(|n| (f(&n["distance_mm"]), n.get("exact").is_none()));
    assert_eq!(near.len(), 3, "{r}");
    let (edge, exact) = d("B").unwrap_or((f64::NAN, false));
    assert!((edge - 13f64.sqrt()).abs() < 1e-6 && exact, "{r}");
    // The pin's side (x = -25) is 25 from A's face x = 0.
    let (side, exact) = d("Pin").unwrap_or((f64::NAN, false));
    assert!((side - 25.0).abs() < 1e-6 && exact, "{r}");
    // The ball's lowest point, (5, 5, 10.7), is 0.7 above A's top.
    let (ball, exact) = d("Ball").unwrap_or((f64::NAN, false));
    assert!((ball - 0.7).abs() < 1e-6 && exact, "{r}");
    // `against` leaves out the pairs among `bodies`, which are by default every other body.
    assert!(near.iter().all(|n| pair(n).contains(&"A".to_string())), "{r}");
    let all = run(&mut s, "inspect.clearance", json!({"clearance": 50, "against": ["A"]}));
    assert_eq!(all["near"].as_array().map(Vec::len), Some(3), "{all}");
}

/// A pin in a hole 0.2 mm wider all round, in a plate whose mesh is coarser than that gap: the
/// plate's flat faces reach over the hole on their surfaces but not on the faces, so the
/// distance is the gap to the hole's wall.
#[test]
fn a_pin_in_a_hole_is_as_far_as_the_holes_wall() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3.2, "height": 4, "base": [10, 10, -1], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [10, 10, -5], "operation": "new", "body_name": "Pin"}));
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(0), "{r}");
    assert!((f(&r["near"][0]["distance_mm"]) - 0.2).abs() < 1e-6, "{r}");
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 0.15}));
    assert_eq!(r["near"].as_array().map(Vec::len), Some(0), "{r}");
}

/// A 40 x 40 x 10 plate, "Plate", with a 90° countersink about Z: as wide as it is high, so its wall
/// is at radius z from z = 5 to the top, with a radius 5 hole on down.
fn countersunk_plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "operation": "new", "body_name": "Plate"}));
    let sink = json!({"base": [0, 0, 5], "axis": [0, 0, 1], "radius": 5, "top_radius": 10, "height": 5, "operation": "cut", "targets": ["Plate"]});
    run(s, "solid.cone", sink);
    run(s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 5, "height": 7, "operation": "cut", "targets": ["Plate"]}));
}

/// The one near pair of the design is `gap` apart, measured on the exact faces, and so are the points
/// it gives.
fn assert_gap(s: &mut Session, gap: f64, what: &str) {
    let r = run(s, "inspect.clearance", json!({"clearance": 6}));
    let near = &r["near"][0];
    assert_eq!(r["near"].as_array().map(Vec::len), Some(1), "{what}: {r}");
    assert!((f(&near["distance_mm"]) - gap).abs() < 1e-6, "{what}: {gap} mm: {r}");
    assert!(near.get("exact").is_none(), "{what}: {r}");
    let between = (0..3).map(|k| (f(&near["from"][k]) - f(&near["to"][k])).det_powi(2)).sum::<f64>().sqrt();
    assert!((between - gap).abs() < 1e-6, "{what}: the points are {between} apart: {r}");
}

/// #40930: a pin with a rim of radius 6 at height `h`, its axis `o` to one side of a 90°
/// countersink's. The rim's point furthest to that side is at radius 6 + o, the wall at that height at
/// radius h, and it leans by 45°: the gap is (h - 6 - o) / √2. A pin with the countersink's own taper
/// is that far off all along one line, and a straight one at its rim. The same with the pin to any
/// side (two of them 1.9° either way of where the rim's circle starts), and with both turned and moved
/// in space.
#[test]
fn a_pin_in_a_countersink_is_as_far_as_its_rim_from_the_wall() {
    let (c, s) = (3599.0 / 3601.0, 120.0 / 3601.0);
    let sides = [[1.0, 0.0], [c, s], [c, -s], [0.28, -0.96], [-1.0, 0.0], [-0.6, 0.8], [-0.96, -0.28]];
    let rows = [(6.02, 0.01), (6.02, 0.015), (6.1, 0.09), (6.1, 0.05), (6.4, 0.1), (6.4, 0.2), (6.4, 0.0)];
    for ((h, o), [x, y]) in rows.into_iter().zip(sides) {
        for tapered in [true, false] {
            let mut s = Session::default();
            countersunk_plate(&mut s);
            let mut pin = json!({"base": [o * x, o * y, h], "axis": [0, 0, 1], "radius": 6, "height": 2, "operation": "new", "body_name": "Pin"});
            if tapered {
                pin["top_radius"] = json!(8);
            }
            run(&mut s, if tapered { "solid.cone" } else { "solid.cylinder" }, pin);
            let gap = (h - 6.0 - o) / 2f64.sqrt();
            let what = format!("rim at {h}, {o} towards ({x}, {y}), tapered: {tapered}");
            assert_gap(&mut s, gap, &what);
            run(&mut s, "solid.move", json!({"bodies": ["Plate", "Pin"], "axis": [1, 2, 2], "angle": "37 deg"}));
            run(&mut s, "solid.move", json!({"bodies": ["Plate", "Pin"], "translate": [120, -45, 80]}));
            assert_gap(&mut s, gap, &format!("{what}, turned in space"));
        }
    }
}

/// #40930: a straight pin that leans in the countersink, set out from the wall so that its gap is
/// known. The rim's nearest point is set `gap` off a point of the wall at height q, along the wall's
/// normal n. The rim runs square to n there: along the wall's level circle, turned up the wall by
/// `lean`. So a step along it brings it no nearer, and a longer one takes it away from the wall, as
/// the rim, of radius 6, bends in more than the wall's circle, of radius q. The pin's centre is to
/// another side than that point here, so the centres don't show the way to it.
#[test]
fn a_pin_leaning_in_a_countersink_is_as_far_as_its_rim_from_the_wall() {
    let half = 0.5f64.sqrt();
    for ([x, y], lean, q, gap) in [([0.8, 0.6], 0.01, 6.02, 0.007), ([-0.6, 0.8], 0.05, 6.1, 0.01), ([0.28, -0.96], -0.03, 6.05, 0.001)] {
        let (n, up) = (Vec3::new(-x, -y, 1.0) * half, Vec3::new(x, y, 1.0) * half);
        let nearest = Vec3::new(q * x, q * y, q) + n * gap;
        let along = (Vec3::new(-y, x, 0.0) + up * lean) * (1.0 / (1.0 + lean * lean).sqrt());
        // Square to the rim there, towards the countersink's axis: the way to the rim's centre.
        let inwards = Vec3::new(-x, -y, 0.0);
        let inwards = inwards - along * inwards.dot(along);
        let inwards = inwards * (1.0 / inwards.len());
        let (base, axis) = (nearest + inwards * 6.0, inwards.cross(along) * -1.0);
        assert!(axis.z > 0.99, "the pin stands up: {axis:?}");
        let mut s = Session::default();
        countersunk_plate(&mut s);
        let pin = json!({"base": [base.x, base.y, base.z], "axis": [axis.x, axis.y, axis.z], "radius": 6, "height": 2, "operation": "new", "body_name": "Pin"});
        run(&mut s, "solid.cylinder", pin);
        assert_gap(&mut s, gap, &format!("a pin leaning by {lean}, towards ({x}, {y})"));
    }
}

/// #40930: the pin's rim rounded by 1 mm. The circle in the middle of the round has radius 5 and lies
/// 1 above the pin's end at h, so its nearest point is (h + 1 - 5 - o) / √2 from the wall, and the round
/// 1 less.
#[test]
fn a_rounded_pin_in_a_countersink_is_as_far_as_its_round_from_the_wall() {
    for (o, gap) in [(0.01, 0.007), (0.1, 0.05)] {
        let h = 4.0 + o + (1.0 + gap) * 2f64.sqrt();
        let mut s = Session::default();
        countersunk_plate(&mut s);
        run(&mut s, "solid.cylinder", json!({"base": [0.6 * o, 0.8 * o, h], "radius": 6, "height": 3, "operation": "new", "body_name": "Pin"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0.6 * o + 6.0, 0.8 * o, h]], "radius": 1, "body": "Pin"}));
        assert_gap(&mut s, gap, &format!("a round {o} to one side"));
    }
}

/// #40936: a cone of radius 10 at its top, z = 10, and an upright post of radius 5 beside it, its axis
/// at (15.2, y). The cone's top rim comes nearest, and both axes are upright, so the gap is the axes'
/// distance less the radii: √(15.2² + y²) - 15. The way to the post is up to 11° either side of where
/// the rim's circle starts, and the gap is the same on both. A cone hardly narrower below is as far.
/// With its axis at (√224, y = ±1), 15 from the cone's, the post touches the rim.
#[test]
fn a_post_beside_a_cone_is_as_far_as_the_cones_rim() {
    let beside = |radius: f64, x: f64, y: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.cone", json!({"radius": radius, "top_radius": 10, "height": 10, "operation": "new", "body_name": "Cone"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 5, "height": 30, "base": [x, y, -5], "axis": [0, 0, 1], "operation": "new", "body_name": "Post"}),
        );
        s
    };
    for radius in [5.0, 9.9] {
        for y in [0.0, 0.5, 1.0, 1.5, 2.0, 3.0] {
            let gap = (15.2f64.det_powi(2) + y * y).sqrt() - 15.0;
            for y in [y, -y] {
                assert_gap(&mut beside(radius, 15.2, y), gap, &format!("a cone from {radius}, a post at y = {y}"));
            }
        }
        for y in [1.0, -1.0] {
            assert_gap(&mut beside(radius, 224f64.sqrt(), y), 0.0, &format!("a cone from {radius}, a post touching at y = {y}"));
        }
    }
    // 0.232859 mm: listed with a limit of 0.25 mm.
    let r = run(&mut beside(5.0, 15.2, 1.0), "inspect.clearance", json!({"clearance": 0.25}));
    assert_eq!(r["near"].as_array().map(Vec::len), Some(1), "{r}");
}

/// Three spheres' nearest neighbours against their distances worked out by hand.
#[test]
fn nearest_distances_of_three_spheres() {
    let mut s = Session::default();
    for (name, r, c) in [("S1", 5.0, [0.0, 0.0, 0.0]), ("S2", 3.0, [12.0, 0.0, 0.0]), ("S3", 2.0, [3.0, 20.0, 4.0])] {
        run(&mut s, "solid.sphere", json!({"radius": r, "center": c, "operation": "new", "body_name": name}));
    }
    let r = run(&mut s, "inspect.clearance", json!({"nearest": 2}));
    let d12 = 12.0 - 8.0;
    let d13 = (9.0f64 + 400.0 + 16.0).sqrt() - 7.0;
    let d23 = (81.0f64 + 400.0 + 16.0).sqrt() - 5.0;
    let want = [("S1", [("S2", d12), ("S3", d13)]), ("S2", [("S1", d12), ("S3", d23)]), ("S3", [("S1", d13), ("S2", d23)])];
    for (body, list) in want {
        let got = r["nearest"][body].as_array().cloned().unwrap_or_default();
        assert_eq!(got.len(), 2, "{body}: {r}");
        for (g, (other, d)) in got.iter().zip(list) {
            assert_eq!(g["body"], other, "{body}: {r}");
            assert!((f(&g["distance_mm"]) - d).abs() < 1e-6, "{body} to {other}: {} against {d}", g["distance_mm"]);
        }
    }
    // One neighbour each.
    let r = run(&mut s, "inspect.clearance", json!({"nearest": 1, "bodies": ["S3"]}));
    assert_eq!(r["nearest"]["S3"].as_array().map(Vec::len), Some(0), "only S3 is in `bodies`, so it has no partner: {r}");
    let r = run(&mut s, "inspect.clearance", json!({"nearest": 1, "bodies": ["S3"], "against": ["S1", "S2"]}));
    assert_eq!(r["nearest"]["S3"][0]["body"], "S1", "{r}");
}

/// `skip_within` leaves out the pairs inside one component (two bodies made to touch, as the
/// parts of a bought component do) and keeps those between components.
#[test]
fn skip_within_leaves_out_a_components_own_pairs() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bought"}));
    cube(&mut s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Insert", 4.0, [8.0, 3.0, 3.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    cube(&mut s, "Plate", 10.0, [-9.5, 0.0, 0.0]);
    let all = run(&mut s, "inspect.clearance", json!({}));
    let pairs: Vec<[String; 2]> = all["overlaps"].as_array().into_iter().flatten().map(pair).collect();
    assert!(pairs.contains(&["Housing".into(), "Insert".into()]) && pairs.contains(&["Housing".into(), "Plate".into()]), "{all}");
    for mode in ["component", "occurrence"] {
        let r = run(&mut s, "inspect.clearance", json!({"skip_within": mode}));
        let pairs: Vec<[String; 2]> = r["overlaps"].as_array().into_iter().flatten().map(pair).collect();
        assert_eq!(pairs, vec![["Housing".to_string(), "Plate".to_string()]], "{mode}: {r}");
        assert!((f(&r["overlaps"][0]["volume_mm3"]) - 50.0).abs() < 1e-6, "{r}");
    }
}

/// A bought assembly with its envelope, and a part beside it: a 10 mm housing with a 4 mm insert
/// in a component, the envelope around both, and a bracket 1.5 mm clear of the housing.
fn bought_with_envelope(s: &mut Session) {
    run(s, "component.create", json!({"name": "Bought"}));
    cube(s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    run(s, "component.create", json!({"name": "Insert part"}));
    cube(s, "Insert", 4.0, [8.0, 3.0, 3.0]);
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "solid.bounding_solid", json!({"component": "Bought", "body_name": "Envelope"}));
    cube(s, "Bracket", 10.0, [13.5, 0.0, 0.0]);
}

/// A component's envelope is left out unless named; with `envelopes` it is checked instead of
/// the bodies inside it, and it is never paired with a body inside it.
#[test]
fn an_envelope_stands_in_for_its_components_bodies_when_asked() {
    let mut s = Session::default();
    bought_with_envelope(&mut s);
    // By default: the bodies themselves. The insert sits in the housing; the bracket is 1.5 mm
    // past the insert (which reaches x = 12).
    let all = run(&mut s, "inspect.clearance", json!({"clearance": 2}));
    let overlaps: Vec<[String; 2]> = all["overlaps"].as_array().into_iter().flatten().map(pair).collect();
    assert_eq!(overlaps, vec![["Housing".to_string(), "Insert".to_string()]], "{all}");
    let near: Vec<[String; 2]> = all["near"].as_array().into_iter().flatten().map(pair).collect();
    assert_eq!(near, vec![["Bracket".to_string(), "Insert".to_string()]], "{all}");
    assert_eq!(all["bodies"], 3, "the envelope is left out: {all}");
    // With envelopes: the envelope (0..12 along X) and the bracket, 1.5 mm apart, and nothing else.
    let env = run(&mut s, "inspect.clearance", json!({"clearance": 2, "envelopes": true}));
    assert_eq!(env["overlaps"].as_array().map(Vec::len), Some(0), "{env}");
    let near: Vec<[String; 2]> = env["near"].as_array().into_iter().flatten().map(pair).collect();
    assert_eq!(near, vec![["Bracket".to_string(), "Envelope".to_string()]], "{env}");
    assert!((f(&env["near"][0]["distance_mm"]) - 1.5).abs() < 1e-6, "{env}");
    assert_eq!(env["bodies"], 2, "{env}");
    // A body named inside an envelope means the envelope; one named against it too.
    let named = run(&mut s, "inspect.clearance", json!({"bodies": ["Bracket"], "against": ["Insert"], "clearance": 2, "envelopes": true}));
    assert_eq!(pair(&named["near"][0]), ["Bracket", "Envelope"], "{named}");
    // Named without `envelopes`, the envelope is checked, but never against what it encloses.
    let named = run(&mut s, "inspect.clearance", json!({"bodies": ["Envelope", "Housing", "Bracket"], "clearance": 2}));
    assert_eq!(named["overlaps"].as_array().map(Vec::len), Some(0), "{named}");
    let near: Vec<[String; 2]> = named["near"].as_array().into_iter().flatten().map(pair).collect();
    assert_eq!(near, vec![["Bracket".to_string(), "Envelope".to_string()]], "{named}");
    assert!(s.execute("inspect.clearance", &json!({"envelopes": "yes"})).is_err());
}

/// Parameters out of range are refused, not guessed at.
#[test]
fn bad_parameters_are_refused() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    for p in [
        json!({"clearance": -1}),
        json!({"clearance": "wide"}),
        json!({"min_volume": -0.1}),
        json!({"nearest": 1e9}),
        json!({"tolerance": 5}),
        json!({"skip_within": "body"}),
        json!({"bodies": ["Nope"]}),
        json!({"against": ["Nope"]}),
    ] {
        assert!(s.execute("inspect.clearance", &p).is_err(), "{p}");
    }
    let r = run(&mut s, "inspect.clearance", json!({"nearest": 3, "skip_within": null}));
    assert_eq!(r["pairs_checked"], 0, "{r}");
    assert_eq!(r["nearest"]["A"].as_array().map(Vec::len), Some(0), "{r}");
}

/// A refused `min_volume` names the limit the command really has: a number is refused from 1e9 up,
/// as every number is, so it says "below 1e9" and not the largest float. A `min_volume` just under
/// 1e9 is still taken, and the other limits are named as before.
#[test]
fn a_refused_min_volume_names_its_real_limit() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    for value in [json!(1e9), json!(1e300), json!(-0.1)] {
        let e = s.execute("inspect.clearance", &json!({"min_volume": value})).unwrap_err().to_string();
        assert!(e.contains("`min_volume` must be a number from 0 to below 1e9"), "{value}: {e}");
        assert!(!e.contains("1797693134862315"), "{value}: {e}");
    }
    run(&mut s, "inspect.clearance", json!({"min_volume": 999_999_999}));
    for (key, value, limit) in [("clearance", 2e6, "1000000"), ("tolerance", 2.0, "1"), ("nearest", 5000.0, "1000")] {
        let e = s.execute("inspect.clearance", &json!({ key: value })).unwrap_err().to_string();
        assert!(e.contains(&format!("`{key}` must be a number from 0 to {limit}")), "{key}: {e}");
    }
}

/// A pin sunk 0.01 mm into a plate 1.7 m long: the shared ring holds π (4.43² − 2.5²) × 0.01 mm³
/// wherever the plate stands, as on a plate of 100 mm (the boolean of the whole plate gave 0.31).
#[test]
fn a_thin_overlap_with_a_large_plate_is_measured_in_full() {
    let ring = std::f64::consts::PI * (4.43f64.det_powi(2) - 2.5f64.det_powi(2)) * 0.01;
    for (length, far) in [(100.0, false), (1700.0, false), (1700.0, true)] {
        let mut s = Session::default();
        let corner = [-length / 2.0, -length / 4.0, 0.0];
        run(&mut s, "solid.box", json!({"length": length, "width": length / 2.0, "height": 5, "corner": corner, "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 2.5, "height": 9, "base": [0, 0, -2], "operation": "cut", "targets": ["Plate"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 2.4, "height": 7, "base": [0, 0, -1.99], "operation": "new", "body_name": "Pin"}));
        run(&mut s, "solid.cylinder", json!({"radius": 4.43, "height": 2, "base": [0, 0, 4.99], "operation": "join", "targets": ["Pin"]}));
        let shift = if far { [-326.3, 13.5, 1278.3] } else { [0.0; 3] };
        if far {
            run(&mut s, "solid.move", json!({"bodies": ["Plate", "Pin"], "translate": shift}));
        }
        let r = run(&mut s, "inspect.clearance", json!({"min_volume": 1e-4}));
        let o = &r["overlaps"][0];
        assert!((f(&o["volume_mm3"]) - ring).abs() < 1e-3 * ring, "{length} {far}: {r}");
        // The ring's centre is on the axis, 0.005 below the plate's face.
        assert!((f(&o["center"][2]) - (4.995 + shift[2])).abs() < 1e-4, "{length} {far}: {r}");
        assert!((f(&o["center"][0]) - shift[0]).abs() < 1e-4, "{length} {far}: {r}");
    }
}

/// Two plates 0.2 mm apart, the upper one set 10 mm in from the lower one's corner, and two set
/// side by side with a 0.2 mm gap: 0.2, not 0 (a point past a corner, on the line of one of its
/// edges, was taken for a point of the face). Gaps under twice the meshes' chord went wrong.
#[test]
fn a_small_gap_past_a_corner_is_not_contact() {
    let mut s = Session::default();
    let plate = |s: &mut Session, name: &str, size: [f64; 3], corner: [f64; 3]| {
        run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "operation": "new", "body_name": name}));
    };
    plate(&mut s, "A", [100.0, 100.0, 2.0], [0.0, 0.0, 0.0]);
    plate(&mut s, "B", [100.0, 100.0, 2.0], [10.0, 10.0, 2.2]);
    plate(&mut s, "C", [100.0, 100.0, 2.0], [0.0, 0.0, 10.0]);
    plate(&mut s, "D", [100.0, 100.0, 2.0], [100.2, 0.0, 10.0]);
    // 3 mm apart in x and 0.2 in z, along their long sides: √(3² + 0.2²).
    plate(&mut s, "E", [1000.0, 100.0, 2.0], [0.0, 300.0, 0.0]);
    plate(&mut s, "F", [1000.0, 100.0, 2.0], [1003.0, 300.0, 2.2]);
    for (a, b, want) in [("A", "B", 0.2), ("C", "D", 0.2), ("E", "F", (9.0f64 + 0.04).sqrt())] {
        let r = run(&mut s, "inspect.clearance", json!({"bodies": [a], "against": [b], "clearance": 5, "nearest": 4}));
        assert!((f(&r["near"][0]["distance_mm"]) - want).abs() < 1e-9, "{a} {b}: {r}");
        assert!((f(&r["nearest"][a][0]["distance_mm"]) - want).abs() < 1e-9, "{a} {b}: {r}");
    }
}

/// A part in the missing quarter of an L-shaped block is 0.3 mm from both inside walls.
/// Its top corners are on the top's support plane, outside the trimmed face (#16393).
#[test]
fn a_small_gap_in_an_inside_corner_is_not_contact() {
    for gap in [0.3, 0.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 200, "width": 200, "height": 10, "corner": [-100, -100, 0], "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 12, "corner": [0, 0, -1], "operation": "new", "body_name": "Cut"}));
        run(&mut s, "solid.combine", json!({"operation": "cut", "target": "Block", "tools": ["Cut"]}));
        run(&mut s, "solid.box", json!({"length": 90, "width": 90, "height": 10, "corner": [gap, gap, 0], "operation": "new", "body_name": "Part"}));
        for params in [json!({"clearance": 1, "nearest": 1}), json!({"nearest": 1})] {
            let r = run(&mut s, "inspect.clearance", params.clone());
            assert_eq!(r["unchecked"], json!([]), "{gap}: {r}");
            assert_eq!(r["overlaps"], json!([]), "{gap}: {r}");
            for body in ["Block", "Part"] {
                assert!((f(&r["nearest"][body][0]["distance_mm"]) - gap).abs() < 1e-9, "{gap}: {r}");
            }
            if params.get("clearance").is_some() {
                assert_eq!(r["near"].as_array().map(Vec::len), Some(1), "{gap}: {r}");
                assert!((f(&r["near"][0]["distance_mm"]) - gap).abs() < 1e-9, "{gap}: {r}");
                assert!(r["near"][0].get("exact").is_none(), "{gap}: {r}");
            } else {
                assert_eq!(r["near"], json!([]), "{gap}: {r}");
            }
        }
    }
}

/// #2283: a knuckle (Ø6, z 3.7 to 8.3, with a 150 mm arm) turning between two frame bands (Ø6,
/// z -1.5 to 3.5 and 8.5 to 13.5) on a shared axis is 0.2 mm from them at every angle. Its axis
/// tilted 1.5e-6 rad (as a STEP round trip leaves it), the band's rim lies on the knuckle's
/// cylinder extended past its end, and a point there was taken for a point of the knuckle at
/// some angles: contact (0) at a point off the body.
#[test]
fn a_hinge_gap_is_measured_on_the_trimmed_faces_at_every_angle() {
    let mut s = Session::default();
    let part = |s: &mut Session, cmd: &str, mut p: Value, name: &str, join: bool| {
        p["body_name"] = json!(name);
        p["operation"] = json!(if join { "join" } else { "new" });
        if join {
            p["targets"] = json!([name]);
        }
        run(s, cmd, p);
    };
    part(&mut s, "solid.cylinder", json!({"radius": 3, "height": 5, "base": [0, 0, -1.5]}), "Frame", false);
    part(&mut s, "solid.cylinder", json!({"radius": 3, "height": 5, "base": [0, 0, 8.5]}), "Frame", true);
    for z in [-1.5, 8.5] {
        part(&mut s, "solid.box", json!({"length": 137.5, "width": 4, "height": 5, "corner": [-140, -2, z]}), "Frame", true);
    }
    part(&mut s, "solid.box", json!({"length": 5, "width": 4, "height": 15, "corner": [-145, -2, -1.5]}), "Frame", true);
    part(&mut s, "solid.cylinder", json!({"radius": 3, "height": 4.6, "base": [0, 0, 3.7]}), "Temple", false);
    part(&mut s, "solid.box", json!({"length": 150, "width": 2, "height": 4.6, "corner": [0, -1, 3.7]}), "Temple", true);
    run(&mut s, "solid.move", json!({"bodies": ["Temple"], "axis": [1, 0, 0], "angle": "1.5e-6 rad"}));
    run(&mut s, "solid.move", json!({"bodies": ["Temple"], "axis": [0, 0, 1], "angle": "29 deg"}));
    for deg in 30..=80 {
        run(&mut s, "solid.move", json!({"bodies": ["Temple"], "axis": [0, 0, 1], "angle": "1 deg"}));
        let r = run(&mut s, "inspect.clearance", json!({"bodies": ["Temple"], "against": ["Frame"], "clearance": 0.5, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "{deg}°: {r}");
        let near = &r["near"][0];
        assert!(near.get("exact").is_none(), "{deg}°: measured on the exact faces: {r}");
        assert!((f(&near["distance_mm"]) - 0.2).abs() < 1e-4, "{deg}°: {r}");
        assert!((f(&r["nearest"]["Temple"][0]["distance_mm"]) - 0.2).abs() < 1e-4, "{deg}°: {r}");
        // The witness points lie on the bodies: the frame's at a band end, the knuckle's at one
        // of its ends.
        let (from, to) = (f(&near["from"][2]), f(&near["to"][2]));
        assert!([3.5, 8.5].iter().any(|z| (from - z).abs() < 1e-4), "{deg}°: the frame's point {from} is at a band end: {r}");
        assert!([3.7, 8.3].iter().any(|z| (to - z).abs() < 1e-4), "{deg}°: the knuckle's point {to} is at a knuckle end: {r}");
    }
}

/// A second call measures only the pairs with a body that changed or moved since the first.
#[test]
fn pairs_whose_bodies_did_not_change_or_move_are_not_measured_again() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bought"}));
    cube(&mut s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Insert", 4.0, [8.0, 3.0, 3.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bracket = run(&mut s, "component.create", json!({"name": "Bracket"}))["component"].as_u64().unwrap();
    cube(&mut s, "Plate", 10.0, [-9.5, 0.0, 0.0]);
    let settings = json!({"clearance": 1});
    let first = run(&mut s, "inspect.clearance", settings.clone());
    assert_eq!((first["pairs_checked"].as_u64(), first["pairs_reused"].as_u64()), (Some(2), Some(0)), "{first}");
    let again = run(&mut s, "inspect.clearance", settings.clone());
    assert_eq!(again["pairs_reused"], 2, "{again}");
    for k in ["overlaps", "near", "unchecked"] {
        assert_eq!(again[k], first[k], "{k}");
    }
    // Other settings are measured afresh.
    assert_eq!(run(&mut s, "inspect.clearance", json!({"clearance": 2}))["pairs_reused"], 0);
    // The bracket moves 1 mm away: only its pair is measured again, and it is now near, not over.
    let o = s.doc.occurrence_of(bracket).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": o, "translate": [-1, 0, 0], "capture": true}));
    let moved = run(&mut s, "inspect.clearance", settings.clone());
    assert_eq!((moved["pairs_checked"].as_u64(), moved["pairs_reused"].as_u64()), (Some(2), Some(1)), "{moved}");
    let overlaps: Vec<[String; 2]> = moved["overlaps"].as_array().into_iter().flatten().map(pair).collect();
    assert_eq!(overlaps, vec![["Housing".to_string(), "Insert".to_string()]], "{moved}");
    assert!((f(&moved["near"][0]["distance_mm"]) - 0.5).abs() < 1e-6, "{moved}");
    let still = run(&mut s, "inspect.clearance", settings);
    assert_eq!(still["pairs_reused"], 2, "nothing changed since: {still}");
    assert_eq!(still["near"], moved["near"]);
}

/// A body rebuilt with other geometry is measured again, not taken from an earlier call.
#[test]
fn a_body_that_changed_shape_is_measured_again() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [10.5, 0.0, 0.0]);
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    assert!((f(&r["near"][0]["distance_mm"]) - 0.5).abs() < 1e-6, "{r}");
    let list = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let length = list["parameters"][0]["name"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": length, "expression": "10.2 mm"}));
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    assert_eq!(r["pairs_reused"], 0, "{r}");
    assert!((f(&r["near"][0]["distance_mm"]) - 0.3).abs() < 1e-6, "{r}");
    // Set back, the first shape's result is the right one again.
    run(&mut s, "parameters.change", json!({"name": length, "expression": "10 mm"}));
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    assert!((f(&r["near"][0]["distance_mm"]) - 0.5).abs() < 1e-6, "{r}");
}

/// A flanged bushing and a headed pin seated in it line to line, on its very axis, the head on
/// the flange. Plain, they touch and share nothing; sunk 0.2 into the flange, the head shares the
/// ring under it. With a fillet under the head against the bore's sharp edge, the fillet's ring
/// is in the flange (about 0.49 mm³), next to walls that lie on one another: an overlap. The clock
/// is not read: what is under test is the result (#2999 dropped it from the sibling tests).
#[test]
fn a_pin_seated_line_to_line_in_its_bushing_is_measured() {
    let ring = std::f64::consts::PI * (7.0f64.det_powi(2) - 4.0f64.det_powi(2)) * 0.2;
    for (sunk, fillet) in [(0.0, false), (0.2, false), (0.0, true)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [100, 0, 0], "operation": "new", "body_name": "Bush"}));
        run(&mut s, "solid.cylinder", json!({"radius": 7.5, "height": 1, "base": [100, 0, 12], "operation": "join", "targets": ["Bush"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "base": [100, 0, -3], "operation": "cut", "targets": ["Bush"]}));
        let z = 13.0 - sunk;
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": z + 2.0, "base": [100, 0, -2], "operation": "new", "body_name": "Pin"}));
        run(&mut s, "solid.cylinder", json!({"radius": 7, "height": 1.5, "base": [100, 0, z], "operation": "join", "targets": ["Pin"]}));
        if fillet {
            run(&mut s, "solid.fillet", json!({"edges": [[104, 0, z]], "radius": 0.3, "body": "Pin"}));
            run(&mut s, "solid.fillet", json!({"edges": [[107, 0, z + 1.5]], "radius": 0.5, "body": "Pin"}));
        }
        let r = run(&mut s, "inspect.clearance", json!({"bodies": ["Pin"], "against": ["Bush"], "min_volume": 0.01, "clearance": 1e-6}));
        assert_eq!(r["unchecked"], json!([]), "sunk {sunk}: {r}");
        if fillet {
            assert!(f(&r["overlaps"][0]["volume_mm3"]) > 0.01, "{r}");
            continue;
        }
        if sunk == 0.0 {
            assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(0), "{r}");
            assert_eq!(f(&r["near"][0]["distance_mm"]), 0.0, "{r}");
        } else {
            let v = f(&r["overlaps"][0]["volume_mm3"]);
            assert!((v - ring).abs() <= 1e-3 * ring, "{v} {ring}: {r}");
        }
    }
}

/// A chamfered pin through a hole of its own radius, its axis a hair off the hole's, the walls
/// all but tangent along two lines: the crescent the pin shares with the plate is reported,
/// against the lens of two circles.
#[test]
fn a_pin_a_hair_off_its_hole_shares_its_crescent() {
    let crescent =
        |r: f64, e: f64| std::f64::consts::PI * r * r - (2.0 * r * r * (e / (2.0 * r)).det_acos() - e / 2.0 * (4.0 * r * r - e * e).sqrt());
    for offset in [5.9e-4, 1e-2] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [-10, -10, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 9, "base": [0, 0, -2], "operation": "cut", "targets": ["Plate"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 9, "base": [offset, 0, -2], "operation": "new", "body_name": "Pin"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[offset + 3.0, 0, 7]], "distance": 0.5, "body": "Pin"}));
        let r = run(&mut s, "inspect.clearance", json!({"min_volume": 1e-9}));
        assert_eq!(r["unchecked"], json!([]), "{offset}: {r}");
        let want = 5.0 * crescent(3.0, offset);
        let got = f(&r["overlaps"][0]["volume_mm3"]);
        assert!((got - want).abs() < 1e-6 * want, "{offset}: {got} against {want}: {r}");
    }
}

/// A small box pressed 0.6 mm into a 2000 × 1000 × 1 mm plate shares 3 × 3 × 0.6 = 5.4 mm³: an
/// overlap, not an unchecked pair.
#[test]
fn a_small_overlap_on_a_large_plate_is_reported() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2000, "width": 1000, "height": 1, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [700, 400, 0.4], "operation": "new", "body_name": "Box"}));
    let r = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(0), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    assert_eq!(pair(&overlaps[0]), ["Box", "Plate"]);
    assert!((f(&overlaps[0]["volume_mm3"]) - 5.4).abs() < 1e-6, "{r}");
}

/// A 40 mm roller lying on a 2000 × 1000 × 3 mm plate, pressed 0.2 mm into it, shares the
/// circular segment along its 10 mm (7.53 mm³). Its curved wall is faceted differently on its
/// own and in the union, so vol(a) + vol(b) − vol(a ∪ b) comes out 0.64 mm³ over the shared
/// volume (2e-5 of the three volumes, past the 1 % of the shared part): the measuring allowance
/// keeps it an overlap, not an unchecked pair.
#[test]
fn a_roller_pressed_into_a_large_plate_is_reported() {
    let (r, depth, length) = (20.0_f64, 0.2_f64, 10.0);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2000, "width": 1000, "height": 3, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": r, "height": length, "base": [100, 50, 3.0 + r - depth], "axis": [1, 0, 0], "operation": "new", "body_name": "Roller"}),
    );
    let res = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(res["unchecked"].as_array().map(Vec::len), Some(0), "{res}");
    let overlaps = res["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{res}");
    assert_eq!(pair(&overlaps[0]), ["Plate", "Roller"]);
    let want = (r * r * ((r - depth) / r).det_acos() - (r - depth) * (r * r - (r - depth) * (r - depth)).sqrt()) * length;
    assert!((f(&overlaps[0]["volume_mm3"]) - want).abs() < 0.01 * want, "{want} {res}");
}

/// Two STL copies of a cube inserted into a design. Returns the names of the two mesh bodies.
fn insert_two_mesh_cubes(s: &mut Session, tag: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("solidcraft-mesh-unchecked-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    for _ in 0..2 {
        run(s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    }
    let _ = std::fs::remove_dir_all(&dir);
    s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect()
}

/// #3249: mesh bodies are not measured, and used to vanish from the answer (`bodies: 0`, nothing
/// unchecked). They are listed in `unchecked` with a reason, and naming one in `bodies` or
/// `against` is not "no solid body".
#[test]
fn mesh_bodies_are_listed_as_unchecked_and_can_be_named() {
    let mut s = Session::default();
    let meshes = insert_two_mesh_cubes(&mut s, "clearance");
    assert_eq!(meshes.len(), 2, "{meshes:?}");
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    assert_eq!((r["bodies"].as_u64(), r["pairs_checked"].as_u64()), (Some(0), Some(0)), "{r}");
    let unchecked = r["unchecked"].as_array().cloned().unwrap_or_default();
    assert_eq!(unchecked.len(), 2, "{r}");
    for (u, name) in unchecked.iter().zip(&meshes) {
        assert_eq!(u["a"].as_str(), Some(name.as_str()), "{r}");
        assert!(u["b"].is_null(), "{r}");
        assert_eq!(u["reason"], "mesh body: not checked", "{r}");
    }
    // Beside solid bodies: those are measured, the meshes are still listed.
    cube(&mut s, "A", 10.0, [100.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [105.0, 0.0, 0.0]);
    let r = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(r["bodies"], 2, "{r}");
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(2), "{r}");
    // A mesh body named in `bodies` or `against` is listed, not refused; an unknown name still is.
    for params in [json!({"bodies": ["A", meshes[0]]}), json!({"bodies": ["A"], "against": [meshes[0]]})] {
        let r = run(&mut s, "inspect.clearance", params.clone());
        let unchecked = r["unchecked"].as_array().cloned().unwrap_or_default();
        assert_eq!(unchecked.len(), 1, "{params}: {r}");
        assert_eq!(unchecked[0]["a"].as_str(), Some(meshes[0].as_str()), "{params}: {r}");
    }
    let e = s.execute("inspect.clearance", &json!({"bodies": ["Nope"]})).unwrap_err().to_string();
    assert!(e.contains("`Nope`"), "{e}");
}

/// A pin turned from a profile (its wall in three faces) in the bore of a tube of its own size
/// (in two faces), its end inside the bore, a hair off the axis, and a slit tube with the pin
/// through it: touching, not overlapping. Their facets cross where one body's faces end on the
/// shared cylinder, and the pairs were left unchecked ("could not be intersected there").
#[test]
fn a_turned_pin_in_a_bore_of_its_size_is_contact() {
    let mut s = Session::default();
    let pin = |s: &mut Session, name: &str, off: [f64; 3], z0: f64, z1: f64| {
        run(s, "sketch.create", json!({"plane": {"origin": off, "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, z0], "p1": [3, z1]}));
        run(s, "solid.revolve", json!({"axis": "y", "body_name": name}));
    };
    let tube = |s: &mut Session, name: &str, x: f64| {
        run(s, "solid.cylinder", json!({"radius": 5.25, "height": 19.55, "base": [x, 0, 0], "body_name": name}));
        run(s, "solid.cylinder", json!({"radius": 3, "height": 19.55, "base": [x, 0, 0], "operation": "cut", "targets": [name]}));
    };
    pin(&mut s, "Pin", [2.2e-8, 4.7e-7, 0.0], -2.35, 9.65);
    tube(&mut s, "Tube", 0.0);
    pin(&mut s, "Through", [30.0, 0.0, 0.0], -3.0, 22.0);
    tube(&mut s, "Slit", 30.0);
    run(&mut s, "solid.box", json!({"length": 8, "width": 0.1, "height": 21, "corner": [22, -0.05, -1], "operation": "cut", "targets": ["Slit"]}));
    let r = run(&mut s, "inspect.clearance", json!({"bodies": ["Pin", "Through"], "against": ["Tube", "Slit"], "clearance": 1e-6}));
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(0), "{r}");
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(0), "{r}");
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.iter().map(pair).collect::<Vec<_>>(), [["Pin", "Tube"], ["Slit", "Through"]], "{r}");
    assert!(near.iter().all(|n| f(&n["distance_mm"]) == 0.0 && n.get("overlap_mm3").is_none()), "{r}");
}

/// A pin of a bore's size through a D-bore whose flat is 0.022 mm inside the pin shares a
/// sliver with the tube along the whole bore (the circular segment beyond the flat, 0.21 mm³):
/// an overlap, not contact. Only the facetings of the shared cylinder may cross unseen; the flat
/// reaches into it.
#[test]
fn a_pin_through_a_d_bore_of_its_size_overlaps_the_flat() {
    let (r, flat, length) = (3.0_f64, 2.978_f64, 19.55);
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5.25, "height": length, "base": [0, 0, 0], "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": length, "base": [0, 0, 0], "operation": "cut", "targets": ["Tube"]}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 2, "height": length, "corner": [flat, -1, 0], "operation": "join", "targets": ["Tube"]}));
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": length + 6.0, "base": [0, 0, -3], "operation": "new", "body_name": "Pin"}));
    let res = run(&mut s, "inspect.clearance", json!({"bodies": ["Pin"], "against": ["Tube"], "clearance": 1e-6}));
    let want = (r * r * (flat / r).det_acos() - flat * (r * r - flat * flat).sqrt()) * length;
    let overlaps = res["overlaps"].as_array().cloned().unwrap_or_default();
    assert!(res["near"].as_array().is_none_or(|n| n.is_empty()), "{res}");
    assert_eq!(res["unchecked"].as_array().map(Vec::len), Some(0), "{res}");
    assert_eq!(overlaps.len(), 1, "{res}");
    assert!((f(&overlaps[0]["volume_mm3"]) - want).abs() < 0.05 * want, "{want} {res}");
}

/// #21554: a pair whose overlap boolean failed (`unchecked`) must not fall through to
/// `nearest_lists`, where `body_distance` would report the colliding pair as `0.0` mm contact.
#[test]
fn unchecked_pairs_are_excluded_from_nearest() {
    use std::cell::RefCell;

    use cad_values::Vec3;
    use solidcraft_geom::Aabb3;

    use super::{PairContext, PairResult, collect_pair_results};

    let bx = |x0: f64, x1: f64| Aabb3 { min: Vec3::new(x0, 0.0, 0.0), max: Vec3::new(x1, 10.0, 10.0) };
    // A overlaps B and D (both unchecked) and sits 5 mm clear of C; B touches C (0 mm) and D.
    let names = ["A", "B", "C", "D"];
    let subjects = [0, 1, 2, 3];
    let boxes = [bx(0.0, 10.0), bx(5.0, 15.0), bx(15.0, 25.0), bx(2.0, 12.0)];
    let allowed = |i: usize, j: usize| i != j;
    let ctx = PairContext { names: &names, subjects: &subjects, boxes: &boxes, allowed: &allowed, gap: 0.0, min_volume: 0.01, nearest: 2 };

    // (0, 1) failed in measure_pair (`r.unchecked`); (3, 0) failed as `Err` (reversed indices).
    let close = [(0, 1), (3, 0)];
    let results = [
        Ok(PairResult { unchecked: Some("an intersection was missed".into()), ..PairResult::default() }),
        Err(solidcraft_kernel::KernelError::Failed("boolean failed".into())),
    ];
    let mut unchecked = Vec::new();
    let asked = RefCell::new(Vec::new());
    let summary = collect_pair_results(&ctx, &close, results, &mut unchecked, |pairs| {
        asked.borrow_mut().extend_from_slice(pairs);
        pairs
            .iter()
            .map(|&(i, j)| {
                let d = match (i.min(j), i.max(j)) {
                    (0, 1) | (0, 3) | (1, 2) | (1, 3) => 0.0,
                    (0, 2) => 5.0,
                    (2, 3) => 3.0,
                    _ => 100.0,
                };
                Ok(Some(d))
            })
            .collect()
    });

    assert!(summary.overlaps.is_empty());
    assert!(summary.near.is_empty());
    assert_eq!(unchecked.len(), 2);
    assert!(asked.borrow().iter().all(|&p| p != (0, 1) && p != (0, 3)), "unchecked pairs must never be sent to body_distance: {:?}", asked.borrow());

    let a_near: Vec<(&str, f64)> = summary.nearest["A"].iter().map(|n| (n.body.as_str(), n.distance_mm)).collect();
    assert_eq!(a_near, vec![("C", 5.0)], "A must only report checked neighbour C: {a_near:?}");
    assert!(summary.nearest["B"].iter().all(|n| n.body != "A"), "B must not report unchecked A: {:?}", summary.nearest["B"]);
    assert!(summary.nearest["D"].iter().all(|n| n.body != "A"), "D must not report unchecked A: {:?}", summary.nearest["D"]);

    // Checked overlaps keep appearing in `nearest` at 0.0 mm as documented.
    let mut unchecked_ok = Vec::new();
    let overlap_results = [
        Ok(PairResult { overlap: Some((5.0, 20.0, bx(5.0, 10.0), Vec3::new(7.5, 5.0, 5.0))), ..PairResult::default() }),
        Ok(PairResult { unchecked: Some("an intersection was missed".into()), ..PairResult::default() }),
    ];
    let summary_ok = collect_pair_results(&ctx, &close, overlap_results, &mut unchecked_ok, |pairs| {
        pairs
            .iter()
            .map(|&(i, j)| {
                let d = match (i.min(j), i.max(j)) {
                    (0, 2) => 5.0,
                    (1, 2) | (1, 3) => 0.0,
                    (2, 3) => 3.0,
                    _ => 100.0,
                };
                Ok(Some(d))
            })
            .collect()
    });
    assert_eq!(summary_ok.overlaps.len(), 1);
    assert_eq!(unchecked_ok.len(), 1);
    let a_near_ok: Vec<(&str, f64)> = summary_ok.nearest["A"].iter().map(|n| (n.body.as_str(), n.distance_mm)).collect();
    assert_eq!(a_near_ok, vec![("B", 0.0), ("C", 5.0)]);
}

/// Reference overlap volume (mm³) for the fixed fixture below: a flat-faced rib penetrating
/// 1.35 mm (`d = 48.65 mm`) into an `R = 50 mm` cylinder over height `h = 13 mm`:
/// `(R² · arccos(d / R) − d · √(R² − d²)) · h ≈ 270.7796 mm³`.
const RIB_CYLINDER_OVERLAP_MM3: f64 = 270.7796;

/// Saves a hollow cylinder (`CylBody`, outer radius 50, inner radius 40, z 0..40), a part with a
/// mounting plate touching z = 40 and a rib penetrating 1.35 mm into the cylinder wall over z
/// 27..40 (~271 mm³, with no vertex of either solid strictly inside the other), and a touching-only
/// part without the penetrating rib.
fn save_linked_cylinder_and_rib_parts(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let cyl_path = dir.join("cyl.sc");
    let rib_path = dir.join("rib.sc");
    let touch_path = dir.join("touch.sc");

    let mut cyl = Session::default();
    run(&mut cyl, "solid.cylinder", json!({"radius": 50, "height": 40, "base": [0, 0, 0], "operation": "new", "body_name": "CylBody"}));
    run(&mut cyl, "solid.cylinder", json!({"radius": 40, "height": 42, "base": [0, 0, -1], "operation": "cut", "targets": ["CylBody"]}));
    run(&mut cyl, "file.save", json!({"path": cyl_path.to_string_lossy()}));

    // Under the 90° Z rotation matrix [0, -1, 0, tx,  1, 0, 0, ty,  0, 0, 1, tz]:
    // local (lx, ly, lz) maps to world (-ly + tx, lx + ty, lz + tz).
    // Plate: lx -10..10, ly -65..-42, lz 40..46 -> world relative to origin: x 42..65, y -10..10, z 40..46 (touches z = 40 at 0 mm gap).
    // Rib:   lx -20..20, ly -65..-48.65, lz 27..40 -> world relative: x 48.65..65, y -20..20, z 27..40 (1.35 mm penetration, all corners at r >= 52.6 > 50).
    let mut rib = Session::default();
    run(
        &mut rib,
        "solid.box",
        json!({"length": 20, "width": 23, "height": 6, "corner": [-10, -65, 40], "operation": "new", "body_name": "PartBody"}),
    );
    run(
        &mut rib,
        "solid.box",
        json!({"length": 40, "width": 16.35, "height": 13, "corner": [-20, -65, 27], "operation": "join", "targets": ["PartBody"]}),
    );
    run(&mut rib, "file.save", json!({"path": rib_path.to_string_lossy()}));

    let mut touch = Session::default();
    run(
        &mut touch,
        "solid.box",
        json!({"length": 20, "width": 23, "height": 6, "corner": [-10, -65, 40], "operation": "new", "body_name": "TouchBody"}),
    );
    run(&mut touch, "file.save", json!({"path": touch_path.to_string_lossy()}));

    (cyl_path, rib_path, touch_path)
}

/// 1-level linked sub-assembly: a cylinder body in a linked component checked against a part
/// inserted via `component.insert_design` with a non-identity rotation+translation matrix far from
/// the origin, followed by `timeline.compute_all`. Verifies both the ~271 mm³ rib overlap (where
/// no vertex of either solid is strictly inside the other) and the 0 mm touching-face contact.
#[test]
fn linked_subassembly_with_rotated_part_detects_rib_overlap_and_touching_face() {
    let dir = std::env::temp_dir().join(format!("solidcraft-clearance-linked-1level-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (cyl_path, rib_path, touch_path) = save_linked_cylinder_and_rib_parts(&dir);

    let tx = -430.5;
    let ty = -1100.0;
    let tz = -693.8051;
    let matrix = json!([0, -1, 0, tx, 1, 0, 0, ty, 0, 0, 1, tz]);
    let want_vol = RIB_CYLINDER_OVERLAP_MM3;

    // Part A: overlapping rib (1.35 mm penetration, ~271 mm³) + touching mounting face (0 mm gap).
    let mut sub = Session::default();
    let cyl_ins = run(&mut sub, "component.insert_design", json!({"path": cyl_path.to_string_lossy(), "name": "CylLink", "translate": [tx, ty, tz]}));
    let part_ins = run(&mut sub, "component.insert_design", json!({"path": rib_path.to_string_lossy(), "name": "RibLink", "matrix": matrix}));
    let cyl_body = cyl_ins["bodies"][0].as_str().unwrap().to_string();
    let part_body = part_ins["bodies"][0].as_str().unwrap().to_string();
    let rebuilt = run(&mut sub, "timeline.compute_all", json!({}));
    assert_eq!(rebuilt["errors"], 0, "{rebuilt}");

    // Confirm the test point lies strictly inside both world bodies.
    let probe = [tx + 49.3, ty, tz + 33.5];
    for name in [&cyl_body, &part_body] {
        let cls = run(&mut sub, "inspect.classify_points", json!({"body": name, "points": [probe]}));
        assert_eq!(cls["results"][0]["class"], "inside", "{name}: {cls}");
    }

    let r = run(&mut sub, "inspect.clearance", json!({"bodies": [&part_body], "against": [&cyl_body], "clearance": 0.5}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    assert_eq!(pair(&overlaps[0]), {
        let mut expected = [cyl_body.clone(), part_body.clone()];
        expected.sort();
        expected
    });
    let got_vol = f(&overlaps[0]["volume_mm3"]);
    assert!((got_vol - want_vol).abs() < 0.02 * want_vol, "got {got_vol} vs expected {want_vol}: {r}");
    assert!((f(&overlaps[0]["center"][0]) - (tx + 49.2)).abs() < 1.0, "{r}");
    assert!((f(&overlaps[0]["center"][1]) - ty).abs() < 1.0, "{r}");
    assert!((f(&overlaps[0]["center"][2]) - (tz + 33.5)).abs() < 1.0, "{r}");

    // Part B: touching-only mounting face (0 mm gap, no rib overlap) must report in `near` at 0 mm.
    let mut sub_touch = Session::default();
    let cyl_ins =
        run(&mut sub_touch, "component.insert_design", json!({"path": cyl_path.to_string_lossy(), "name": "CylLink", "translate": [tx, ty, tz]}));
    let touch_ins =
        run(&mut sub_touch, "component.insert_design", json!({"path": touch_path.to_string_lossy(), "name": "TouchLink", "matrix": matrix}));
    let cyl_body = cyl_ins["bodies"][0].as_str().unwrap().to_string();
    let touch_body = touch_ins["bodies"][0].as_str().unwrap().to_string();
    run(&mut sub_touch, "timeline.compute_all", json!({}));

    let r = run(&mut sub_touch, "inspect.clearance", json!({"bodies": [&touch_body], "against": [&cyl_body], "clearance": 0.5}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    assert_eq!(r["overlaps"], json!([]), "{r}");
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 1, "{r}");
    assert_eq!(f(&near[0]["distance_mm"]), 0.0, "{r}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// 2-level nested linked sub-assembly: tests both inserting the saved sub-assembly into a parent
/// scene with a second rotation+translation matrix, and placing linked components under a nested
/// sub-assembly component (2-level occurrence path) with non-identity matrices at both levels.
#[test]
fn nested_two_level_linked_subassembly_detects_overlap() {
    let dir = std::env::temp_dir().join(format!("solidcraft-clearance-linked-2level-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (cyl_path, rib_path, _) = save_linked_cylinder_and_rib_parts(&dir);
    let sub_path = dir.join("subasm.sc");

    let tx = -430.5;
    let ty = -1100.0;
    let tz = -693.8051;
    let inner_matrix = json!([0, -1, 0, tx, 1, 0, 0, ty, 0, 0, 1, tz]);
    // Second rigid rotation+translation (+90° about X, plus translation) for the parent scene.
    let outer_matrix = json!([1, 0, 0, 250.0, 0, 0, -1, 120.0, 0, 1, 0, -80.0]);
    let want_vol = RIB_CYLINDER_OVERLAP_MM3;

    // Build and save the sub-assembly containing both linked components.
    let mut sub = Session::default();
    run(&mut sub, "component.insert_design", json!({"path": cyl_path.to_string_lossy(), "name": "CylLink", "translate": [tx, ty, tz]}));
    run(&mut sub, "component.insert_design", json!({"path": rib_path.to_string_lossy(), "name": "RibLink", "matrix": inner_matrix}));
    run(&mut sub, "file.save", json!({"path": sub_path.to_string_lossy()}));

    // Case 2a: saved sub-assembly inserted into a parent scene with a non-identity matrix.
    let mut scene_linked = Session::default();
    let ins =
        run(&mut scene_linked, "component.insert_design", json!({"path": sub_path.to_string_lossy(), "name": "SubAsm", "matrix": outer_matrix}));
    let bodies: Vec<String> = ins["bodies"].as_array().unwrap().iter().filter_map(|v| v.as_str().map(String::from)).collect();
    assert_eq!(bodies.len(), 2, "{ins}");
    run(&mut scene_linked, "timeline.compute_all", json!({}));

    let r = run(&mut scene_linked, "inspect.clearance", json!({"bodies": [&bodies[1]], "against": [&bodies[0]], "clearance": 0.5}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    let got_vol = f(&overlaps[0]["volume_mm3"]);
    assert!((got_vol - want_vol).abs() < 0.02 * want_vol, "2a got {got_vol} vs expected {want_vol}: {r}");

    // Case 2b: true 2-level occurrence hierarchy (Scene -> SubAsm -> CylLink / RibLink), each with
    // non-identity rotation+translation matrices.
    let mut scene_nested = Session::default();
    let sub_comp = run(&mut scene_nested, "component.create", json!({"name": "SubAsm", "activate": false}));
    let sub_id = sub_comp["component"].as_u64().unwrap();
    let sub_occ = sub_comp["occurrence"].as_u64().unwrap();
    run(&mut scene_nested, "occurrence.move", json!({"occurrence": sub_occ, "matrix": outer_matrix, "capture": true, "move_grounded": true}));
    let cyl_ins = run(
        &mut scene_nested,
        "component.insert_design",
        json!({"path": cyl_path.to_string_lossy(), "name": "CylLink", "parent": sub_id, "translate": [tx, ty, tz]}),
    );
    let part_ins = run(
        &mut scene_nested,
        "component.insert_design",
        json!({"path": rib_path.to_string_lossy(), "name": "RibLink", "parent": sub_id, "matrix": inner_matrix}),
    );
    let cyl_body = cyl_ins["bodies"][0].as_str().unwrap().to_string();
    let part_body = part_ins["bodies"][0].as_str().unwrap().to_string();
    run(&mut scene_nested, "timeline.compute_all", json!({}));

    let r = run(&mut scene_nested, "inspect.clearance", json!({"bodies": [&part_body], "against": [&cyl_body], "clearance": 0.5}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    let got_vol = f(&overlaps[0]["volume_mm3"]);
    assert!((got_vol - want_vol).abs() < 0.02 * want_vol, "2b got {got_vol} vs expected {want_vol}: {r}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `solidcraft_kernel::overlap_witness` detects interior overlap when a rib pierces a cylinder
/// wall without any vertex of either solid lying inside the other, and returns `None` when two
/// solids only touch along a planar face (0 mm gap).
#[test]
fn overlap_witness_catches_rib_penetrating_cylinder_without_interior_vertices() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 40, "base": [0, 0, 0], "operation": "new", "body_name": "Cyl"}));
    run(&mut s, "solid.box", json!({"length": 16.35, "width": 40, "height": 13, "corner": [48.65, -20, 27], "operation": "new", "body_name": "Rib"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 6, "corner": [35, -10, 40], "operation": "new", "body_name": "Touch"}));
    let st = s.world_state().unwrap();
    let cyl = st.body("Cyl").unwrap();
    let rib = st.body("Rib").unwrap();
    let touch = st.body("Touch").unwrap();
    let (mc, mr, mt) = (cyl.mesh(), rib.mesh(), touch.mesh());
    let sc = solidcraft_kernel::DistanceShape::new(&cyl.body, &mc, cyl.display_tol());
    let sr = solidcraft_kernel::DistanceShape::new(&rib.body, &mr, rib.display_tol());
    let stouch = solidcraft_kernel::DistanceShape::new(&touch.body, &mt, touch.display_tol());

    let witness = solidcraft_kernel::overlap_witness(&sc, &sr).unwrap();
    assert!(witness.is_some(), "rib penetrating cylinder wall must yield an exact overlap witness");
    let no_witness = solidcraft_kernel::overlap_witness(&sc, &stouch).unwrap();
    assert!(no_witness.is_none(), "touching-only solids must not produce an overlap witness: {no_witness:?}");
}

/// `timeline.compute_all` clears `clearance_cache` so a full recompute measures pairs afresh.
#[test]
fn timeline_compute_all_clears_clearance_cache() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [9.0, 0.0, 0.0]);
    let first = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(first["pairs_reused"], 0, "{first}");
    let second = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(second["pairs_reused"], 1, "{second}");
    run(&mut s, "timeline.compute_all", json!({}));
    let after = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(after["pairs_reused"], 0, "{after}");
    assert_eq!(after["overlaps"].as_array().map(Vec::len), Some(1), "{after}");
}

/// Socket Reach (#21884), on the issue's example: a 19 mm socket over a bolt head with a wall
/// 12 mm from the axis has 2.5 mm to spare; a rib 3 mm out of the wall into its path blocks it.
/// The socket comes from the side the edge has no material on; flipped, it runs into the plate.
#[test]
fn a_socket_is_blocked_by_a_rib_in_its_path_and_not_by_a_wall_beside_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 30, 5], "radius": 6.5, "height": 5, "operation": "new", "body_name": "Head"}));
    run(&mut s, "solid.box", json!({"corner": [42, 0, 5], "length": 5, "width": 60, "height": 40, "operation": "new", "body_name": "Wall"}));
    // The head's top edge: a circle of radius 6.5 about (30, 30) at z = 10.
    let reach = |s: &mut Session, extra: Value| {
        let mut p = json!({"edge": [36.5, 30, 10], "diameter": 19, "length": 30});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        run(s, "inspect.socket_reach", p)
    };
    let clear = reach(&mut s, json!({}));
    assert_eq!(clear["clear"], json!(true), "{clear}");
    assert_eq!(clear["origin"], json!([30.0, 30.0, 10.0]), "{clear}");
    assert!((f(&clear["direction"][2]) - 1.0).abs() < 1e-9, "away from the head, up: {clear}");
    assert_eq!(clear["blocked"], json!([]), "the wall is 2.5 mm clear");
    // A rib 3 mm out of the wall reaches 0.5 mm into the socket's path.
    run(&mut s, "solid.box", json!({"corner": [39, 26, 5], "length": 3, "width": 8, "height": 40, "operation": "new", "body_name": "Rib"}));
    let bodies_before = s.model.state().bodies.len();
    let blocked = reach(&mut s, json!({}));
    assert_eq!(blocked["clear"], json!(false), "{blocked}");
    let rows = blocked["blocked"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.iter().map(|r| r["body"].as_str().unwrap_or("")).collect::<Vec<_>>(), ["Rib"], "{blocked}");
    assert!(f(&rows[0]["volume_mm3"]) > 0.0 && f(&rows[0]["from_mm"]).abs() < 1e-6, "{blocked}");
    // Ignored, the rib leaves the socket clear.
    assert_eq!(reach(&mut s, json!({"ignore": ["Rib"]}))["clear"], json!(true));
    // Flipped, the socket's space runs down through the head and the plate.
    let down = reach(&mut s, json!({"flip": true}));
    assert!((f(&down["direction"][2]) + 1.0).abs() < 1e-9, "{down}");
    let bodies: Vec<&str> = down["blocked"].as_array().into_iter().flatten().filter_map(|r| r["body"].as_str()).collect();
    assert!(bodies.contains(&"Plate") && bodies.contains(&"Head"), "{down}");
    // Nothing is added to the design.
    assert_eq!(s.model.state().bodies.len(), bodies_before);
    // Refused: a straight edge, a socket of no size, an unknown body to ignore.
    for (bad, why) in [
        (json!({"edge": [50, 0, 0], "diameter": 19, "length": 30}), "a straight edge"),
        (json!({"edge": [36.5, 30, 10], "diameter": 0, "length": 30}), "no diameter"),
        (json!({"edge": [36.5, 30, 10], "diameter": 19, "length": -1}), "a negative length"),
        (json!({"edge": [36.5, 30, 10], "diameter": 19, "length": 30, "ignore": ["Nope"]}), "an unknown body"),
    ] {
        assert!(s.execute("inspect.socket_reach", &bad).is_err(), "{why}");
    }
}

/// A 10 mm pin on the origin along Z and one body made by `other`, both turned about the origin by
/// `about_y` and then `about_x` degrees; with a point on the pin's top edge, turned with them. The
/// edge lies in the plane z = 10 before the turns.
fn pin_and_a_body_turned(other: (&str, Value), about_y: f64, about_x: f64) -> (Session, [f64; 3]) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Pin"}));
    let (command, mut made) = other;
    made["operation"] = json!("new");
    made["body_name"] = json!("Other");
    run(&mut s, command, made);
    for (axis, angle) in [([0, 1, 0], about_y), ([1, 0, 0], about_x)] {
        if angle != 0.0 {
            let turn = json!({"bodies": ["Pin", "Other"], "axis": axis, "origin": [0, 0, 0], "angle": format!("{angle} deg")});
            run(&mut s, "solid.move", turn);
        }
    }
    let ((sin_y, cos_y), (sin_x, cos_x)) = (about_y.to_radians().det_sin_cos(), about_x.to_radians().det_sin_cos());
    // (0, 5, 10) about Y, then about X.
    let (x, z) = (10.0 * sin_y, 10.0 * cos_y);
    (s, [x, 5.0 * cos_x - z * sin_x, 5.0 * sin_x + z * cos_x])
}

/// Checks that `Other` first comes into the socket's way `want` mm along its axis, whatever else
/// `extra` asks for, and that a socket a little shorter than that is clear of it.
fn check_first_met(what: &str, s: &mut Session, edge: [f64; 3], diameter: f64, extra: &Value, want: f64) {
    let mut reach = |length: f64| {
        let mut p = json!({"edge": edge, "diameter": diameter, "length": length, "ignore": ["Pin"]});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(s, "inspect.socket_reach", p)
    };
    let met = reach(60.0);
    let rows = met["blocked"].as_array().cloned().unwrap_or_default();
    assert!(rows.len() == 1 && rows[0]["body"] == "Other" && met["unchecked"] == json!([]), "{what}: {met}");
    assert!((f(&rows[0]["from_mm"]) - want).abs() < 1e-5, "{what}: wanted {want}: {met}");
    let short = reach(want - 0.01);
    assert_eq!((&short["clear"], &short["blocked"]), (&json!(true), &json!([])), "{what}, {} mm long: {short}", want - 0.01);
}

/// #41972: how far away a part in the socket's way is doesn't change when the assembly is turned: a
/// plate 30 mm over the edge is 30 mm away at every tilt and for every socket. It came out nearer by
/// the socket's radius times the sine of twice the tilt, down to 0.
#[test]
fn a_part_in_a_tilted_sockets_way_is_as_far_as_in_an_upright_ones() {
    let plate = || ("solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [-30, -30, 40]}));
    for (about_y, about_x) in [(0, 0), (5, 0), (15, 0), (30, 0), (45, 0), (60, 0), (75, 0), (90, 0), (45, 30), (20, 65)] {
        let (mut s, edge) = pin_and_a_body_turned(plate(), about_y.into(), about_x.into());
        let diameters: &[f64] = if about_y == 45 { &[8.0, 14.0, 20.0, 40.0, 60.0] } else { &[20.0] };
        for &diameter in diameters {
            check_first_met(&format!("turned {about_y} and {about_x}, {diameter} wide"), &mut s, edge, diameter, &json!({}), 30.0);
        }
    }
    // From the other side, down past the pin: a plate whose top is 30 mm under the edge.
    let under = ("solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [-30, -30, -25]}));
    let (mut s, edge) = pin_and_a_body_turned(under, 45.0, 30.0);
    check_first_met("flipped", &mut s, edge, 20.0, &json!({"flip": true}), 30.0);
}

/// The same for round parts, upright and tilted (#41972). A 20 mm socket meets the lowest point of a
/// ball, of a bar lying across and of a cone's tip where that is within 10 mm of its axis, and else
/// the part where the socket's side cuts it: a ball of radius 8 whose centre is 14 mm off the axis
/// reaches √(8² − 4²) under its centre there, a bar of radius 5 that lies 12 mm off √(5² − 2²).
#[test]
fn a_round_part_in_a_tilted_sockets_way_is_met_where_its_surface_is() {
    let bar = |x: f64| json!({"radius": 5, "height": 60, "base": [x, -30, 40], "axis": [0, 1, 0]});
    for (what, command, made, want) in [
        ("a ball", "solid.sphere", json!({"radius": 8, "center": [6, 0, 40]}), 22.0),
        ("a ball beside", "solid.sphere", json!({"radius": 8, "center": [14, 0, 40]}), 30.0 - 48.0_f64.sqrt()),
        ("a bar", "solid.cylinder", bar(0.0), 25.0),
        ("a bar beside", "solid.cylinder", bar(12.0), 30.0 - 21.0_f64.sqrt()),
        ("a cone", "solid.cone", json!({"radius": 12, "height": 18, "base": [3, 0, 48], "axis": [0, 0, -1]}), 20.0),
    ] {
        for (about_y, about_x) in [(0.0, 0.0), (45.0, 30.0)] {
            let (mut s, edge) = pin_and_a_body_turned((command, made.clone()), about_y, about_x);
            check_first_met(&format!("{what}, turned {about_y} and {about_x}"), &mut s, edge, 20.0, &json!({}), want);
        }
    }
}

/// Socket Reach over a bolt head with mesh bodies about: one far from the socket's space is
/// left out, as a solid there would be; one in its way cannot be measured, so the socket is not
/// reported clear and the body is listed as unchecked.
#[test]
fn a_mesh_body_in_the_sockets_way_keeps_it_from_being_reported_clear() {
    let dir = std::env::temp_dir().join(format!("solidcraft-socket-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = |name: &str, corner: [f64; 3]| {
        let path = dir.join(format!("{name}.stl"));
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 6, "width": 6, "height": 6, "corner": corner, "body_name": name}));
        run(&mut part, "file.export", json!({"path": path.to_string_lossy()}));
        path
    };
    let (far, near) = (stl("Far", [80.0, 40.0, 0.0]), stl("Near", [27.0, 27.0, 20.0]));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 30, 5], "radius": 6.5, "height": 5, "operation": "new", "body_name": "Head"}));
    let reach = |s: &mut Session| run(s, "inspect.socket_reach", json!({"edge": [36.5, 30, 10], "diameter": 19, "length": 30}));
    let meshes = |s: &Session| s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect::<Vec<_>>();
    run(&mut s, "file.insert_mesh", json!({"path": far.to_string_lossy()}));
    let far_name = meshes(&s);
    assert_eq!(far_name.len(), 1, "the far cube is a mesh body");
    let clear = reach(&mut s);
    assert_eq!((clear["clear"].clone(), clear["unchecked"].clone()), (json!(true), json!([])), "far from the socket: {clear}");
    run(&mut s, "file.insert_mesh", json!({"path": near.to_string_lossy()}));
    let near_name: Vec<String> = meshes(&s).into_iter().filter(|n| !far_name.contains(n)).collect();
    let _ = std::fs::remove_dir_all(&dir);
    let unsure = reach(&mut s);
    assert_eq!(unsure["clear"], json!(false), "a mesh body in the way is not measured: {unsure}");
    assert_eq!(unsure["blocked"], json!([]), "{unsure}");
    let rows: Vec<&str> = unsure["unchecked"].as_array().into_iter().flatten().filter_map(|u| u["body"].as_str()).collect();
    assert_eq!(rows, near_name, "only the cube in the way: {unsure}");
}

/// #22050: a tenon seated flush inside a matching slot/window (nominally coincident faces,
/// vertices within ~3e-5 mm) is flush contact (0 mm), not left in `unchecked`, while a tenon
/// that actually penetrates the slot wall is reported as an overlap (never falsely cleared),
/// and a small clearance gap reports its exact gap.
#[test]
fn flush_tenon_in_slot_is_contact_and_penetration_is_overlap() {
    let make_slotted_plate = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 50, "width": 50, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 14, "corner": [0, 0, -2], "operation": "new", "body_name": "Cut"}));
        run(s, "solid.combine", json!({"operation": "cut", "target": "Plate", "tools": ["Cut"]}));
    };

    // Flush contact cases: exact flush, shifted 3e-5 mm along the slot axis, and stepped tenon
    // with a shoulder sitting flush on top of the plate while its bottom vertices are 3e-5 mm
    // from the plate's bottom vertices.
    for (label, z_shift, shoulder) in [("exact_flush", 0.0, false), ("shifted_3e5", 3e-5, false), ("flush_shoulder_3e5", 3e-5, true)] {
        let mut s = Session::default();
        make_slotted_plate(&mut s);
        let tenon_height = if shoulder { 10.0 - z_shift } else { 10.0 };
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": tenon_height, "corner": [0, 0, z_shift], "operation": "new", "body_name": "Tenon"}),
        );
        if shoulder {
            run(
                &mut s,
                "solid.box",
                json!({"length": 16, "width": 16, "height": 4, "corner": [-3, -3, 10.0], "operation": "join", "targets": ["Tenon"]}),
            );
        }
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "{label}: {r}");
        assert_eq!(r["overlaps"], json!([]), "{label}: {r}");
        let near = r["near"].as_array().cloned().unwrap_or_default();
        assert_eq!(near.len(), 1, "{label}: {r}");
        assert_eq!(f(&near[0]["distance_mm"]), 0.0, "{label}: {r}");
        assert_eq!(f(&r["nearest"]["Tenon"][0]["distance_mm"]), 0.0, "{label}: {r}");
    }

    // Genuine interference: tenon penetrating one slot wall by 0.2 mm (20 mm³) and 0.01 mm (1 mm³).
    for depth in [0.2, 0.01] {
        let mut s = Session::default();
        make_slotted_plate(&mut s);
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [-depth, 0, 3e-5], "operation": "new", "body_name": "Tenon"}),
        );
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "depth {depth}: {r}");
        let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
        assert_eq!(overlaps.len(), 1, "depth {depth}: {r}");
        let want = depth * 10.0 * (10.0 - 3e-5);
        assert!((f(&overlaps[0]["volume_mm3"]) - want).abs() < 1e-2 * want, "depth {depth}: {r}");
    }

    // Tiny penetration (3e-5 mm over a 50 × 10 mm wall = 0.015 mm³ >= min_volume) must never be
    // falsely cleared as flush contact.
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 10, "corner": [-15, -15, 0], "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 14, "corner": [0, 0, -2], "operation": "new", "body_name": "Cut"}));
        run(&mut s, "solid.combine", json!({"operation": "cut", "target": "Plate", "tools": ["Cut"]}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 50, "width": 50, "height": 10, "corner": [-3e-5, 0, 3e-5], "operation": "new", "body_name": "Tenon"}),
        );
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
        let unchecked = r["unchecked"].as_array().cloned().unwrap_or_default();
        assert!(!overlaps.is_empty() || !unchecked.is_empty(), "3e-5 penetration must not be cleared: {r}");
    }

    // Small-gap clearance: tenon shrunk inside the slot by 0.05 mm and 3e-5 mm all round.
    for gap in [0.05, 3e-5] {
        let mut s = Session::default();
        make_slotted_plate(&mut s);
        let size = 10.0 - 2.0 * gap;
        run(
            &mut s,
            "solid.box",
            json!({"length": size, "width": size, "height": 10, "corner": [gap, gap, 3e-5], "operation": "new", "body_name": "Tenon"}),
        );
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "gap {gap}: {r}");
        assert_eq!(r["overlaps"], json!([]), "gap {gap}: {r}");
        let near = r["near"].as_array().cloned().unwrap_or_default();
        assert_eq!(near.len(), 1, "gap {gap}: {r}");
        assert!((f(&near[0]["distance_mm"]) - gap).abs() < 1e-6, "gap {gap}: {r}");
    }
}

/// #22050: when an overlap check still fails and lands in `unchecked`, a computable non-boolean
/// minimum distance is reported on the `unchecked` entry while keeping the pair omitted from
/// `overlaps`, `near`, and `nearest` (#21554).
#[test]
fn unchecked_pair_carries_non_boolean_distance_while_staying_excluded_from_nearest() {
    use cad_values::Vec3;
    use solidcraft_geom::Aabb3;
    use solidcraft_kernel::BodyDistance;

    use super::{PairContext, PairResult, collect_pair_results};

    let bx = |x0: f64, x1: f64| Aabb3 { min: Vec3::new(x0, 0.0, 0.0), max: Vec3::new(x1, 10.0, 10.0) };
    let names = ["A", "B", "C", "D"];
    let subjects = [0, 1, 2, 3];
    let boxes = [bx(0.0, 10.0), bx(10.0, 20.0), bx(25.0, 35.0), bx(10.0, 20.0)];
    let allowed = |i: usize, j: usize| i != j;
    let ctx = PairContext { names: &names, subjects: &subjects, boxes: &boxes, allowed: &allowed, gap: 1.0, min_volume: 0.01, nearest: 2 };

    let close = [(0, 1), (0, 3)];
    let results = [
        Ok(PairResult {
            unchecked: Some("relate conflict".into()),
            distance: Some(BodyDistance {
                distance: 0.0,
                from: Vec3::new(10.0, 5.0, 5.0),
                to: Vec3::new(10.0, 5.0, 5.0),
                exact: true,
                unproved: 0.0,
            }),
            ..PairResult::default()
        }),
        Ok(PairResult {
            unchecked: Some("certified_vertex_gaps".into()),
            distance: Some(BodyDistance {
                distance: 0.25,
                from: Vec3::new(10.0, 5.0, 5.0),
                to: Vec3::new(10.25, 5.0, 5.0),
                exact: false,
                unproved: 0.0,
            }),
            ..PairResult::default()
        }),
    ];
    let mut unchecked = Vec::new();
    let summary = collect_pair_results(&ctx, &close, results, &mut unchecked, |pairs| {
        pairs.iter().map(|&(i, j)| Ok(Some(if (i.min(j), i.max(j)) == (0, 2) { 15.0 } else { 5.0 }))).collect()
    });

    assert!(summary.overlaps.is_empty());
    assert!(summary.near.is_empty());
    assert_eq!(unchecked.len(), 2);
    assert_eq!(unchecked[0].distance_mm, Some(0.0));
    assert_eq!(unchecked[0].exact, None);
    assert_eq!(unchecked[1].distance_mm, Some(0.25));
    assert_eq!(unchecked[1].exact, Some(false));
    let exact_json = serde_json::to_value(&unchecked[0]).unwrap();
    let mesh_json = serde_json::to_value(&unchecked[1]).unwrap();
    assert!(exact_json.get("exact").is_none(), "{exact_json}");
    assert_eq!(mesh_json.get("exact"), Some(&json!(false)), "{mesh_json}");
    let a_near: Vec<(&str, f64)> = summary.nearest["A"].iter().map(|n| (n.body.as_str(), n.distance_mm)).collect();
    assert_eq!(a_near, vec![("C", 15.0)]);
}

#[test]
fn memory_policy_scales_concurrency_chunks_and_refuses_below_headroom_floor() {
    use super::{
        DEFAULT_CHUNK_PAIRS, MAX_CLEARANCE_THREADS, MAX_SHAPE_CACHE_BYTES, MIN_HEADROOM_BYTES, MIN_SHAPE_CACHE_BYTES, check_memory_headroom,
        chunk_size_for_memory, clearance_worker_limit, shape_cache_budget,
    };

    const GB: u64 = 1 << 30;
    const MB: u64 = 1 << 20;

    // Unknown host memory uses normal bounded defaults (never unbounded `usize::MAX`).
    assert_eq!(clearance_worker_limit(1000, None), MAX_CLEARANCE_THREADS);
    assert_eq!(chunk_size_for_memory(None), DEFAULT_CHUNK_PAIRS);
    assert_eq!(shape_cache_budget(None), MAX_SHAPE_CACHE_BYTES);

    // Concurrency and chunk sizes step down smoothly as headroom tightens.
    assert_eq!(clearance_worker_limit(1000, Some(16 * GB)), MAX_CLEARANCE_THREADS);
    assert_eq!(clearance_worker_limit(1000, Some(6 * GB)), 4);
    assert_eq!(clearance_worker_limit(1000, Some(3 * GB)), 2);
    assert_eq!(clearance_worker_limit(1000, Some(GB)), 1);
    assert_eq!(clearance_worker_limit(0, Some(16 * GB)), 1);
    assert_eq!(clearance_worker_limit(3, Some(16 * GB)), 3);

    assert_eq!(chunk_size_for_memory(Some(16 * GB)), DEFAULT_CHUNK_PAIRS);
    assert_eq!(chunk_size_for_memory(Some(3 * GB)), 32);
    assert_eq!(chunk_size_for_memory(Some(GB)), 16);

    assert_eq!(shape_cache_budget(Some(16 * GB)), MAX_SHAPE_CACHE_BYTES);
    assert_eq!(shape_cache_budget(Some(512 * MB)), 64 << 20);
    assert_eq!(shape_cache_budget(Some(64 * MB)), MIN_SHAPE_CACHE_BYTES);

    // Above the headroom floor succeeds; below it returns a clear error instead of risking OOM abort.
    assert!(check_memory_headroom("inspect.clearance", None, 100, 100).is_ok());
    assert!(check_memory_headroom("inspect.clearance", Some(MIN_HEADROOM_BYTES), 100, 100).is_ok());
    let err = check_memory_headroom("inspect.clearance", Some(MIN_HEADROOM_BYTES - 1), 42, 200).unwrap_err().to_string();
    assert!(err.contains("not enough available memory") && err.contains("42 of 200 pairs remaining"), "{err}");
}

#[cfg(feature = "solidcore")]
/// Placed component occurrences checked by `inspect.clearance` share their definition's display
/// mesh (never caching deep-cloned moved meshes on each occurrence), keep lazy B-rep records
/// unmaterialized for bodies pruned before exact checks, and release transient SMLib/ops kernel
/// forms on completion while preserving forms that were already cached beforehand.
#[test]
fn placed_occurrences_share_definition_mesh_and_release_transient_kernel_forms() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    cube(&mut s, "Block", 10.0, [0.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    // Place multiple rigid occurrences of `Part`:
    // - Part:1 at origin (identity)
    // - Part:2 overlapping Part:1 by 1 mm³ at (9, 9, 9)
    // - Part:3 near Part:1 with 2 mm gap at (12, 0, 0)
    // - Part:4 far away at (500, 0, 0) so broad-phase AABB prunes it before exact geometry.
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [9.0, 9.0, 9.0]}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [12.0, 0.0, 0.0]}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [500.0, 0.0, 0.0]}));

    let world_before = s.world_state().unwrap();
    let names: Vec<String> = world_before.bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 4, "{names:?}");
    // Ensure a pre-existing kernel form on the first body is preserved across `inspect.clearance`.
    let prewarmed_name = names[0].clone();
    let _ = world_before.bodies[0].body.exact_bounds().unwrap();
    assert!(world_before.bodies[0].body.holds_kernel_form());
    for b in world_before.bodies.iter().skip(1) {
        assert!(!b.body.holds_kernel_form(), "{} started cold", b.name);
        assert!(b.cached_mesh().is_none(), "{} started without a moved mesh copy", b.name);
        assert!(b.body.has_pending_lazy_record(), "{} started with a lazy moved record", b.name);
    }

    let r = run(&mut s, "inspect.clearance", json!({"bodies": [names[0], names[3]], "against": [names[1], names[2]], "clearance": 6.0}));
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    assert!((f(&overlaps[0]["volume_mm3"]) - 1.0).abs() < 1e-6, "{r}");
    assert_eq!(near.len(), 1, "{r}");
    assert!((f(&near[0]["distance_mm"]) - 2.0).abs() < 1e-6, "{r}");
    assert_eq!(r["unchecked"], json!([]), "{r}");

    let world_after = s.world_state().unwrap();
    for b in &world_after.bodies {
        if b.name == prewarmed_name {
            assert!(b.body.holds_kernel_form(), "pre-existing kernel form on {} must be preserved", b.name);
        } else {
            assert!(!b.body.holds_kernel_form(), "transient kernel form on {} must be released", b.name);
            assert!(b.cached_mesh().is_none(), "placed occurrence {} must not cache a moved display mesh copy", b.name);
        }
    }
    // The far-away occurrence at x = 500 was pruned before exact geometry and kept its lazy record.
    let far = world_after.bodies.iter().find(|b| b.name == names[3]).unwrap();
    assert!(far.body.has_pending_lazy_record(), "pruned occurrence must keep its lazy record unmaterialized");
}

/// Multi-chunk `inspect.clearance` (more than `DEFAULT_CHUNK_PAIRS` close pairs) produces exact
/// overlaps, near gaps, and nearest neighbours across chunk boundaries, and releases transient
/// kernel forms once done.
#[test]
fn chunked_clearance_across_many_close_pairs_matches_exact_results() {
    let mut s = Session::default();
    // Two rows of 9 cubes each (9 × 9 = 81 cross-pairs, > DEFAULT_CHUNK_PAIRS = 64) packed within
    // a 6 mm clearance window so all 81 pairs survive broad-phase pruning and span multiple chunks.
    let mut moving = Vec::new();
    let mut fixed = Vec::new();
    for i in 0..9usize {
        let m_name = format!("M{i}");
        let f_name = format!("F{i}");
        let y = (i as f64) * 1.5;
        cube(&mut s, &m_name, 1.0, [0.0, y, 0.0]);
        // F0 overlaps M0 by 0.2 × 1 × 1 = 0.2 mm³; F1..F8 sit 1.0 mm away along X from M1..M8.
        let x = if i == 0 { 0.8 } else { 2.0 };
        cube(&mut s, &f_name, 1.0, [x, y, 0.0]);
        moving.push(m_name);
        fixed.push(f_name);
    }

    // Large clearance (20 mm) makes all 81 moving×fixed pairs pass AABB pruning (> 64 chunk size).
    let r = run(&mut s, "inspect.clearance", json!({"bodies": moving, "against": fixed, "clearance": 20.0, "nearest": 1}));
    assert_eq!(r["pairs_checked"], 81, "{r}");
    assert_eq!(r["unchecked"], json!([]), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    assert_eq!(pair(&overlaps[0]), ["F0", "M0"]);
    assert!((f(&overlaps[0]["volume_mm3"]) - 0.2).abs() < 1e-6, "{r}");
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 80, "all 80 non-overlapping pairs are within 20 mm: {r}");
    // M1's nearest fixed neighbour is F0 (X overlaps [0.8, 1.0], Y gap = 0.5 mm);
    // M2's nearest fixed neighbour is F2 at exactly 1.0 mm along X.
    assert_eq!(r["nearest"]["M1"][0]["body"], "F0", "{r}");
    assert!((f(&r["nearest"]["M1"][0]["distance_mm"]) - 0.5).abs() < 1e-6, "{r}");
    assert_eq!(r["nearest"]["M2"][0]["body"], "F2", "{r}");
    assert!((f(&r["nearest"]["M2"][0]["distance_mm"]) - 1.0).abs() < 1e-6, "{r}");
}

#[cfg(feature = "solidcore")]
/// Under severe host memory pressure, `inspect.clearance` returns a structured error instead of
/// proceeding into an allocation abort, leaving the session intact for subsequent calls.
#[test]
fn low_host_memory_returns_error_and_preserves_session() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [11.0, 0.0, 0.0]);

    let low = solidcraft_kernel::with_available_memory_for_test(Some(64 << 20), || s.execute("inspect.clearance", &json!({"clearance": 2.0})));
    let err = low.unwrap_err().to_string();
    assert!(err.contains("not enough available memory"), "{err}");

    // Once memory headroom recovers, the session and design are intact and the same call succeeds.
    let ok =
        solidcraft_kernel::with_available_memory_for_test(Some(16u64 << 30), || s.execute("inspect.clearance", &json!({"clearance": 2.0}))).unwrap();
    let near = ok["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 1, "{ok}");
    assert!((f(&near[0]["distance_mm"]) - 1.0).abs() < 1e-6, "{ok}");
}

/// Algebraic `count_allowed_pairs` matches the brute-force `O(N^2)` loop identically across
/// `SkipWithin`, `against` (disjoint and overlapping with `subjects`), nested/root/same-path
/// component envelopes, and overlapping exclusions where both `skip` and `envelopes` exclude a pair.
#[test]
fn algebraic_allowed_pair_count_matches_brute_force() {
    use super::{SkipWithin, count_allowed_pairs};

    let brute_force = |n: usize,
                       in_subjects: &[bool],
                       in_against: &[bool],
                       has_against: bool,
                       path_by_body: &[&[u64]],
                       is_envelope: &[bool],
                       skip: SkipWithin|
     -> usize {
        let flag = |v: &[bool], i: usize| v.get(i).copied().unwrap_or(false);
        let path_of = |i: usize| path_by_body.get(i).copied().unwrap_or(&[]);
        let env_of = |i: usize| is_envelope.get(i).copied().unwrap_or(false);
        let allowed = |i: usize, j: usize| -> bool {
            if i == j {
                return false;
            }
            let paired = if !has_against {
                flag(in_subjects, i) && flag(in_subjects, j)
            } else {
                (flag(in_subjects, i) && flag(in_against, j)) || (flag(in_subjects, j) && flag(in_against, i))
            };
            if !paired {
                return false;
            }
            let (a, b) = (path_of(i), path_of(j));
            let encloses = (env_of(i) && b.starts_with(a)) || (env_of(j) && a.starts_with(b));
            if encloses {
                return false;
            }
            match skip {
                SkipWithin::Nothing => true,
                SkipWithin::Occurrence => a.is_empty() || a != b,
                SkipWithin::Component => a.is_empty() || a.first() != b.first(),
            }
        };
        let mut total = 0usize;
        for i in 0..n {
            for j in i + 1..n {
                if allowed(i, j) {
                    total += 1;
                }
            }
        }
        total
    };

    // Rich fixture exercising root, shallow, deep, same-path, nested, and inactive envelopes plus
    // overlapping subject/against roles.
    let paths: Vec<&[u64]> = vec![
        &[],        // 0: root envelope (both)
        &[],        // 1: root body (subject)
        &[],        // 2: root body (against)
        &[1],       // 3: comp 1 envelope A (against)
        &[1],       // 4: comp 1 envelope B (both) — same path as 3 & 5
        &[1],       // 5: comp 1 body (subject)
        &[1, 2],    // 6: nested envelope under comp 1 (subject)
        &[1, 2],    // 7: nested body under comp 1 (against)
        &[1, 2, 3], // 8: deep body enclosed by 0, 3, 4, 6 (both)
        &[2],       // 9: comp 2 body (subject)
        &[2, 5],    // 10: comp 2 child body (against)
        &[1],       // 11: inactive envelope (neither subject nor against)
    ];
    let in_subjects = [true, true, false, false, true, true, true, false, true, true, false, false];
    let in_against = [true, false, true, true, true, false, false, true, true, false, true, false];
    let is_env_all = [true, false, false, true, true, false, true, false, false, false, false, true];
    let no_env: &[bool] = &[];

    for skip in [SkipWithin::Nothing, SkipWithin::Occurrence, SkipWithin::Component] {
        for has_against in [false, true] {
            for is_env in [&is_env_all[..], no_env] {
                let got = count_allowed_pairs(paths.len(), &in_subjects, &in_against, has_against, &paths, is_env, skip);
                let want = brute_force(paths.len(), &in_subjects, &in_against, has_against, &paths, is_env, skip);
                assert_eq!(got, want, "has_against={has_against}, envs={}", !is_env.is_empty());
            }
        }
    }

    // Degenerate sizes (0 and 1 bodies) and deterministic pseudo-random stress sweep.
    for n in [0usize, 1] {
        let s = vec![true; n];
        let a = vec![true; n];
        let p: Vec<&[u64]> = vec![&[]; n];
        let e = vec![false; n];
        for skip in [SkipWithin::Nothing, SkipWithin::Occurrence, SkipWithin::Component] {
            for has_against in [false, true] {
                assert_eq!(count_allowed_pairs(n, &s, &a, has_against, &p, &e, skip), 0);
            }
        }
    }

    let palette: [&[u64]; 8] = [&[], &[1], &[2], &[1, 10], &[1, 11], &[1, 10, 20], &[2, 30], &[3]];
    let mut seed: u64 = 0x5EED_CAFE_1234_5678;
    let mut next_u64 = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        seed
    };
    for case in 0..100 {
        let n = (next_u64() % 16) as usize + 1;
        let has_against = (next_u64() & 1) == 1;
        let skip = match next_u64() % 3 {
            0 => SkipWithin::Nothing,
            1 => SkipWithin::Occurrence,
            _ => SkipWithin::Component,
        };
        let mut s = Vec::with_capacity(n);
        let mut a = Vec::with_capacity(n);
        let mut p = Vec::with_capacity(n);
        let mut e = Vec::with_capacity(n);
        let allow_env = (next_u64() & 3) != 0;
        for _ in 0..n {
            let r = next_u64();
            s.push((r & 1) != 0);
            a.push((r & 2) != 0);
            p.push(palette[((r >> 2) % palette.len() as u64) as usize]);
            e.push(allow_env && ((r >> 6) & 3) == 0);
        }
        let got = count_allowed_pairs(n, &s, &a, has_against, &p, &e, skip);
        let want = brute_force(n, &s, &a, has_against, &p, &e, skip);
        assert_eq!(got, want, "case {case} failed (n={n}, has_against={has_against})");
    }
}

/// `nearest_lists` deduplicates shared candidate pairs across subjects in `O(1)` via `todo_set`
/// so each pair is sent to `measure` at most once per round.
#[test]
fn nearest_lists_deduplicates_shared_candidates_in_each_round() {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};

    use cad_values::Vec3;
    use solidcraft_geom::Aabb3;

    use super::nearest_lists;

    let bx = |x: f64| Aabb3 { min: Vec3::new(x, 0.0, 0.0), max: Vec3::new(x + 1.0, 1.0, 1.0) };
    let boxes = [bx(0.0), bx(2.0), bx(5.0), bx(9.0)];
    let subjects = [0, 1, 2, 3];
    let allowed = |i: usize, j: usize| i != j;
    let mut known = HashMap::new();
    let batches = RefCell::new(Vec::<Vec<(usize, usize)>>::new());

    let lists = nearest_lists(&subjects, boxes.len(), 2, &boxes, &allowed, &mut known, |pairs| {
        batches.borrow_mut().push(pairs.to_vec());
        let unique: HashSet<(usize, usize)> = pairs.iter().copied().collect();
        assert_eq!(unique.len(), pairs.len(), "duplicate pairs in round: {pairs:?}");
        pairs.iter().map(|&(i, j)| Ok(Some(solidcraft_geom::mesh_distance::box_gap(&boxes[i], &boxes[j])))).collect()
    });

    assert!(!batches.borrow().is_empty());
    assert_eq!(lists[&0], vec![(1, 1.0), (2, 4.0)]);
    assert_eq!(lists[&1], vec![(0, 1.0), (2, 2.0)]);
    assert_eq!(lists[&2], vec![(1, 2.0), (3, 3.0)]);
    assert_eq!(lists[&3], vec![(2, 3.0), (1, 6.0)]);
}

/// Four identical countersunk nuts (Ø7 shank, 90° countersunk head Ø10×1.5, total length 13.5 mm)
/// seated flush (0 mm contact, zero overlap) in countersunk bores of two mirrored side rails placed
/// at 0° and 180° Z rotations far from the origin (`x = ±800 mm`). All four mirror-identical pairs
/// must resolve symmetrically to `near` at 0.0 mm with `unchecked_count == 0`, while a nut seated
/// 0.2 mm too deep must report its exact interference volume (~7.39 mm³).
#[test]
fn mirrored_countersunk_nuts_in_rails_are_contact_and_penetration_is_overlap() {
    let dir = std::env::temp_dir().join(format!("solidcraft-clearance-mirrored-nuts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rail_path = dir.join("rail.sc");
    let nuts_path = dir.join("nuts.sc");

    let hole_ys = [2.5_f64, -32.5_f64];
    let hole_z = -43.5_f64;

    // Rail side wall at x = 800..806 with two through 90° countersunk bores (Ø7 shank, Ø10×1.5 head).
    let mut rail = Session::default();
    run(&mut rail, "solid.box", json!({"length": 6, "width": 120, "height": 80, "corner": [800, -60, -80], "operation": "new", "body_name": "Rail"}));
    for cy in hole_ys {
        run(
            &mut rail,
            "solid.hole",
            json!({
                "position": [806, cy, hole_z],
                "direction": [-1, 0, 0],
                "diameter": 7,
                "type": "countersink",
                "cs_diameter": 10,
                "cs_angle": 90,
                "targets": ["Rail"],
            }),
        );
    }
    run(&mut rail, "file.save", json!({"path": rail_path.to_string_lossy()}));

    // Pair of identical flush countersunk nuts (90° Ø10×1.5 head + Ø7×12 shank, length 13.5 mm).
    let mut nuts = Session::default();
    for (idx, cy) in hole_ys.iter().enumerate() {
        let name = format!("Nut{}", idx + 1);
        run(
            &mut nuts,
            "solid.cone",
            json!({"base": [806, cy, hole_z], "axis": [-1, 0, 0], "radius": 5.0, "top_radius": 3.5, "height": 1.5, "operation": "new", "body_name": name}),
        );
        run(
            &mut nuts,
            "solid.cylinder",
            json!({"base": [804.5, cy, hole_z], "axis": [-1, 0, 0], "radius": 3.5, "height": 12.0, "operation": "join", "targets": [name]}),
        );
    }
    run(&mut nuts, "file.save", json!({"path": nuts_path.to_string_lossy()}));

    // Place both sides in exact 0° and 180° Z symmetry at x = ±800..±806 mm.
    let identity = json!([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]);
    let rot_z_180 = json!([-1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 1, 0]);
    let mut asm = Session::default();
    let rail_pos = run(&mut asm, "component.insert_design", json!({"path": rail_path.to_string_lossy(), "name": "RailPos", "matrix": identity}));
    let rail_neg = run(&mut asm, "component.insert_design", json!({"path": rail_path.to_string_lossy(), "name": "RailNeg", "matrix": rot_z_180}));
    let nuts_pos = run(&mut asm, "component.insert_design", json!({"path": nuts_path.to_string_lossy(), "name": "NutsPos", "matrix": identity}));
    let nuts_neg = run(&mut asm, "component.insert_design", json!({"path": nuts_path.to_string_lossy(), "name": "NutsNeg", "matrix": rot_z_180}));
    let rebuilt = run(&mut asm, "timeline.compute_all", json!({}));
    assert_eq!(rebuilt["errors"], 0, "{rebuilt}");

    let mut rail_bodies: Vec<String> = Vec::new();
    for ins in [&rail_pos, &rail_neg] {
        rail_bodies.extend(ins["bodies"].as_array().unwrap().iter().filter_map(|v| v.as_str().map(String::from)));
    }
    let mut nut_bodies: Vec<String> = Vec::new();
    for ins in [&nuts_pos, &nuts_neg] {
        nut_bodies.extend(ins["bodies"].as_array().unwrap().iter().filter_map(|v| v.as_str().map(String::from)));
    }
    assert_eq!((rail_bodies.len(), nut_bodies.len()), (2, 4));

    let r = run(&mut asm, "inspect.clearance", json!({"bodies": nut_bodies, "against": rail_bodies, "clearance": 0.5, "min_volume": 0.001}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    assert_eq!(r["unchecked_count"], 0, "{r}");
    assert_eq!(r["overlaps"], json!([]), "{r}");
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 4, "all 4 mirror-identical nut/rail contact pairs must be near at 0 mm: {r}");
    for entry in &near {
        assert_eq!(f(&entry["distance_mm"]), 0.0, "{entry}");
        assert!(entry.get("exact").is_none(), "distance must be exact on analytic cone/cylinder faces: {entry}");
    }

    let inter = run(&mut asm, "inspect.interference", json!({}));
    assert_eq!(inter["count"], 0, "{inter}");
    assert_eq!(inter["unchecked"], json!([]), "{inter}");

    // Soundness check: a nut seated 0.2 mm too deep penetrates the countersink wall (~7.391 mm³)
    // and must be reported as an overlap, never cleared as contact.
    let mut deep = Session::default();
    run(&mut deep, "solid.box", json!({"length": 6, "width": 120, "height": 80, "corner": [800, -60, -80], "operation": "new", "body_name": "Rail"}));
    run(
        &mut deep,
        "solid.hole",
        json!({
            "position": [806, hole_ys[0], hole_z],
            "direction": [-1, 0, 0],
            "diameter": 7,
            "type": "countersink",
            "cs_diameter": 10,
            "cs_angle": 90,
            "targets": ["Rail"],
        }),
    );
    run(
        &mut deep,
        "solid.cone",
        json!({"base": [805.8, hole_ys[0], hole_z], "axis": [-1, 0, 0], "radius": 5.0, "top_radius": 3.5, "height": 1.5, "operation": "new", "body_name": "Bushing"}),
    );
    run(
        &mut deep,
        "solid.cylinder",
        json!({"base": [804.3, hole_ys[0], hole_z], "axis": [-1, 0, 0], "radius": 3.5, "height": 12.0, "operation": "join", "targets": ["Bushing"]}),
    );
    let r = run(&mut deep, "inspect.clearance", json!({"bodies": ["Bushing"], "against": ["Rail"], "clearance": 0.5, "min_volume": 0.001}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    assert_eq!(r["unchecked_count"], 0, "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    let want_vol = 7.391_120_316;
    let got_vol = f(&overlaps[0]["volume_mm3"]);
    assert!((got_vol - want_vol).abs() < 0.05 * want_vol, "got {got_vol} vs expected {want_vol}: {r}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `retry_reframed_intersect` recovers both empty flush contact and world-mapped overlap volumes
/// in recentered and rotated SO(3) local frames, respects cancellation, and `inspect.clearance`
/// surfaces `unchecked_count` matching `unchecked.len()`.
#[test]
fn reframed_intersect_recovers_empty_and_overlap_and_tracks_unchecked_count() {
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;

    use super::{ReframedIntersect, retry_reframed_intersect};

    // Far from origin: exercises translation recentering for both flush contact (Empty) and overlap.
    let far_a = solidcraft_kernel::box_solid(Vec3::new(800.0, -40.0, -40.0), Vec3::new(810.0, -30.0, -30.0)).unwrap();
    let far_flush = solidcraft_kernel::box_solid(Vec3::new(810.0, -40.0, -40.0), Vec3::new(820.0, -30.0, -30.0)).unwrap();
    let far_overlap = solidcraft_kernel::box_solid(Vec3::new(808.0, -40.0, -40.0), Vec3::new(818.0, -30.0, -30.0)).unwrap();

    assert!(matches!(retry_reframed_intersect(&far_a, &far_flush, Vec3::new(810.0, -35.0, -35.0), &|| false), ReframedIntersect::Empty));
    match retry_reframed_intersect(&far_a, &far_overlap, Vec3::new(809.0, -35.0, -35.0), &|| false) {
        ReframedIntersect::Overlap(m) => {
            assert!((m.volume - 200.0).abs() < 1e-6, "{m:?}");
            assert!((m.centroid - Vec3::new(809.0, -35.0, -35.0)).len() < 1e-6, "{m:?}");
            assert!((m.bbox.min - Vec3::new(808.0, -40.0, -40.0)).len() < 1e-6, "{m:?}");
            assert!((m.bbox.max - Vec3::new(810.0, -30.0, -30.0)).len() < 1e-6, "{m:?}");
        }
        other => panic!("expected far-from-origin overlap, got {other:?}"),
    }
    assert!(matches!(retry_reframed_intersect(&far_a, &far_overlap, Vec3::new(809.0, -35.0, -35.0), &|| true), ReframedIntersect::Cancelled));

    // Near origin (`at = ZERO`): exercises SO(3) rotation + inverse rotation back to world space.
    let near_a = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let near_flush = solidcraft_kernel::box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 10.0)).unwrap();
    let near_overlap = solidcraft_kernel::box_solid(Vec3::new(8.0, 0.0, 0.0), Vec3::new(18.0, 10.0, 10.0)).unwrap();

    assert!(matches!(retry_reframed_intersect(&near_a, &near_flush, Vec3::ZERO, &|| false), ReframedIntersect::Empty));
    match retry_reframed_intersect(&near_a, &near_overlap, Vec3::ZERO, &|| false) {
        ReframedIntersect::Overlap(m) => {
            assert!((m.volume - 200.0).abs() < 1e-6, "{m:?}");
            assert!((m.centroid - Vec3::new(9.0, 5.0, 5.0)).len() < 1e-6, "{m:?}");
            assert!((m.bbox.min - Vec3::new(8.0, 0.0, 0.0)).len() < 1e-6, "{m:?}");
            assert!((m.bbox.max - Vec3::new(10.0, 10.0, 10.0)).len() < 1e-6, "{m:?}");
        }
        other => panic!("expected rotated near-origin overlap, got {other:?}"),
    }

    // `unchecked_count` tracks `unchecked.len()` at the top level of the `inspect.clearance` reply.
    let mut s = Session::default();
    let meshes = insert_two_mesh_cubes(&mut s, "unchecked-count");
    assert_eq!(meshes.len(), 2);
    let r = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    assert_eq!(r["unchecked_count"], 2, "{r}");
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(2), "{r}");
}

/// A Ø12 x 2 disk nested two sub-assembly levels deep, seated inside a Ø12.4 x 4.2 pocket of a
/// housing (0.2 mm radial clearance, bottom at z = 3.0 above pocket floor z = 0.8, top coplanar
/// with the housing top at z = 5.0) far from the origin at (688.2, 656.8), must report zero
/// overlaps and exact 0.2 mm clearance against both an identity instance and a 180°-rotated
/// instance of the housing — while a genuinely embedded disk inside a solid block reports its
/// full volume (π * 6² * 2 mm³).
#[test]
fn nested_disk_in_pocket_far_from_origin_has_no_overlap_at_identity_or_180_deg() {
    let dir = std::env::temp_dir().join(format!("solidcraft-clearance-pocket-disk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let housing_path = dir.join("housing.sc");
    let disk_path = dir.join("disk.sc");
    let inner_sa_path = dir.join("inner_subasm.sc");
    let outer_sa_path = dir.join("outer_subasm.sc");

    let (cx, cy) = (688.2, 656.8);

    // 1. Save Housing part: 450 x 50 x 5 block with Ø12.4 x 4.2 pocket at (cx, cy), z = 0.8..5.0.
    {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"length": 450, "width": 50, "height": 5, "corner": [cx - 25.0, cy - 25.0, 0.0], "operation": "new", "body_name": "Housing"}),
        );
        run(&mut s, "solid.cylinder", json!({"radius": 6.2, "height": 5.2, "base": [cx, cy, 0.8], "operation": "cut", "targets": ["Housing"]}));
        run(&mut s, "file.save", json!({"path": housing_path.to_string_lossy()}));
    }

    // 2. Save Disk part: Ø12 x 2 at origin, rotated so its seam lies on the lower half.
    {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 6.0, "height": 2.0, "base": [0, 0, 0], "operation": "new", "body_name": "Disk"}));
        run(&mut s, "solid.move", json!({"bodies": ["Disk"], "axis": [0, 0, 1], "angle": "180 deg"}));
        run(&mut s, "file.save", json!({"path": disk_path.to_string_lossy()}));
    }

    // 3. Build 2-level nested sub-assembly: OuterSubAsm -> InnerSubAsm -> two Disk instances
    //    (one seated at (cx, cy, 3.0) for the identity housing, one at (-cx, -cy, 3.0) for the
    //    180°-rotated housing).
    {
        let mut inner = Session::default();
        run(&mut inner, "component.insert_design", json!({"path": disk_path.to_string_lossy(), "name": "DiskPos", "translate": [cx, cy, 3.0]}));
        run(&mut inner, "component.insert_design", json!({"path": disk_path.to_string_lossy(), "name": "DiskNeg", "translate": [-cx, -cy, 3.0]}));
        run(&mut inner, "file.save", json!({"path": inner_sa_path.to_string_lossy()}));
    }
    {
        let mut outer = Session::default();
        run(&mut outer, "component.insert_design", json!({"path": inner_sa_path.to_string_lossy(), "name": "InnerSubAsm"}));
        run(&mut outer, "file.save", json!({"path": outer_sa_path.to_string_lossy()}));
    }

    // 4. Assemble OuterSubAsm at identity + Housing twice (identity and rotated 180° about Z).
    let mut asm = Session::default();
    let sa_ins = run(&mut asm, "component.insert_design", json!({"path": outer_sa_path.to_string_lossy(), "name": "OuterSubAsm"}));
    let h_id_ins = run(&mut asm, "component.insert_design", json!({"path": housing_path.to_string_lossy(), "name": "HousingId"}));
    let rot180 = json!([-1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 1, 0]);
    let h_rot_ins = run(&mut asm, "component.insert_design", json!({"path": housing_path.to_string_lossy(), "name": "HousingRot", "matrix": rot180}));
    let sa_bodies: Vec<String> = sa_ins["bodies"].as_array().unwrap().iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let housing_bodies = vec![h_id_ins["bodies"][0].as_str().unwrap().to_string(), h_rot_ins["bodies"][0].as_str().unwrap().to_string()];
    assert_eq!(sa_bodies.len(), 2, "{sa_ins}");
    let rebuilt = run(&mut asm, "timeline.compute_all", json!({}));
    assert_eq!(rebuilt["errors"], 0, "{rebuilt}");

    let r = run(&mut asm, "inspect.clearance", json!({"bodies": sa_bodies, "against": housing_bodies, "clearance": 1.0, "min_volume": 0.001}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    assert_eq!(r["overlaps"], json!([]), "pocket-seated disks must not report false whole-body overlap: {r}");
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 2, "both identity and 180°-rotated housings should report 0.2 mm radial clearance: {r}");
    for entry in &near {
        assert!((f(&entry["distance_mm"]) - 0.2).abs() < 1e-4, "expected 0.2 mm radial clearance: {r}");
    }

    // 5. Contrast: a Ø12 x 2 disk truly embedded in a solid block (no pocket) reports its full
    //    volume π * 6² * 2.
    let mut embedded = Session::default();
    run(
        &mut embedded,
        "solid.box",
        json!({"length": 60, "width": 60, "height": 5, "corner": [cx - 30.0, cy - 30.0, 0.0], "operation": "new", "body_name": "SolidBlock"}),
    );
    run(
        &mut embedded,
        "solid.cylinder",
        json!({"radius": 6.0, "height": 2.0, "base": [cx, cy, 3.0], "operation": "new", "body_name": "EmbeddedDisk"}),
    );
    let r = run(&mut embedded, "inspect.clearance", json!({"clearance": 1.0, "min_volume": 0.001}));
    assert_eq!(r["unchecked"], json!([]), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    let want_vol = std::f64::consts::PI * 36.0 * 2.0;
    assert!((f(&overlaps[0]["volume_mm3"]) - want_vol).abs() < 1e-2, "expected full disk volume {want_vol}: {r}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// An 18 mm tenon seated flush inside a matching 18 mm square window of a plate that also has
/// circular bolt holes is verified cleanly as 0 mm contact (not `unchecked`), reports ~0.08 mm
/// when given a 0.08 mm clearance gap, and still reports a genuine 0.05 mm penetration as an
/// overlap (zero false negatives).
#[test]
fn tenon_in_window_with_bolt_holes_flush_gap_and_penetration() {
    let make_plate = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 100, "width": 100, "height": 12, "corner": [-40, -40, 0], "body_name": "Plate"}));
        run(s, "solid.box", json!({"length": 18, "width": 18, "height": 16, "corner": [0, 0, -2], "operation": "new", "body_name": "WindowCut"}));
        run(s, "solid.combine", json!({"operation": "cut", "target": "Plate", "tools": ["WindowCut"]}));
        run(s, "solid.cylinder", json!({"radius": 3, "height": 16, "base": [-20, 9, -2], "operation": "cut", "targets": ["Plate"]}));
        run(s, "solid.cylinder", json!({"radius": 3, "height": 16, "base": [38, 9, -2], "operation": "cut", "targets": ["Plate"]}));
    };

    // 1. Flush contact (exact flush and 3e-5 mm axial shift): verified as 0 mm contact, not unchecked.
    for (label, z_shift) in [("exact_flush", 0.0), ("shifted_3e5", 3e-5)] {
        let mut s = Session::default();
        make_plate(&mut s);
        run(
            &mut s,
            "solid.box",
            json!({"length": 18, "width": 18, "height": 12, "corner": [0, 0, z_shift], "operation": "new", "body_name": "Tenon"}),
        );
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "{label}: {r}");
        assert_eq!(r["overlaps"], json!([]), "{label}: {r}");
        let near = r["near"].as_array().cloned().unwrap_or_default();
        assert_eq!(near.len(), 1, "{label}: {r}");
        assert_eq!(f(&near[0]["distance_mm"]), 0.0, "{label}: {r}");
        assert_eq!(f(&r["nearest"]["Tenon"][0]["distance_mm"]), 0.0, "{label}: {r}");

        let inter = run(&mut s, "inspect.interference", json!({}));
        assert_eq!(inter["count"], 0, "{label}: {inter}");
        assert_eq!(inter["unchecked"], json!([]), "{label}: {inter}");
    }

    // 2. Small 0.08 mm clearance gap all round: verified cleanly with distance_mm ≈ 0.08.
    {
        let mut s = Session::default();
        make_plate(&mut s);
        let gap = 0.08;
        let size = 18.0 - 2.0 * gap;
        run(
            &mut s,
            "solid.box",
            json!({"length": size, "width": size, "height": 12, "corner": [gap, gap, 0], "operation": "new", "body_name": "Tenon"}),
        );
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "{r}");
        assert_eq!(r["overlaps"], json!([]), "{r}");
        let near = r["near"].as_array().cloned().unwrap_or_default();
        assert_eq!(near.len(), 1, "{r}");
        assert!((f(&near[0]["distance_mm"]) - gap).abs() < 1e-6, "{r}");
        assert!((f(&r["nearest"]["Tenon"][0]["distance_mm"]) - gap).abs() < 1e-6, "{r}");
    }

    // 3. Genuine 0.05 mm penetration into one window wall: still detected as overlap.
    {
        let mut s = Session::default();
        make_plate(&mut s);
        let depth = 0.05;
        run(
            &mut s,
            "solid.box",
            json!({"length": 18, "width": 18, "height": 12, "corner": [-depth, 0, 3e-5], "operation": "new", "body_name": "Tenon"}),
        );
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "{r}");
        let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
        assert_eq!(overlaps.len(), 1, "{r}");
        let want = depth * 18.0 * (12.0 - 3e-5);
        assert!((f(&overlaps[0]["volume_mm3"]) - want).abs() < 1e-2 * want, "{r}");
    }
}

/// A shim/spacer rotated 180 degrees sitting flush against two side plates (with through bores)
/// and a dowel pin seated flush inside the matching bore: every pair is verified as 0 mm contact
/// (not `unchecked`), while a 0.05 mm penetration of either the spacer or the dowel pin is still
/// reported as an overlap.
#[test]
fn rotated_spacer_flush_against_side_plates_and_dowel_pin() {
    let build_assembly = |s: &mut Session, spacer_pen: f64, pin_pen: f64| {
        // Side plate A: z in [0, 10], with a Ø6 dowel bore at (0, 0) and a Ø4 hole at (12, 0).
        run(s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "SideA"}));
        run(s, "solid.cylinder", json!({"radius": 3, "height": 14, "base": [0, 0, -2], "operation": "cut", "targets": ["SideA"]}));
        run(s, "solid.cylinder", json!({"radius": 2, "height": 14, "base": [12, 0, -2], "operation": "cut", "targets": ["SideA"]}));

        // Spacer: z in [10 - spacer_pen, 16 - spacer_pen], rotated 180° around Z, with matching Ø6 bore.
        run(
            s,
            "solid.box",
            json!({"length": 40, "width": 40, "height": 6, "corner": [-20, -20, 10.0 - spacer_pen], "operation": "new", "body_name": "Spacer"}),
        );
        run(s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [0, 0, 8.0 - spacer_pen], "operation": "cut", "targets": ["Spacer"]}));
        run(s, "solid.move", json!({"bodies": ["Spacer"], "axis": [0, 0, 1], "angle": "180 deg"}));

        // Side plate B: z in [16, 26], flush with the opposite side of the spacer, with matching Ø6 bore.
        run(s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 16], "operation": "new", "body_name": "SideB"}));
        run(s, "solid.cylinder", json!({"radius": 3, "height": 14, "base": [0, 0, 14], "operation": "cut", "targets": ["SideB"]}));

        // Dowel pin: Ø6 (or Ø6 + 2*pin_pen) passing through all three bores.
        run(s, "solid.cylinder", json!({"radius": 3.0 + pin_pen, "height": 30, "base": [0, 0, -2], "operation": "new", "body_name": "Dowel"}));
    };

    // 1. All flush contact: zero overlaps, zero unchecked, all touching pairs at 0.0 mm.
    {
        let mut s = Session::default();
        build_assembly(&mut s, 0.0, 0.0);
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 1, "nearest": 1}));
        assert_eq!(r["unchecked"], json!([]), "{r}");
        assert_eq!(r["overlaps"], json!([]), "{r}");
        let near = r["near"].as_array().cloned().unwrap_or_default();
        let pairs: Vec<[String; 2]> = near.iter().map(pair).collect();
        for expected in [
            ["SideA".to_string(), "Spacer".to_string()],
            ["SideB".to_string(), "Spacer".to_string()],
            ["Dowel".to_string(), "SideA".to_string()],
            ["Dowel".to_string(), "Spacer".to_string()],
            ["Dowel".to_string(), "SideB".to_string()],
        ] {
            assert!(pairs.contains(&expected), "missing flush contact {expected:?}: {r}");
        }
        assert!(near.iter().all(|n| f(&n["distance_mm"]) == 0.0), "{r}");
    }

    // 2. Genuine 0.05 mm spacer penetration into SideA: detected as overlap.
    {
        let mut s = Session::default();
        build_assembly(&mut s, 0.05, 0.0);
        let r = run(&mut s, "inspect.clearance", json!({"bodies": ["Spacer"], "against": ["SideA"], "clearance": 1}));
        assert_eq!(r["unchecked"], json!([]), "{r}");
        let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
        assert_eq!(overlaps.len(), 1, "{r}");
        assert!(f(&overlaps[0]["volume_mm3"]) > 50.0, "{r}");
    }

    // 3. Genuine 0.05 mm radial penetration of Dowel into Spacer bore: detected as overlap.
    {
        let mut s = Session::default();
        build_assembly(&mut s, 0.0, 0.05);
        let r = run(&mut s, "inspect.clearance", json!({"bodies": ["Dowel"], "against": ["Spacer"], "clearance": 1}));
        assert_eq!(r["unchecked"], json!([]), "{r}");
        let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
        assert_eq!(overlaps.len(), 1, "{r}");
        let want = std::f64::consts::PI * (3.05_f64.det_powi(2) - 3.0_f64.det_powi(2)) * 6.0;
        assert!((f(&overlaps[0]["volume_mm3"]) - want).abs() < 0.02 * want, "want {want}: {r}");
    }
}

/// #24073: `pairs` checks exactly the listed pairs: A and B overlap by 1 mm³, so do B and C, A and
/// C are apart. Each unordered pair counts once, and the reply says how many were tested and how
/// long it took.
#[test]
fn pairs_checks_exactly_the_listed_pairs() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [9.0, 9.0, 9.0]);
    cube(&mut s, "C", 10.0, [18.0, 18.0, 18.0]);
    let all = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(all["overlaps"].as_array().map(Vec::len), Some(2), "{all}");
    assert_eq!(all["pairs_tested"], all["pairs_checked"], "{all}");
    assert!(f(&all["elapsed_ms"]) >= 0.0 && f(&all["ms"]) >= 0.0, "{all}");

    let one = run(&mut s, "inspect.clearance", json!({"pairs": [["A", "B"]]}));
    let overlaps = one["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{one}");
    assert_eq!(pair(&overlaps[0]), ["A", "B"]);
    assert_eq!((one["pairs_tested"].as_u64(), one["pairs_checked"].as_u64(), one["bodies"].as_u64()), (Some(1), Some(1), Some(2)), "{one}");
    assert!(f(&one["elapsed_ms"]) >= 0.0, "{one}");

    // Not the product of the bodies: A with C is the only pair, and their boxes are apart.
    let apart = run(&mut s, "inspect.clearance", json!({"pairs": [["C", "A"]]}));
    assert_eq!(apart["overlaps"].as_array().map(Vec::len), Some(0), "{apart}");
    assert_eq!((apart["pairs_tested"].as_u64(), apart["pairs_pruned"].as_u64()), (Some(0), Some(1)), "{apart}");

    // A pair listed twice, or in both orders, is checked once.
    let twice = run(&mut s, "inspect.clearance", json!({"pairs": [["B", "A"], ["A", "B"], ["B", "C"], ["B", "A"]]}));
    assert_eq!((twice["pairs_tested"].as_u64(), twice["overlaps"].as_array().map(Vec::len)), (Some(2), Some(2)), "{twice}");

    // An empty list checks nothing; the other keys still apply to the pairs.
    let none = run(&mut s, "inspect.clearance", json!({"pairs": []}));
    assert_eq!((none["pairs_tested"].as_u64(), none["bodies"].as_u64()), (Some(0), Some(0)), "{none}");
    let near = run(&mut s, "inspect.clearance", json!({"pairs": [["A", "C"]], "clearance": 20}));
    assert_eq!(near["near"].as_array().map(Vec::len), Some(1), "{near}");
}

/// #24073: `pairs` is refused with `bodies` or `against`, with a body paired with itself, with an
/// unknown body and with an entry that is not two names.
#[test]
fn pairs_refuses_what_does_not_make_pairs() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [9.0, 9.0, 9.0]);
    for (why, p) in [
        ("with bodies", json!({"pairs": [["A", "B"]], "bodies": ["A"]})),
        ("with against", json!({"pairs": [["A", "B"]], "against": ["B"]})),
        ("with both", json!({"pairs": [["A", "B"]], "bodies": ["A"], "against": ["B"]})),
        ("with an empty bodies", json!({"pairs": [["A", "B"]], "bodies": []})),
        ("a self pair", json!({"pairs": [["A", "A"]]})),
        ("an unknown body", json!({"pairs": [["A", "Nope"]]})),
        ("one name", json!({"pairs": [["A"]]})),
        ("three names", json!({"pairs": [["A", "B", "A"]]})),
        ("names that are not text", json!({"pairs": [[1, 2]]})),
        ("pairs that are not a list", json!({"pairs": "A"})),
        ("an entry that is not a list", json!({"pairs": ["A", "B"]})),
    ] {
        let e = s.execute("inspect.clearance", &p).err().map(|e| e.to_string());
        assert!(e.is_some_and(|e| e.contains("pairs") || e.contains("Nope")), "{why}: {p}");
    }
    // `null` leaves `pairs` out, with `bodies` as with nothing.
    let r = run(&mut s, "inspect.clearance", json!({"pairs": null, "bodies": ["A"]}));
    assert_eq!(r["bodies"], 1, "{r}");
}

/// A surface body cutting through a solid is never passed as clear: its pair is listed under
/// `unchecked` as an open body, so `unchecked_count` is not zero.
#[test]
fn a_surface_body_through_a_solid_is_unchecked_not_clear() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [3, -5, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let line = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Strip"}));
    let r = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(r["overlaps"], json!([]), "{r}");
    let unchecked = r["unchecked"].as_array().cloned().unwrap_or_default();
    assert!(unchecked.iter().any(|u| u["reason"].as_str().is_some_and(|x| x.starts_with("open body")) && u["b"].is_string()), "{r}");
    assert_ne!(r["unchecked_count"], json!(0), "{r}");
}

/// The triangle sets a sweep's `inspect.clearance` calls keep with #31640's boxes (`Kept::sets`,
/// #28214): a body that stays put while another moves, step after step, is indexed once, and every
/// reply is the one a cache without sets (each set built anew at each call) gives, bit for bit. The
/// session's cache keeps none.
pub(super) mod set_cache {
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use cad_values::Vec3;
    use serde_json::Value;
    use solidcraft_derive::json;
    use solidcraft_geom::Mesh;
    use solidcraft_geom::mesh_distance::TriangleSet;

    use super::super::{MAX_CLEARANCE, PairCache, trim_sets};
    use super::run;
    use crate::Session;

    thread_local! {
        /// Triangle sets `inspect.clearance` indexed on this thread (not those taken from a sweep's
        /// cache).
        pub(crate) static SETS_MADE: Cell<usize> = const { Cell::new(0) };
    }

    /// The build every call made before #28214, the reference: a set indexed anew from the body's
    /// shared mesh and placement.
    fn old_set(m: &Mesh, mat: Option<&solidcraft_doc::Mat>) -> TriangleSet {
        TriangleSet::try_from_indexed(&m.positions, &m.triangles, &m.tri_face, mat).unwrap()
    }

    /// Every field of a set, its hierarchy's included, written out: two sets print the same when
    /// they hold the same values (an `f64` prints the shortest text that reads back to its bits).
    fn fields(set: &TriangleSet) -> String {
        format!("{set:?}")
    }

    fn occurrence(s: &Session, name: &str) -> u64 {
        s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
    }

    /// A component holding one box `body` of sides `size`, its corner at `corner`.
    fn block(s: &mut Session, component: &str, body: &str, size: f64, corner: [f64; 3]) {
        run(s, "component.activate", json!({"component": 0}));
        run(s, "component.create", json!({"name": component}));
        run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "body_name": body}));
    }

    /// Fixed-seed numbers in [0, 1).
    struct Lcg(u64);

    impl Lcg {
        fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A moving 10 mm cube `M` and `fixed` cubes of random sizes along its path, some of which it
    /// passes through.
    fn scene(seed: u64, fixed: usize) -> (Session, Vec<String>) {
        let mut rng = Lcg(seed);
        let mut s = Session::default();
        block(&mut s, "Moving", "M", 10.0, [0.0, 0.0, 0.0]);
        let mut names = Vec::new();
        for k in 0..fixed {
            let size = 4.0 + 8.0 * rng.unit();
            let corner = [-120.0 + 240.0 * rng.unit(), -6.0 + 12.0 * rng.unit(), -6.0 + 12.0 * rng.unit()];
            let name = format!("F{k}");
            block(&mut s, &format!("Fixed{k}"), &name, size, corner);
            names.push(name);
        }
        (s, names)
    }

    /// A copy of `s` with `Moving` slid by `x` along X, its clearance work kept in `cache`, as a
    /// sweep poses its copies.
    fn at(s: &Session, x: f64, cache: &Arc<Mutex<PairCache>>) -> Session {
        let mut t = s.scratch();
        t.clearance_cache = cache.clone();
        let moving = occurrence(&t, "Moving");
        run(&mut t, "occurrence.move", json!({"occurrence": moving, "translate": [x, 0, 0], "space": "world", "move_grounded": true}));
        t
    }

    /// `inspect.clearance` of `M` against each fixed body, as a sweep step asks it, without the
    /// times, written out (`-0.0` and `0.0` differ), and the sets the call indexed.
    fn step(t: &mut Session, fixed: &[String]) -> (String, usize) {
        let pairs: Vec<Value> = fixed.iter().map(|f| json!(["M", f])).collect();
        SETS_MADE.with(|c| c.set(0));
        let checked = super::super::clearance(t, &json!({"pairs": pairs, "clearance": MAX_CLEARANCE}), "inspect.clearance", None).unwrap();
        let made = SETS_MADE.with(Cell::get);
        let mut reply = serde_json::to_value(checked.reply).unwrap();
        if let Some(o) = reply.as_object_mut() {
            o.remove("ms");
            o.remove("elapsed_ms");
        }
        (reply.to_string(), made)
    }

    /// Each body of `t` whose set the cache keeps, checked field for field against a new build
    /// from its mesh where it stands: how many were checked.
    fn kept_sets_match(t: &Session, cache: &Mutex<PairCache>) -> usize {
        let st = t.world_state().unwrap();
        let cache = cache.lock().unwrap();
        let sets = cache.1.sets.as_ref().unwrap();
        let mut checked = 0;
        for b in &st.bodies {
            let Some(set) = b.geometry_key().and_then(|key| sets.get(&key)) else { continue };
            let (m, mat) = b.mesh_in_place();
            let transform = (!solidcraft_doc::is_identity(&mat)).then_some(mat);
            assert_eq!(fields(set), fields(&old_set(&m, transform.as_ref())), "{}", b.name);
            checked += 1;
        }
        checked
    }

    /// What a sweep of `steps` positions comes to with the sets kept between its calls and with a
    /// cache that keeps none (every set built anew at each call, as on main), and the sets each
    /// indexed.
    struct Sweep {
        kept: Vec<String>,
        anew: Vec<String>,
        made_kept: usize,
        made_anew: usize,
        /// Kept sets checked against a new build, over every position.
        checked: usize,
    }

    fn sweep(s: &Session, fixed: &[String], steps: usize) -> Sweep {
        let kept_cache = Arc::new(Mutex::new(PairCache::keeping_sets()));
        let anew_cache: Arc<Mutex<PairCache>> = Arc::default();
        let mut r = Sweep { kept: Vec::new(), anew: Vec::new(), made_kept: 0, made_anew: 0, checked: 0 };
        for k in 0..steps {
            // Never 0: each position is a move.
            let x = -97.5 + 25.0 * k as f64;
            let mut t = at(s, x, &kept_cache);
            let (reply, made) = step(&mut t, fixed);
            r.kept.push(reply);
            r.made_kept += made;
            r.checked += kept_sets_match(&t, &kept_cache);
            let (reply, made) = step(&mut at(s, x, &anew_cache), fixed);
            r.anew.push(reply);
            r.made_anew += made;
        }
        r
    }

    /// Fixed-seed scenes: the replies are those of a cache without sets at every position, the
    /// fixed bodies are indexed once instead of at every position, and each kept set is the one a
    /// new build makes.
    #[test]
    fn a_sweep_indexes_the_fixed_bodies_once_with_the_same_replies() {
        for seed in [1, 7, 42] {
            let fixed = 3;
            let steps = 6;
            let (s, names) = scene(seed, fixed);
            let r = sweep(&s, &names, steps);
            for (k, (kept, anew)) in r.kept.iter().zip(&r.anew).enumerate() {
                assert_eq!(kept, anew, "seed {seed}, position {k}");
            }
            // Before: every body at every position. Now: the moving body at each, the fixed ones once.
            assert_eq!(r.made_anew, steps * (fixed + 1), "seed {seed}");
            assert_eq!(r.made_kept, steps + fixed, "seed {seed}");
            // At each position, the moving body's set and the fixed ones' are kept and checked.
            assert_eq!(r.checked, steps * (fixed + 1), "seed {seed}");
        }
    }

    /// One triangle at height `z`, as a body's mesh.
    fn triangle(z: f64) -> Arc<TriangleSet> {
        let mesh = Mesh {
            positions: vec![Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z), Vec3::new(0.0, 1.0, z)],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            ..Mesh::default()
        };
        Arc::new(old_set(&mesh, None))
    }

    /// The sets only the cache holds stay within the room the live shapes leave, and go when they
    /// do not fit; a set a live shape holds too is counted with that shape, not again.
    #[test]
    fn the_kept_sets_share_the_shapes_budget() {
        let (size_a, size_b) = (triangle(0.0).estimated_bytes(), triangle(1.0).estimated_bytes());
        let mut sets: HashMap<u64, Arc<TriangleSet>> = HashMap::from([(1, triangle(0.0)), (2, triangle(1.0))]);
        trim_sets(&mut sets, size_a + size_b);
        assert_eq!(sets.len(), 2);
        trim_sets(&mut sets, size_a + size_b - 1);
        assert!(sets.is_empty());
        sets.extend([(1, triangle(0.0)), (2, triangle(1.0))]);
        // A live shape holds the first set: only the second counts.
        let live = sets[&1].clone();
        trim_sets(&mut sets, size_b);
        assert_eq!(sets.len(), 2);
        trim_sets(&mut sets, size_b - 1);
        assert!(sets.contains_key(&1));
        assert!(!sets.contains_key(&2));
        drop(live);
        trim_sets(&mut sets, size_a - 1);
        assert!(sets.is_empty());
    }

    /// `timeline.compute_all` forgets the sets with the pairs and boxes; a sweep's cache goes on
    /// keeping sets, the session's keeps none.
    #[test]
    fn clearing_the_pairs_forgets_the_sets() {
        let mut cache = PairCache::keeping_sets();
        cache.1.sets.as_mut().unwrap().insert(1, triangle(0.0));
        cache.clear();
        assert!(cache.1.sets.as_ref().is_some_and(HashMap::is_empty));
        let mut session = PairCache::default();
        session.clear();
        assert!(session.1.sets.is_none());
    }

    /// A plain `inspect.clearance` and a sweep leave no triangle set in the session's cache, only
    /// pairs: the sets live in the sweep's own cache and go with it.
    #[test]
    fn the_session_keeps_no_sets() {
        let (mut s, names) = scene(5, 3);
        let pairs: Vec<Value> = names.iter().map(|f| json!(["M", f])).collect();
        run(&mut s, "inspect.clearance", json!({"pairs": pairs, "clearance": MAX_CLEARANCE}));
        let moving = occurrence(&s, "Moving");
        run(&mut s, "inspect.sweep_clearance", json!({"occurrence": moving, "direction": [1, 0, 0], "from": -100, "to": 100, "step": 25}));
        let cache = s.clearance_cache.lock().unwrap();
        assert!(!cache.0.is_empty());
        assert!(cache.1.sets.is_none());
    }

    /// Sets indexed over a sweep, before and after (`cargo test -p solidcraft-engine --lib
    /// cmd::clearance::tests::set_cache -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn bench_sets_built_over_a_sweep() {
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for (fixed, steps) in [(4, 10), (8, 20)] {
            let (s, names) = scene(11, fixed);
            let r = sweep(&s, &names, steps);
            assert_eq!(r.kept, r.anew);
            let speedup = r.made_anew as f64 / r.made_kept.max(1) as f64;
            println!("| 1 moving, {fixed} fixed, {steps} positions: sets built | {} | {} | {speedup:.1}x |", r.made_anew, r.made_kept);
        }
    }
}

// `nearest_lists` meeting each subject's candidates from a best-first walk of the boxes' `Bvh`,
// against the original kept below, which listed and sorted every body for every subject and
// looked each one up in `known` for every subject in every round.
//
// `nearest_lists_bench` (ignored; run with `--ignored --nocapture`) prints the bodies each one
// looks at, and the entries its neighbour reads go through, on grids of bodies.

thread_local! {
    /// Bodies the candidate lists look at (an `allowed` test each), and the entries the reads of
    /// a subject's measured neighbours go through, on this thread.
    pub(super) static LISTED: Cell<usize> = const { Cell::new(0) };
    pub(super) static SCANNED: Cell<usize> = const { Cell::new(0) };
    static OLD_LISTED: Cell<usize> = const { Cell::new(0) };
    static OLD_SCANNED: Cell<usize> = const { Cell::new(0) };
}

fn bump(c: &'static std::thread::LocalKey<Cell<usize>>) {
    c.with(|c| c.set(c.get() + 1));
}

/// The original, with the same counters.
fn nearest_lists_old(
    subjects: &[usize],
    n: usize,
    count: usize,
    boxes: &[Aabb3],
    allowed: &dyn Fn(usize, usize) -> bool,
    known: &mut HashMap<(usize, usize), f64>,
    mut measure: impl FnMut(&[(usize, usize)]) -> Vec<solidcraft_kernel::Result<Option<f64>>>,
) -> BTreeMap<usize, Vec<(usize, f64)>> {
    let key = |i: usize, j: usize| (i.min(j), i.max(j));
    let gap_of = |i: usize, j: usize| match (boxes.get(i), boxes.get(j)) {
        (Some(a), Some(b)) => box_gap(a, b),
        _ => f64::INFINITY,
    };
    // Each subject's candidates, by box gap.
    let mut order: BTreeMap<usize, (Vec<(f64, usize)>, usize)> = BTreeMap::new();
    for &i in subjects {
        let mut c: Vec<(f64, usize)> =
            (0..n).inspect(|_| bump(&OLD_LISTED)).filter(|&j| allowed(i, j)).map(|j| (gap_of(i, j), j)).filter(|(g, _)| g.is_finite()).collect();
        c.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        order.insert(i, (c, 0));
    }
    let mut failed: HashSet<(usize, usize)> = HashSet::new();
    let measured = |known: &HashMap<(usize, usize), f64>, i: usize, c: &[(f64, usize)]| -> Vec<(usize, f64)> {
        let mut l: Vec<(usize, f64)> =
            c.iter().inspect(|_| bump(&OLD_SCANNED)).filter_map(|&(_, j)| known.get(&key(i, j)).map(|d| (j, *d))).collect();
        l.sort_by(|x, y| x.1.total_cmp(&y.1).then(x.0.cmp(&y.0)));
        l
    };
    // Each round measures, for every subject not settled yet, the next `count` candidates.
    for _ in 0..n.max(1) {
        let mut todo: Vec<(usize, usize)> = Vec::new();
        let mut todo_set: HashSet<(usize, usize)> = HashSet::new();
        for (&i, (c, next)) in order.iter_mut() {
            let have = measured(known, i, c);
            let mut added = 0;
            while let Some(&(g, j)) = c.get(*next) {
                let bound = if have.len() >= count { have.get(count - 1).map_or(f64::INFINITY, |x| x.1) } else { f64::INFINITY };
                if g > bound || added >= count {
                    break;
                }
                *next += 1;
                let k = key(i, j);
                if !known.contains_key(&k) && !failed.contains(&k) && todo_set.insert(k) {
                    todo.push(k);
                    added += 1;
                }
            }
        }
        if todo.is_empty() {
            break;
        }
        for (k, r) in todo.iter().zip(measure(&todo)) {
            match r {
                Ok(Some(d)) => {
                    known.insert(*k, d);
                }
                _ => {
                    failed.insert(*k);
                }
            }
        }
    }
    order.iter().map(|(&i, (c, _))| (i, measured(known, i, c).into_iter().take(count).collect())).collect()
}

/// A small fixed-seed generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

/// A hash of a pair and a seed, for pair rules that do not depend on call order.
fn mix(a: usize, b: usize, seed: u64) -> u64 {
    let mut r = Rng((a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ seed ^ 1);
    r.next_u64();
    r.next_u64()
}

fn bx(min: [f64; 3], max: [f64; 3]) -> Aabb3 {
    Aabb3 { min: Vec3::new(min[0], min[1], min[2]), max: Vec3::new(max[0], max[1], max[2]) }
}

/// One call's inputs: the pairs' rules come from the seeds.
struct Case {
    subjects: Vec<usize>,
    n: usize,
    count: usize,
    boxes: Vec<Aabb3>,
    known: HashMap<(usize, usize), f64>,
    /// `allowed` refuses one pair in this many (0: none), and pairs a body with itself or not.
    refuse_one_in: u64,
    self_pairs: bool,
    /// Measurements fail (`Err` or `Ok(None)`) one in this many times (0: never), give NaN one in
    /// this many times (0: never), else the box gap plus a quarter-step offset (ties).
    fail_one_in: u64,
    nan_one_in: u64,
    seed: u64,
}

/// What one call gave: the lists, every `measure` batch and the final `known`, floats as bits.
type Seen = (Vec<(usize, Vec<(usize, u64)>)>, Vec<Vec<(usize, usize)>>, Vec<((usize, usize), u64)>);

fn call(case: &Case, new: bool) -> Seen {
    let seed = case.seed;
    let allowed = |i: usize, j: usize| {
        if i == j && !case.self_pairs {
            return false;
        }
        case.refuse_one_in == 0 || !mix(i.min(j), i.max(j), seed).is_multiple_of(case.refuse_one_in)
    };
    let batches = RefCell::new(Vec::<Vec<(usize, usize)>>::new());
    let measure = |pairs: &[(usize, usize)]| -> Vec<solidcraft_kernel::Result<Option<f64>>> {
        batches.borrow_mut().push(pairs.to_vec());
        pairs
            .iter()
            .map(|&(a, b)| {
                let h = mix(a, b, seed ^ 0xA5A5);
                if case.fail_one_in > 0 && h.is_multiple_of(case.fail_one_in) {
                    return if h.is_multiple_of(2) { Err(solidcraft_kernel::KernelError::Failed("no distance".into())) } else { Ok(None) };
                }
                if case.nan_one_in > 0 && (h >> 8).is_multiple_of(case.nan_one_in) {
                    return Ok(Some(f64::NAN));
                }
                let gap = match (case.boxes.get(a), case.boxes.get(b)) {
                    (Some(x), Some(y)) => box_gap(x, y),
                    _ => f64::INFINITY,
                };
                Ok(Some(gap + ((h >> 16) % 4) as f64 * 0.25))
            })
            .collect()
    };
    let mut known = case.known.clone();
    let lists = if new {
        nearest_lists(&case.subjects, case.n, case.count, &case.boxes, &allowed, &mut known, measure)
    } else {
        nearest_lists_old(&case.subjects, case.n, case.count, &case.boxes, &allowed, &mut known, measure)
    };
    let lists: Vec<(usize, Vec<(usize, u64)>)> =
        lists.into_iter().map(|(i, l)| (i, l.into_iter().map(|(j, d)| (j, d.to_bits())).collect())).collect();
    let mut known: Vec<((usize, usize), u64)> = known.into_iter().map(|(k, d)| (k, d.to_bits())).collect();
    known.sort_unstable();
    (lists, batches.into_inner(), known)
}

/// The counters `f` moved: (new listed, new scanned, old listed, old scanned).
fn counted(f: impl FnOnce()) -> [usize; 4] {
    let all = [&LISTED, &SCANNED, &OLD_LISTED, &OLD_SCANNED];
    all.iter().for_each(|c| c.with(|c| c.set(0)));
    f();
    all.map(|c| c.with(Cell::get))
}

fn check(case: &Case, what: &str) -> [usize; 4] {
    counted(|| assert_eq!(call(case, true), call(case, false), "{what}"))
}

/// A random case: boxes on a coarse grid (duplicates, touching boxes, points), some empty, NaN or
/// missing, subjects repeated or out of range, distances already known (some keyed the wrong way
/// round, on a body itself, or out of range).
fn random_case(rng: &mut Rng, wild: bool) -> Case {
    let n = rng.below(40);
    let len = match rng.below(4) {
        0 => n.saturating_sub(rng.below(4)),
        1 => n + rng.below(3),
        _ => n,
    };
    let coord = |rng: &mut Rng| rng.below(24) as f64 * 0.5;
    let mut boxes: Vec<Aabb3> = Vec::new();
    for k in 0..len {
        let b = match rng.below(12) {
            0 => Aabb3::EMPTY,
            1 => bx([f64::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]),
            2 if k > 0 => boxes.get(rng.below(k)).copied().unwrap_or(Aabb3::EMPTY),
            _ => {
                let lo = [coord(rng), coord(rng), coord(rng)];
                let hi = lo.map(|v| v + rng.below(5) as f64 * 0.5);
                bx(lo, hi)
            }
        };
        boxes.push(b);
    }
    if wild && len > 0 {
        let at = rng.below(len);
        let far = [1e300, f64::INFINITY, -1e200, 2e150][rng.below(4)];
        if let Some(b) = boxes.get_mut(at) {
            *b = if rng.chance(2) { bx([far, 0.0, 0.0], [far, 1.0, 1.0]) } else { bx([-1.0, -1.0, -1.0], [far.abs(), 1.0, 1.0]) };
        }
    }
    let mut subjects: Vec<usize> = (0..n + 2).filter(|_| rng.chance(2)).collect();
    if let Some(&first) = subjects.first() {
        subjects.push(first);
    }
    let mut known = HashMap::new();
    for _ in 0..rng.below(2 * n + 1) {
        let (a, b) = (rng.below(n + 2), rng.below(n + 2));
        let k = if rng.chance(8) { (a.max(b), a.min(b)) } else { (a.min(b), a.max(b)) };
        known.insert(k, rng.below(16) as f64 * 0.5);
    }
    Case {
        subjects,
        n,
        count: 1 + rng.below(4),
        boxes,
        known,
        refuse_one_in: [0, 3, 7][rng.below(3)],
        self_pairs: rng.chance(6),
        fail_one_in: [0, 4, 9][rng.below(3)],
        nan_one_in: if rng.chance(5) { 5 } else { 0 },
        seed: rng.next_u64(),
    }
}

#[test]
fn random_calls_match_the_original() {
    let mut rng = Rng(0x5EED_2812_5000_0001);
    for k in 0..600 {
        let case = random_case(&mut rng, false);
        check(&case, &format!("case {k}"));
    }
}

#[test]
fn boxes_too_large_or_not_finite_match_the_original() {
    let mut rng = Rng(0x5EED_2812_5000_0002);
    for k in 0..300 {
        let case = random_case(&mut rng, true);
        check(&case, &format!("wild case {k}"));
    }
    // A box that is not finite: every subject lists every body and sorts them, as the original did.
    let mut boxes: Vec<Aabb3> = (0..6).map(|k| bx([k as f64 * 2.0, 0.0, 0.0], [k as f64 * 2.0 + 1.0, 1.0, 1.0])).collect();
    boxes.push(bx([f64::INFINITY, 0.0, 0.0], [f64::INFINITY, 1.0, 1.0]));
    let case = Case {
        subjects: (0..7).collect(),
        n: 7,
        count: 2,
        boxes,
        known: HashMap::new(),
        refuse_one_in: 0,
        self_pairs: false,
        fail_one_in: 0,
        nan_one_in: 0,
        seed: 1,
    };
    let [listed, _, old_listed, _] = check(&case, "an infinite box");
    assert_eq!(listed, old_listed);
    // A box at 1e300 is finite: it stays in the hierarchy, and the lists are the same.
    let mut far = case;
    if let Some(b) = far.boxes.last_mut() {
        *b = bx([1e300, 0.0, 0.0], [1e300, 1.0, 1.0]);
    }
    check(&far, "a box at 1e300");
}

#[test]
fn edge_cases_match_the_original() {
    let unit = |x: f64| bx([x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]);
    let base = |boxes: Vec<Aabb3>, count: usize| Case {
        subjects: (0..boxes.len()).collect(),
        n: boxes.len(),
        count,
        boxes,
        known: HashMap::new(),
        refuse_one_in: 0,
        self_pairs: false,
        fail_one_in: 0,
        nan_one_in: 0,
        seed: 7,
    };
    // Nothing at all, no subjects, one body.
    check(&base(Vec::new(), 2), "no bodies");
    check(&Case { subjects: Vec::new(), ..base(vec![unit(0.0), unit(2.0)], 1) }, "no subjects");
    check(&base(vec![unit(0.0)], 3), "one body");
    // Every box the same (every gap 0, ties by body), and boxes touching (gap exactly 0).
    check(&base(vec![unit(0.0); 30], 3), "identical boxes");
    check(&base((0..30).map(|k| unit(k as f64)).collect(), 2), "touching boxes");
    check(&base((0..30).map(|k| unit((k % 3) as f64 * 1.5)).collect(), 4), "three stacks");
    // Points, and more neighbours asked for than there are bodies.
    let points: Vec<Aabb3> = (0..20).map(|k| bx([k as f64, 0.0, 0.0], [k as f64, 0.0, 0.0])).collect();
    check(&base(points.clone(), 25), "points, count above n");
    // Every measurement failing, or NaN, or bodies paired with themselves.
    check(&Case { fail_one_in: 1, ..base(points.clone(), 2) }, "every measurement fails");
    check(&Case { nan_one_in: 1, ..base(points.clone(), 2) }, "every distance NaN");
    check(&Case { self_pairs: true, ..base(points, 2) }, "self pairs");
    // Empty, NaN and missing boxes, subjects beyond `n`, and `known` keyed both ways.
    let mut odd = vec![unit(0.0), Aabb3::EMPTY, unit(3.0), bx([f64::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]), unit(6.0)];
    let mut known = HashMap::new();
    known.insert((0, 2), 2.0);
    known.insert((4, 2), 0.5);
    known.insert((2, 2), 0.0);
    known.insert((0, 9), 0.0);
    let case = Case { subjects: vec![4, 0, 2, 1, 3, 9, 0], n: 5, known: known.clone(), ..base(odd.clone(), 2) };
    check(&case, "odd boxes");
    odd.truncate(3);
    check(&Case { n: 5, known, ..base(odd, 2) }, "fewer boxes than bodies");
    // Infinite and huge boxes.
    let wild = vec![unit(0.0), bx([f64::NEG_INFINITY, 0.0, 0.0], [f64::INFINITY, 1.0, 1.0]), unit(4.0), bx([1e200, 0.0, 0.0], [1e200, 1.0, 1.0])];
    check(&base(wild, 2), "infinite and huge boxes");
}

/// The four-body example of `nearest_lists_deduplicates_shared_candidates_in_each_round`.
#[test]
fn four_bodies_in_a_row_give_the_same_lists_and_batches() {
    let boxes: Vec<Aabb3> = [0.0, 2.0, 5.0, 9.0].iter().map(|&x| bx([x, 0.0, 0.0], [x + 1.0, 1.0, 1.0])).collect();
    let case = Case {
        subjects: vec![0, 1, 2, 3],
        n: 4,
        count: 2,
        boxes,
        known: HashMap::new(),
        refuse_one_in: 0,
        self_pairs: false,
        fail_one_in: 0,
        nan_one_in: 0,
        seed: 3,
    };
    check(&case, "four in a row");
}

/// A grid of `side.0 × side.1 × side.2` unit cubes two apart, every body a subject, with the
/// distances already known that `inspect.clearance` would have measured for a clearance of
/// `clearance` (pairs whose boxes, grown by half of it each, meet).
fn grid(side: [usize; 3], count: usize, clearance: f64) -> Case {
    let mut boxes = Vec::new();
    for x in 0..side[0] {
        for y in 0..side[1] {
            for z in 0..side[2] {
                let lo = [x as f64 * 2.0, y as f64 * 2.0, z as f64 * 2.0];
                boxes.push(bx(lo, lo.map(|v| v + 1.0)));
            }
        }
    }
    let n = boxes.len();
    let mut known = HashMap::new();
    for i in 0..n {
        for j in i + 1..n {
            if let (Some(a), Some(b)) = (boxes.get(i), boxes.get(j))
                && box_gap(a, b) <= clearance
            {
                known.insert((i, j), box_gap(a, b));
            }
        }
    }
    Case { subjects: (0..n).collect(), n, count, boxes, known, refuse_one_in: 0, self_pairs: false, fail_one_in: 0, nan_one_in: 0, seed: 11 }
}

/// The bodies looked at and the neighbour reads fall by a large factor on a 1000-body grid.
#[test]
fn a_grid_of_bodies_looks_at_far_fewer_bodies() {
    let [listed, scanned, old_listed, old_scanned] = check(&grid([10, 10, 10], 3, 0.0), "grid");
    assert_eq!(old_listed, 1000 * 1000);
    assert!(listed * 5 <= old_listed, "listed {listed} of {old_listed}");
    assert!(scanned * 20 <= old_scanned, "scanned {scanned} of {old_scanned}");
}

#[test]
#[ignore = "bench: prints the counts before and after"]
fn nearest_lists_bench() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let scenarios = [
        ("grid 10x10x10, 3 nearest", grid([10, 10, 10], 3, 0.0)),
        ("grid 20x10x10, 1 nearest", grid([20, 10, 10], 1, 0.0)),
        ("grid 20x10x10, 5 nearest, clearance 1", grid([20, 10, 10], 5, 1.0)),
        ("grid 20x15x10, 3 nearest", grid([20, 15, 10], 3, 0.0)),
    ];
    for (name, case) in &scenarios {
        let [listed, scanned, old_listed, old_scanned] = check(case, name);
        for (what, before, after) in [("bodies listed", old_listed, listed), ("neighbour reads", old_scanned, scanned)] {
            println!("| {name}: {what} | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
        }
    }
}

/// #31908: the checked boolean misreads one operand order of a pair (it hands back a shared part
/// bigger than either body). `inspect.clearance` tries the other order, which reads the pair
/// right, instead of leaving the pair not checked.
#[test]
fn clearance_tries_the_other_order_after_a_misread() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [5.0, 0.0, 0.0]);
    let st = s.world_state().unwrap();
    let (a, b) = (st.body("A").unwrap(), st.body("B").unwrap());
    let (ma, mb) = (a.mesh(), b.mesh());
    let sa = solidcraft_kernel::DistanceShape::new(&a.body, &ma, a.display_tol());
    let sb = solidcraft_kernel::DistanceShape::new(&b.body, &mb, b.display_tol());
    let calls = Cell::new(0usize);
    // (A, B) gives a 1 000 000 mm³ part for two 1 000 mm³ cubes; (B, A) runs the real boolean.
    let boolean = |x: &solidcraft_kernel::Body, y: &solidcraft_kernel::Body| {
        calls.set(calls.get() + 1);
        if std::ptr::eq(x, &a.body) {
            solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 100.0)).map(Some)
        } else {
            super::run_intersect(x, y)
        }
    };
    let mut out = super::PairResult::default();
    super::intersect_pair_with(boolean, (0, &a.body, &sa), (1, &b.body, &sb), 0.01, 1e-6, false, &[], &mut out);
    assert_eq!(calls.get(), 2, "the other order must be tried after the misread");
    assert_eq!(out.unchecked, None);
    let volume = out.overlap.map(|o| o.0);
    assert!(volume.is_some_and(|v| (v - 500.0).abs() < 1e-3), "the 5 x 10 x 10 mm shared part: {volume:?}");
}

/// A bushing (bore 4, flange on top) and a pin seated in it line to line, its head on the flange,
/// along the z axis through `(x, y)`: they touch and share nothing.
fn seated_pin(s: &mut Session, tag: &str, x: f64, y: f64) {
    let (bush, pin) = (format!("Bush{tag}"), format!("Pin{tag}"));
    run(s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [x, y, 0], "operation": "new", "body_name": &bush}));
    run(s, "solid.cylinder", json!({"radius": 7.5, "height": 1, "base": [x, y, 12], "operation": "join", "targets": [&bush]}));
    run(s, "solid.cylinder", json!({"radius": 4, "height": 20, "base": [x, y, -3], "operation": "cut", "targets": [&bush]}));
    run(s, "solid.cylinder", json!({"radius": 4, "height": 15, "base": [x, y, -2], "operation": "new", "body_name": &pin}));
    run(s, "solid.cylinder", json!({"radius": 7, "height": 1.5, "base": [x, y, 13], "operation": "join", "targets": [&pin]}));
}

/// Each near pair measured on the exact faces has, to the bit, the distance and points
/// `body_distance` gives its two bodies for the same clearance: faces, edges, a cylinder's side,
/// a sphere, and contact (distance 0), where the nearest mesh pair is at 0.
#[test]
fn near_pairs_are_body_distances_answer_to_the_bit() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [10.5, 2.0, 3.0]);
    cube(&mut s, "C", 10.0, [12.0, 13.0, 0.0]);
    cube(&mut s, "D", 10.0, [0.0, -10.0, 0.0]);
    run(&mut s, "solid.cylinder", json!({"base": [-5.3, 5, 0], "radius": 5, "height": 10, "operation": "new", "body_name": "Rod"}));
    run(&mut s, "solid.sphere", json!({"radius": 6, "center": [5, 5, 16.7], "operation": "new", "body_name": "Ball"}));
    seated_pin(&mut s, "", 100.0, 0.0);
    let gap = 4.0;
    let r = run(&mut s, "inspect.clearance", json!({"clearance": gap}));
    let st = s.world_state().unwrap();
    let (mut compared, mut contact) = (0, 0);
    for n in r["near"].as_array().cloned().unwrap_or_default() {
        if n.get("overlap_mm3").is_some() {
            // Contact with a sliver of shared volume: placed by the intersection, not measured.
            continue;
        }
        let (Some(a), Some(b)) = (n["a"].as_str(), n["b"].as_str()) else { panic!("{n}") };
        let (ba, bb) = (st.body(a).unwrap(), st.body(b).unwrap());
        let (ma, mb) = (ba.mesh(), bb.mesh());
        let sa = solidcraft_kernel::DistanceShape::new(&ba.body, &ma, ba.display_tol());
        let sb = solidcraft_kernel::DistanceShape::new(&bb.body, &mb, bb.display_tol());
        let mut want = solidcraft_kernel::body_distance(&sa, &sb, gap).unwrap().unwrap();
        if want.distance < 1e-6 {
            want.distance = 0.0;
            contact += 1;
        }
        let point = |v: &Value| [0, 1, 2].map(|k| f(&v[k]).to_bits());
        let bits = |p: Vec3| [p.x, p.y, p.z].map(f64::to_bits);
        assert_eq!(f(&n["distance_mm"]).to_bits(), want.distance.to_bits(), "{a} {b}: {n}");
        assert_eq!(point(&n["from"]), bits(want.from), "{a} {b}: {n}");
        assert_eq!(point(&n["to"]), bits(want.to), "{a} {b}: {n}");
        assert_eq!(n.get("exact").is_none(), want.exact, "{a} {b}: {n}");
        compared += 1;
    }
    assert!(compared >= 5 && contact >= 1, "{compared} pairs compared, {contact} in contact: {r}");
}

/// FNV-1a of `text`.
fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Bench: `inspect.clearance` on pins seated line to line in their bushings (contact) and on
/// spheres 0.3 mm apart (near), the pair cache emptied before each call. Prints the time per call
/// and a fingerprint of the answer (overlaps, near, unchecked), which must not change.
#[test]
#[ignore = "bench: prints the clearance time and the answer's fingerprint"]
fn clearance_mesh_walks_bench() {
    let mut s = Session::default();
    for k in 0..6 {
        let x = 40.0 * f64::from(k);
        seated_pin(&mut s, &k.to_string(), x, 0.0);
        run(&mut s, "solid.sphere", json!({"radius": 8, "center": [x, 60, 0], "operation": "new", "body_name": format!("S{k}")}));
        run(&mut s, "solid.sphere", json!({"radius": 8, "center": [x + 16.3, 60, 0], "operation": "new", "body_name": format!("T{k}")}));
    }
    let p = json!({"clearance": 0.5});
    let mut r = run(&mut s, "inspect.clearance", p.clone());
    let reps = 5;
    let started = web_time::Instant::now();
    for _ in 0..reps {
        if let Ok(mut cache) = s.clearance_cache.lock() {
            cache.clear();
        }
        r = run(&mut s, "inspect.clearance", p.clone());
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(reps);
    let answer = json!([r["overlaps"], r["near"], r["unchecked"]]).to_string();
    let near = r["near"].as_array().map_or(0, Vec::len);
    println!("CLEARANCE_MESH_WALKS pairs={} near={near} reps={reps} ms_per_call={ms:.2} answer={:016x}", r["pairs_checked"], fingerprint(&answer));
    assert_eq!(r["pairs_reused"], 0, "{r}");
    assert_eq!(near, 12, "{r}");
}

/// The design of #39281: a plate of 60 × 40 × 10 and a 10 mm cube, half of it in the plate.
fn clash_on_a_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 10, "corner": [50, 30, 5], "operation": "new", "name": "ClashBox", "body_name": "Clash"}),
    );
    s
}

fn slide(s: &mut Session, body: &str, by: [f64; 3]) {
    run(s, "solid.move", json!({"bodies": [body], "translate": by}));
}

fn set(s: &mut Session, a: &str, b: &str, state: &str, reason: &str) -> Value {
    run(s, "assembly.clash_review.set", json!({"a": a, "b": b, "state": state, "reason": reason}))
}

fn save_check(s: &mut Session) -> Value {
    run(s, "assembly.clash_review.save_check", json!({"clearance": 0.5}))
}

fn reviewed(s: &mut Session) -> Value {
    run(s, "inspect.clearance", json!({"clearance": 0.5, "review": true}))
}

/// The review of the pair `a`, `b` in a reviewed check: of the row it is listed in, or `fixed` or
/// `not_checked` with that list's entry.
fn state_of(r: &Value, a: &str, b: &str) -> (String, Value) {
    let is = |v: &&Value| pair(v) == pair(&json!({"a": a, "b": b}));
    let found = ["overlaps", "near", "intended"].iter().filter_map(|k| r[*k].as_array()).flatten().find(is);
    let listed = |k: &str| r["review"][k].as_array().and_then(|l| l.iter().find(is)).map(|v| (k.to_string(), v.clone()));
    let row = found.map(|v| (v["review"]["state"].as_str().unwrap_or("no state").to_string(), v["review"].clone()));
    row.or_else(|| listed("fixed")).or_else(|| listed("not_checked")).unwrap_or_else(|| ("not listed".into(), Value::Null))
}

fn state(r: &Value, a: &str, b: &str) -> String {
    state_of(r, a, b).0
}

/// The reply without what differs from one call to the next.
fn steady(mut r: Value) -> Value {
    for k in ["ms", "elapsed_ms", "pairs_reused"] {
        r.as_object_mut().unwrap().remove(k);
    }
    r
}

/// The issue's example: the cube slides 5 mm along the plate and shares 500 mm³ again. The pair is
/// changed, with the decision in view, until it is decided again; undo and redo go with the move.
#[test]
fn a_clash_that_slid_along_the_plate_is_changed_until_it_is_decided_again() {
    let mut s = clash_on_a_plate();
    let decided = set(&mut s, "Clash", "Plate", "accepted", "press fit");
    assert_eq!((&decided["replaced"], &decided["findings"], &decided["count"]), (&json!(false), &json!(1), &json!(1)), "{decided}");
    let saved = save_check(&mut s);
    assert_eq!((&saved["check"]["findings"], &saved["counts"]["accepted"]), (&json!(1), &json!(1)), "{saved}");

    let before = reviewed(&mut s);
    assert_eq!(state(&before, "Clash", "Plate"), "accepted", "{before}");
    assert_eq!(before["review"]["compared_with"]["clearance"], 0.5, "{before}");
    let (kept, doc) = (run(&mut s, "assembly.clash_review.list", json!({})), s.doc.clone());

    slide(&mut s, "Clash", [-5.0, 0.0, 0.0]);
    let after = reviewed(&mut s);
    let row = &after["intended"][0];
    assert!((f(&row["volume_mm3"]) - 500.0).abs() < 1e-6, "the same volume: {after}");
    let r = &row["review"];
    assert_eq!(
        (&r["state"], &r["decision"], &r["reason"], &r["change"]),
        (&json!("changed"), &json!("accepted"), &json!("press fit"), &json!("moved"))
    );
    assert!((f(&r["moved_mm"]) - 5.0).abs() < 1e-9, "{r}");
    assert!((f(&r["was"]["volume_mm3"]) - 500.0).abs() < 1e-6, "{r}");
    for (k, at) in [55.0, 35.0, 7.5].into_iter().enumerate() {
        assert!((f(&r["was"]["center"][k]) - at).abs() < 1e-9, "{r}");
    }
    assert_eq!((&after["review"]["counts"]["changed"], &after["review"]["counts"]["accepted"]), (&json!(1), &json!(0)), "{after}");
    assert_eq!(run(&mut s, "assembly.clash_review.list", json!({})), kept, "the check only read");

    // Saving the check again does not decide for anyone.
    let saved = save_check(&mut s);
    assert_eq!(saved["counts"]["changed"], 1, "{saved}");
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "changed");
    run(&mut s, "edit.undo", json!({}));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly, doc.assembly);
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "accepted", "back where it was");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "changed");

    // Accepted again: the reason stays, and the new place is what later checks compare with.
    let again = run(&mut s, "assembly.clash_review.set", json!({"a": "Plate", "b": "Clash", "state": "accepted"}));
    assert_eq!((&again["replaced"], &again["decision"]["reason"]), (&json!(true), &json!("press fit")), "{again}");
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "accepted");
}

/// New, open, to fix, accepted, changed and fixed, one after the other on one pair. A clash that
/// comes back as it was decided on is as decided; one nobody decided on is new again.
#[test]
fn a_pair_goes_through_every_state() {
    let mut s = clash_on_a_plate();
    let r = reviewed(&mut s);
    assert_eq!((state(&r, "Clash", "Plate"), &r["review"]["compared_with"]), ("new".into(), &Value::Null), "nothing saved yet: {r}");
    save_check(&mut s);
    let (is, r) = state_of(&reviewed(&mut s), "Clash", "Plate");
    assert_eq!((is.as_str(), &r["decision"]), ("open", &Value::Null), "seen, and nobody decided: {r}");
    for (decision, reason) in [("to_fix", "cut a pocket"), ("open", "ask the supplier"), ("accepted", "press fit")] {
        set(&mut s, "Clash", "Plate", decision, reason);
        let (is, r) = state_of(&reviewed(&mut s), "Plate", "Clash");
        assert_eq!((is.as_str(), &r["decision"], &r["reason"]), (decision, &json!(decision), &json!(reason)), "{r}");
        let listed = run(&mut s, "assembly.clash_review.list", json!({}));
        assert_eq!((listed["decisions"].as_array().map(Vec::len), &listed["decisions"][0]["state"]), (Some(1), &json!(decision)), "{listed}");
    }

    // 1 mm past the plate's end: x = 61.
    slide(&mut s, "Clash", [11.0, 0.0, 0.0]);
    let r = reviewed(&mut s);
    let (is, fixed) = state_of(&r, "Clash", "Plate");
    assert_eq!((is.as_str(), &fixed["decision"], fixed.get("gone")), ("fixed", &json!("accepted"), None), "{r}");
    assert!((f(&fixed["was"]["volume_mm3"]) - 500.0).abs() < 1e-6, "{fixed}");
    let saved = save_check(&mut s);
    assert_eq!((&saved["counts"]["fixed"], &saved["check"]["findings"]), (&json!(1), &json!(0)), "{saved}");
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "not listed", "fixed is said once");
    slide(&mut s, "Clash", [-11.0, 0.0, 0.0]);
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "accepted", "back as it was accepted");
    slide(&mut s, "Clash", [-20.0, 0.0, 0.0]);
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "changed");

    let mut s = clash_on_a_plate();
    save_check(&mut s);
    slide(&mut s, "Clash", [11.0, 0.0, 0.0]);
    save_check(&mut s);
    slide(&mut s, "Clash", [-11.0, 0.0, 0.0]);
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "new", "nobody decided on it");
}

/// An exploded view is display only: a clash nobody fixed is still open while a view shows its two
/// parts 100 mm apart, and saving the check then keeps it, at the place it has.
#[test]
fn a_clash_is_not_fixed_by_an_exploded_view_shown() {
    let mut s = Session::default();
    let mut upper = Value::Null;
    for (name, z) in [("Lower", 0.0), ("Upper", 15.0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        upper = run(&mut s, "component.create", json!({"name": name}))["occurrence"].clone();
        cube(&mut s, name, 20.0, [0.0, 0.0, z]);
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    save_check(&mut s);
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": upper, "translate": [0, 0, 100]}]}));
    let assembled = reviewed(&mut s);
    assert_eq!(state(&assembled, "Lower", "Upper"), "open", "{assembled}");

    run(&mut s, "explode.show", json!({"view": "Apart"}));
    assert!(s.shown_apart());
    let apart = reviewed(&mut s);
    assert_eq!(apart["overlaps"].as_array().map(Vec::len), Some(1), "{apart}");
    assert!((f(&apart["overlaps"][0]["volume_mm3"]) - 2000.0).abs() < 1e-6, "{apart}");
    assert_eq!(state(&apart, "Lower", "Upper"), "open", "neither fixed nor moved: {apart}");
    let saved = save_check(&mut s);
    assert_eq!((&saved["check"]["findings"], &saved["counts"]["fixed"]), (&json!(1), &json!(0)), "{saved}");

    run(&mut s, "explode.show", json!({"view": null}));
    assert!(!s.shown_apart());
    let again = reviewed(&mut s);
    assert_eq!(state(&again, "Lower", "Upper"), "open", "{again}");
}

/// A gap is followed as an overlap is: another width is changed, and by the check's own clearance
/// it can only be fixed by a check that looks as far.
#[test]
fn a_gap_is_changed_by_its_width_and_fixed_only_by_a_check_that_looks_as_far() {
    let mut s = clash_on_a_plate();
    slide(&mut s, "Clash", [10.25, 0.0, 0.0]);
    let decided = run(&mut s, "assembly.clash_review.set", json!({"a": "Clash", "b": "Plate", "state": "to_fix", "clearance": 0.5}));
    assert_eq!(decided["findings"], 1, "{decided}");
    save_check(&mut s);
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "to_fix");
    // Along the plate's edge the gap is as wide; it is the place that is another one.
    slide(&mut s, "Clash", [0.0, -5.0, 0.0]);
    let (is, r) = state_of(&reviewed(&mut s), "Clash", "Plate");
    assert_eq!((is.as_str(), &r["change"]), ("changed", &json!("moved")), "{r}");
    assert!((f(&r["moved_mm"]) - 5.0).abs() < 1e-9 && (f(&r["was"]["distance_mm"]) - 0.25).abs() < 1e-9, "{r}");
    slide(&mut s, "Clash", [0.05, 5.0, 0.0]);
    let (is, r) = state_of(&reviewed(&mut s), "Clash", "Plate");
    assert_eq!((is.as_str(), &r["change"], r.get("moved_mm")), ("changed", &json!("value"), None), "0.3 wide: {r}");

    let look = |s: &mut Session, p: Value| state_of(&run(s, "inspect.clearance", p), "Clash", "Plate");
    let (is, r) = look(&mut s, json!({"clearance": 0.1, "review": true}));
    assert_eq!(is, "not_checked", "a check that looks less far says nothing");
    assert!(r["why"].as_str().is_some_and(|w| w.contains("0.5 mm") && w.contains("0.1 mm")), "{r}");
    slide(&mut s, "Clash", [1.0, 0.0, 0.0]);
    assert_eq!(look(&mut s, json!({"clearance": 0.5, "review": true})).0, "fixed");
    assert_eq!(look(&mut s, json!({"review": true})).0, "fixed", "the saved check's clearance, when none is given");
}

/// What moves with its partner did not move, and a pin that turns in the plate is where it was: the
/// plate goes round it only as the pin sees it. Pushed 2 mm along its axis it shares the same
/// 90π mm³ around the same point, and is changed.
#[test]
fn a_pin_that_turns_is_as_before_and_one_pushed_through_is_changed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [15, 10, -10], "operation": "new", "body_name": "Pin"}));
    let decided = set(&mut s, "Pin", "Plate", "accepted", "press fit");
    assert_eq!(decided["findings"], 1, "{decided}");
    run(&mut s, "solid.move", json!({"bodies": ["Pin"], "axis": [0, 0, 1], "angle": "90 deg", "origin": [15, 10, 0]}));
    let r = reviewed(&mut s);
    assert!((f(&r["intended"][0]["volume_mm3"]) - 90.0 * std::f64::consts::PI).abs() < 1e-6, "{r}");
    assert_eq!(state(&r, "Pin", "Plate"), "accepted", "{r}");
    run(&mut s, "solid.move", json!({"bodies": ["Pin", "Plate"], "axis": [0, 1, 0], "angle": "90 deg", "translate": [7, 0, 30]}));
    let r = reviewed(&mut s);
    assert_eq!(state(&r, "Pin", "Plate"), "accepted", "both moved: {r}");
    // The pin's axis is along x now.
    slide(&mut s, "Pin", [2.0, 0.0, 0.0]);
    let (is, r) = state_of(&reviewed(&mut s), "Pin", "Plate");
    assert_eq!((is.as_str(), &r["change"]), ("changed", &json!("moved")), "{r}");
    assert!((f(&r["moved_mm"]) - 2.0).abs() < 1e-6, "{r}");
}

/// The saved check, the decisions and the reasons are in the design file. One without them is
/// written as before, and the intended contacts of such a design are accepted pairs.
#[test]
fn a_review_is_saved_in_the_design_and_an_older_designs_contacts_are_accepted() {
    let dir = std::env::temp_dir().join(format!("solidcraft-clash-review-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let round_trip = |s: &mut Session, name: &str| {
        let path = dir.join(name);
        run(s, "file.save", json!({"path": path}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        opened
    };
    let mut s = clash_on_a_plate();
    run(&mut s, "assembly.intended_contact.add", json!({"a": "Clash", "b": "Plate", "reason": "press fit"}));
    let written = serde_json::to_value(&s.doc).unwrap();
    assert_eq!(written["assembly"], json!({"intended_contacts": [{"a": {"body": "Clash"}, "b": {"body": "Plate"}, "reason": "press fit"}]}));

    let mut old = round_trip(&mut s, "old.sc");
    let (is, r) = state_of(&reviewed(&mut old), "Clash", "Plate");
    assert_eq!((is.as_str(), &r["decision"], &r["reason"]), ("accepted", &json!("accepted"), &json!("press fit")), "{r}");

    cube(&mut old, "Other", 10.0, [0.0, 0.0, 5.0]);
    set(&mut old, "Other", "Plate", "to_fix", "too deep");
    save_check(&mut old);
    let mut opened = round_trip(&mut old, "new.sc");
    assert_eq!(opened.doc.assembly, old.doc.assembly);
    assert_eq!(steady(reviewed(&mut opened)), steady(reviewed(&mut old)));
    slide(&mut opened, "Clash", [-5.0, 0.0, 0.0]);
    let r = reviewed(&mut opened);
    assert_eq!((state(&r, "Clash", "Plate"), state(&r, "Other", "Plate")), ("changed".into(), "to_fix".into()), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bodies of more than a cubic metre (a design file takes numbers with a fraction only up to 1e9)
/// that share more than one: the design opens again, with the review as it was.
#[test]
fn a_review_of_bodies_of_cubic_metres_opens_again() {
    let dir = std::env::temp_dir().join(format!("solidcraft-clash-large-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("large.sc");
    let mut s = Session::default();
    cube(&mut s, "Tank", 2000.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Base", 2000.0, [0.0, 0.0, -1499.5]);
    set(&mut s, "Tank", "Base", "to_fix", "too deep");
    save_check(&mut s);
    run(&mut s, "file.save", json!({"path": path}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(opened.doc.to_json(), s.doc.to_json());
    let r = reviewed(&mut opened);
    assert_eq!(state(&r, "Tank", "Base"), "to_fix", "{r}");
    assert!((f(&r["overlaps"][0]["volume_mm3"]) / 2.002e9 - 1.0).abs() < 1e-9, "{r}");
    slide(&mut opened, "Tank", [5.0, 0.0, 0.0]);
    let (is, r) = state_of(&reviewed(&mut opened), "Tank", "Base");
    assert_eq!((is.as_str(), &r["change"]), ("changed", &json!("moved")), "{r}");
    assert!((f(&r["moved_mm"]) - 5.0).abs() < 1e-6 && (f(&r["was"]["volume_mm3"]) / 2.002e9 - 1.0).abs() < 1e-9, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The plate of 60 x 40 x 10 made one of 80 x 30 x 10: as large, with its centre 11 mm away, and
/// the clash in its corner as it was.
#[test]
fn a_plate_of_another_shape_and_the_same_volume_did_not_move() {
    let mut s = clash_on_a_plate();
    slide(&mut s, "Clash", [-40.0, -20.0, 0.0]);
    set(&mut s, "Clash", "Plate", "accepted", "press fit");
    run(&mut s, "timeline.edit", json!({"feature": "PlateBox", "set": {"length": 80, "width": 30}}));
    let r = reviewed(&mut s);
    assert!((f(&r["intended"][0]["volume_mm3"]) - 500.0).abs() < 1e-6, "{r}");
    assert_eq!(state(&r, "Clash", "Plate"), "accepted", "{r}");
    slide(&mut s, "Clash", [5.0, 0.0, 0.0]);
    let (is, r) = state_of(&reviewed(&mut s), "Clash", "Plate");
    assert_eq!((is.as_str(), &r["change"]), ("changed", &json!("moved")), "{r}");
    assert!((f(&r["moved_mm"]) - 5.0).abs() < 1e-6, "{r}");
}

/// A bar that clashes with a square frame at both ends, turned a quarter about the centre they
/// share: it clashes with the two other sides now, with the same volume round the same centre.
#[test]
fn a_bar_turned_to_the_other_sides_of_its_frame_is_changed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 10, "corner": [-30, -30, 0], "body_name": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 30, "corner": [-20, -20, -10], "operation": "cut", "targets": ["Frame"]}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 6, "height": 10, "corner": [-25, -3, 0], "operation": "new", "body_name": "Bar"}));
    set(&mut s, "Bar", "Frame", "accepted", "welded");
    let before = reviewed(&mut s);
    assert_eq!(state(&before, "Bar", "Frame"), "accepted", "{before}");
    let turn = |s: &mut Session, bodies: Value, angle: &str| {
        run(s, "solid.move", json!({"bodies": bodies, "axis": [0, 0, 1], "angle": angle, "origin": [0, 0, 0]}));
    };
    turn(&mut s, json!(["Bar"]), "90 deg");
    let r = reviewed(&mut s);
    assert!((f(&r["intended"][0]["volume_mm3"]) - 600.0).abs() < 1e-6, "{r}");
    let (is, row) = state_of(&r, "Bar", "Frame");
    assert_eq!((is.as_str(), &row["change"]), ("changed", &json!("moved")), "{r}");
    // From 22.5 mm along x to 22.5 mm along y is 31.8 mm; the ends have a size.
    assert!((25.0..32.0).contains(&f(&row["moved_mm"])), "{row}");
    // Half a turn puts each end where the other was, and both turned together are as before.
    turn(&mut s, json!(["Bar"]), "90 deg");
    assert_eq!(state(&reviewed(&mut s), "Bar", "Frame"), "accepted");
    turn(&mut s, json!(["Bar", "Frame"]), "30 deg");
    let r = reviewed(&mut s);
    assert_eq!(state(&r, "Bar", "Frame"), "accepted", "{r}");
}

/// A contact for the two bodies counts over one for the whole part, whichever was saved first; of
/// two as narrow the first saved.
#[test]
fn the_contact_of_the_bodies_counts_over_the_one_of_their_part() {
    let mut s = Session::default();
    let k = run(&mut s, "component.create", json!({"name": "K"}))["occurrence"].as_u64().unwrap();
    cube(&mut s, "KB", 10.0, [0.0, 0.0, 5.0]);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    set(&mut s, "K:1", "Plate", "accepted", "all of it");
    let row = |s: &mut Session| reviewed(s)["intended"][0].clone();
    let r = row(&mut s);
    assert_eq!((&r["review"]["reason"], &r["saved"]["a"]), (&json!("all of it"), &json!({"occurrence": k})), "{r}");
    set(&mut s, "KB", "Plate", "accepted", "press fit");
    let r = row(&mut s);
    assert_eq!((&r["review"]["reason"], &r["saved"]["a"]), (&json!("press fit"), &json!({"body": "KB"})), "{r}");
    run(&mut s, "assembly.intended_contact.remove", json!({"a": "KB", "b": "Plate"}));
    assert_eq!(row(&mut s)["review"]["reason"], "all of it");
}

/// Without `review` the reply is the one of before, field for field, whatever the design saves; the
/// old commands and the new ones work on the same decisions.
#[test]
fn the_check_without_review_and_the_intended_contacts_stay_as_they_are() {
    let mut s = clash_on_a_plate();
    let plain = |s: &mut Session| steady(run(s, "inspect.clearance", json!({"clearance": 0.5})));
    let clash = plain(&mut s);
    save_check(&mut s);
    assert_eq!(plain(&mut s), clash, "a saved check");
    assert_eq!(steady(run(&mut s, "inspect.clearance", json!({"clearance": 0.5, "review": false}))), clash);
    assert!(!clash.to_string().contains("review"), "{clash}");
    set(&mut s, "Clash", "Plate", "to_fix", "too deep");
    assert_eq!(plain(&mut s), clash, "a pair to fix is a clash as before");

    // Marked intended by the old command, it is no longer to be fixed, and as it is now.
    slide(&mut s, "Clash", [-5.0, 0.0, 0.0]);
    run(&mut s, "assembly.intended_contact.add", json!({"a": "Clash", "b": "Plate", "reason": "press fit"}));
    let r = reviewed(&mut s);
    assert_eq!(state(&r, "Clash", "Plate"), "accepted", "{r}");
    assert_eq!(r["intended"][0]["saved"], json!({"a": {"body": "Clash"}, "b": {"body": "Plate"}}), "{r}");
    run(&mut s, "assembly.intended_contact.remove", json!({"a": "Clash", "b": "Plate"}));
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "open", "seen, and nobody's decision");

    set(&mut s, "Clash", "Plate", "accepted", "press fit");
    let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
    assert_eq!((listed["contacts"].as_array().map(Vec::len), &listed["contacts"][0]["reason"]), (Some(1), &json!("press fit")), "{listed}");
    set(&mut s, "Clash", "Plate", "open", "not sure");
    assert_eq!(run(&mut s, "assembly.intended_contact.list", json!({}))["contacts"], json!([]));
    assert_eq!(plain(&mut s)["overlaps"].as_array().map(Vec::len), Some(1), "a clash again");
}

/// A renamed body keeps its decision and its finding, also with another body now under its old
/// name. A deleted one is fixed, and the row says that it is gone; a body that takes its name does
/// not take its decision.
#[test]
fn renamed_and_deleted_bodies_keep_their_own_decisions() {
    let mut s = clash_on_a_plate();
    cube(&mut s, "Spare", 10.0, [0.0, 0.0, 5.0]);
    set(&mut s, "Clash", "Plate", "accepted", "press fit");
    save_check(&mut s);
    run(&mut s, "body.rename", json!({"body": "Clash", "name": "Pin"}));
    run(&mut s, "body.rename", json!({"body": "Spare", "name": "Clash"}));
    let r = reviewed(&mut s);
    assert_eq!((state(&r, "Pin", "Plate"), state(&r, "Clash", "Plate")), ("accepted".into(), "open".into()), "{r}");

    run(&mut s, "timeline.delete", json!({"feature": "ClashBox"}));
    let (is, row) = state_of(&reviewed(&mut s), "Pin", "Plate");
    assert_eq!((is.as_str(), &row["gone"], &row["reason"]), ("fixed", &json!(["Pin"]), &json!("press fit")), "{row}");
    run(&mut s, "body.rename", json!({"body": "Clash", "name": "Pin"}));
    let r = reviewed(&mut s);
    let row = &r["overlaps"][0];
    assert_eq!((pair(row), &row["review"]["state"]), (["Pin".to_string(), "Plate".to_string()], &json!("open")), "{r}");
    assert_eq!(row["review"].get("reason"), None, "the pin that is gone was the accepted one: {r}");
    assert_eq!(r["review"]["fixed"][0]["gone"], json!(["Pin"]), "{r}");

    // A decision on a part that is gone can only be taken out.
    let e = s.execute("assembly.clash_review.set", &json!({"a": "Pin", "b": "Nope", "state": "open"})).unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
    let maker = s.model.state().body("Pin").unwrap().feature;
    run(&mut s, "timeline.delete", json!({"features": [maker]}));
    let out = run(&mut s, "assembly.clash_review.set", json!({"a": "Plate", "b": "Pin", "state": "open"}));
    assert_eq!((&out["removed"], &out["count"]), (&json!(true), &json!(0)), "{out}");
}

/// One feature makes all the bodies of a pattern. Each finding stays with its own two of them, also
/// when one is renamed and when the pattern gets shorter.
#[test]
fn the_bodies_of_a_pattern_keep_their_own_findings() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "name": "Seed", "body_name": "Link"}));
    let row = |count: u32| json!({"features": ["Seed"], "dir1": [1, 0, 0], "count1": count, "spacing1": 3.5, "name": "Row"});
    run(&mut s, "solid.pattern.rectangular", row(6));
    save_check(&mut s);
    let r = reviewed(&mut s);
    let pairs: Vec<[String; 2]> = r["overlaps"].as_array().unwrap().iter().map(pair).collect();
    assert_eq!((pairs.len(), &r["review"]["counts"]["open"]), (5, &json!(5)), "{r}");

    let [a, b] = pairs.iter().find(|p| !p.contains(&"Link".to_string())).unwrap().clone();
    set(&mut s, &a, &b, "to_fix", "too close");
    run(&mut s, "body.rename", json!({"body": a, "name": "Third"}));
    let r = reviewed(&mut s);
    let counts = &r["review"]["counts"];
    assert_eq!((&counts["open"], &counts["to_fix"], &counts["new"], &counts["fixed"]), (&json!(4), &json!(1), &json!(0), &json!(0)), "{r}");
    assert_eq!(state(&r, "Third", &b), "to_fix", "{r}");

    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern": {"count1": 5}}}));
    let r = reviewed(&mut s);
    let fixed = r["review"]["fixed"].as_array().unwrap();
    assert_eq!((fixed.len(), r["overlaps"].as_array().unwrap().len()), (1, 4), "{r}");
    assert_eq!(fixed[0]["gone"].as_array().map(Vec::len), Some(1), "{r}");
}

/// Without `review` a check says what it said before there were reviews: of several saved contacts
/// that cover a pair, the first saved counts. A review names the one its decision is.
#[test]
fn a_check_without_review_names_the_contact_saved_first() {
    let mut s = Session::default();
    let k = run(&mut s, "component.create", json!({"name": "K"}))["occurrence"].as_u64().unwrap();
    cube(&mut s, "KB", 10.0, [0.0, 0.0, 5.0]);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": "K:1", "b": "Plate", "reason": "all of it"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": "KB", "b": "Plate", "reason": "press fit"}));
    let check = |s: &mut Session, review: bool| run(s, "inspect.clearance", json!({"clearance": 0.5, "review": review}))["intended"][0].clone();
    let (plain, reviewed) = (check(&mut s, false), check(&mut s, true));
    assert_eq!((&plain["reason"], &plain["saved"]["a"]), (&json!("all of it"), &json!({"occurrence": k})), "{plain}");
    let r = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(r["interferences"][0]["intent"], "intended: declared (all of it)", "{r}");
    assert_eq!((&reviewed["reason"], &reviewed["saved"]["a"]), (&json!("press fit"), &json!({"body": "KB"})), "{reviewed}");
    assert_eq!(reviewed["review"]["reason"], "press fit", "{reviewed}");

    // A pair to deal with counts over the contact of the whole part, in both.
    set(&mut s, "KB", "Plate", "to_fix", "too deep");
    assert_eq!((check(&mut s, false), check(&mut s, true)), (Value::Null, Value::Null));
}

/// A setting given as `null` is one left out: the saved check's counts. `skip_within: null` alone
/// says something, that no pair is skipped.
#[test]
fn a_review_takes_null_for_a_setting_left_out() {
    let mut s = clash_on_a_plate();
    cube(&mut s, "Lid", 10.0, [0.0, 0.0, 10.3]);
    let settings = json!({"clearance": 0.5, "min_volume": 2, "tolerance": 0.001, "envelopes": true, "ignore_thread_engagement": true});
    run(&mut s, "assembly.clash_review.save_check", settings.clone());
    let left_out = reviewed_with(&mut s, json!({}));
    assert_eq!(left_out["review"]["counts"]["open"], 2, "{left_out}");
    let null: serde_json::Map<String, Value> = settings.as_object().unwrap().keys().map(|k| (k.clone(), Value::Null)).collect();
    assert_eq!(reviewed_with(&mut s, Value::Object(null.clone())), left_out);
    let saved = run(&mut s, "assembly.clash_review.save_check", Value::Object(null))["check"].clone();
    for (key, value) in settings.as_object().unwrap() {
        assert_eq!(saved[key].as_f64(), value.as_f64(), "{key}: {saved}");
        assert_eq!(saved[key].as_bool(), value.as_bool(), "{key}: {saved}");
    }

    // Two bodies of one component.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "K"}));
    cube(&mut s, "One", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Two", 10.0, [5.0, 0.0, 0.0]);
    run(&mut s, "assembly.clash_review.save_check", json!({"skip_within": "occurrence"}));
    assert_eq!(reviewed_with(&mut s, json!({}))["overlaps"], json!([]));
    assert_eq!(reviewed_with(&mut s, json!({"skip_within": null}))["overlaps"].as_array().map(Vec::len), Some(1));
}

fn reviewed_with(s: &mut Session, mut p: Value) -> Value {
    p["review"] = json!(true);
    steady(run(s, "inspect.clearance", p))
}

/// Whatever settings a check takes, the design it is saved in opens again with them.
#[test]
fn the_limits_of_a_saved_check_open_again() {
    let dir = std::env::temp_dir().join(format!("solidcraft-clash-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("limits.sc");
    let mut s = clash_on_a_plate();
    let kept = s.doc.to_json();
    for too_much in [1e9, 2e9, 1e300] {
        let e = s.execute("assembly.clash_review.save_check", &json!({"min_volume": too_much})).unwrap_err().to_string();
        assert!(e.contains("below 1e9"), "{e}");
    }
    assert_eq!(s.doc.to_json(), kept);
    for (min_volume, tolerance) in [(1e9_f64.next_down(), 1.0), (0.1 + 0.2, f64::MIN_POSITIVE), (0.0, 0.0), (5e-324, 5e-324)] {
        run(&mut s, "assembly.clash_review.save_check", json!({"clearance": 0.5, "min_volume": min_volume, "tolerance": tolerance}));
        run(&mut s, "file.save", json!({"path": path}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        let check = opened.doc.assembly.clash_review.check.clone().unwrap();
        assert_eq!((check.min_volume, check.tolerance), (min_volume, tolerance));
        assert_eq!(opened.doc.assembly.clash_review, s.doc.assembly.clash_review);
        reviewed(&mut opened);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A review with no intended contacts must follow the placements on delete too.
#[test]
fn deleted_placement_keeps_its_review_without_intended_contacts() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name": "K"}))["occurrence"].as_u64().unwrap();
    cube(&mut s, "KB", 10.0, [0.0, 0.0, 5.0]);
    run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    set(&mut s, "KB", "Plate", "to_fix", "too deep");
    set(&mut s, "KB (K:2)", "Plate", "open", "check fit");
    save_check(&mut s);
    let before = run(&mut s, "assembly.clash_review.list", json!({}));

    run(&mut s, "selection.delete", json!({"occurrences": [first]}));
    let r = reviewed(&mut s);
    let gone = &r["review"]["fixed"][0];
    assert_eq!((&gone["gone"], &gone["decision"], &gone["reason"]), (&json!(["KB"]), &json!("to_fix"), &json!("too deep")), "{r}");
    let (is, left) = state_of(&r, "KB", "Plate");
    assert_eq!((is.as_str(), &left["reason"]), ("open", &json!("check fit")), "{r}");
    let list = run(&mut s, "assembly.clash_review.list", json!({}));
    let rows = &list["decisions"];
    assert_eq!((&rows[0]["a"]["body"], &rows[0]["a"]["found"]), (&json!("KB"), &json!(false)), "{list}");
    assert_eq!((&rows[1]["a"]["body"], &rows[1]["a"]["found"]), (&json!("KB"), &json!(true)), "{list}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "assembly.clash_review.list", json!({})), before);
}

/// Two copies of one part keep separate decisions, also when the first is deleted and its name
/// goes to the second. A decision for the two bodies counts over one for the whole part.
#[test]
fn two_copies_of_a_part_keep_separate_decisions() {
    let mut s = Session::default();
    let k1 = run(&mut s, "component.create", json!({"name": "K"}))["occurrence"].as_u64().unwrap();
    cube(&mut s, "KB", 10.0, [0.0, 0.0, 5.0]);
    let k2 = run(&mut s, "occurrence.copy", json!({"occurrence": k1}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": k2, "translate": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    let r = reviewed(&mut s);
    assert_eq!(r["review"]["counts"]["new"], 2, "{r}");
    set(&mut s, "KB", "Plate", "accepted", "press fit");
    set(&mut s, "KB (K:2)", "Plate", "to_fix", "too deep");
    save_check(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": k2, "translate": [5, 0, 0]}));
    let r = reviewed(&mut s);
    assert_eq!(state(&r, "KB", "Plate"), "accepted", "{r}");
    let (is, second) = state_of(&r, "KB (K:2)", "Plate");
    assert_eq!((is.as_str(), &second["decision"], &second["reason"]), ("changed", &json!("to_fix"), &json!("too deep")), "{r}");
    run(&mut s, "edit.undo", json!({}));

    // The first copy goes, and the second is called `KB` from now on.
    run(&mut s, "selection.delete", json!({"occurrences": [k1]}));
    assert!(s.world_state().unwrap().body("KB").is_some_and(|_| s.world_state().unwrap().body("KB (K:2)").is_none()));
    let r = reviewed(&mut s);
    let (is, left) = state_of(&r, "KB", "Plate");
    assert_eq!((is.as_str(), &left["reason"]), ("to_fix", &json!("too deep")), "{r}");
    let gone = &r["review"]["fixed"][0];
    assert_eq!((&gone["gone"], &gone["reason"]), (&json!(["KB"]), &json!("press fit")), "{r}");
    save_check(&mut s);
    let r = reviewed(&mut s);
    assert_eq!((state_of(&r, "KB", "Plate").1["reason"].clone(), &r["review"]["fixed"]), (json!("too deep"), &json!([])), "{r}");
    assert_eq!(r["intended"], Value::Null, "the deleted copy's press fit is not the other's: {r}");

    // The whole part accepted, the one body of it still to be fixed.
    set(&mut s, "K:2", "Plate", "accepted", "all of it");
    assert_eq!(state(&reviewed(&mut s), "KB", "Plate"), "to_fix");
    run(&mut s, "assembly.clash_review.set", json!({"a": "KB", "b": "Plate", "state": "accepted", "reason": "this one too"}));
    assert_eq!(state(&reviewed(&mut s), "KB", "Plate"), "accepted");
}

/// A finding is fixed only when the pair was measured clear. A suppressed body, one whose feature
/// fails, a check of other bodies, a mesh in its place and a check that was stopped fix nothing,
/// and saving such a check keeps the finding.
#[test]
fn a_finding_that_was_not_measured_is_never_fixed() {
    struct Cancelled;
    impl solidcraft_kernel::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let mut s = clash_on_a_plate();
    cube(&mut s, "Far", 10.0, [200.0, 0.0, 0.0]);
    set(&mut s, "Clash", "Plate", "accepted", "press fit");
    save_check(&mut s);
    let not_checked = |r: &Value, why: &str| {
        let (is, row) = state_of(r, "Clash", "Plate");
        assert_eq!(is, "not_checked", "{r}");
        assert!(row["why"].as_str().is_some_and(|w| w.contains(why)), "{why}: {row}");
        assert_eq!((&row["decision"], &r["review"]["counts"]["fixed"]), (&json!("accepted"), &json!(0)), "{r}");
    };
    not_checked(&run(&mut s, "inspect.clearance", json!({"bodies": ["Clash"], "against": ["Far"], "review": true})), "leaves the pair out");
    let coarse = run(&mut s, "inspect.clearance", json!({"min_volume": 600, "review": true, "clearance": 0.5}));
    assert_eq!(
        (&coarse["intended"][0]["distance_mm"], state(&coarse, "Clash", "Plate")),
        (&json!(0.0), "accepted".into()),
        "contact to it: {coarse}"
    );
    run(&mut s, "assembly.clash_review.set", json!({"a": "Clash", "b": "Plate", "state": "accepted", "clearance": 0}));
    not_checked(&run(&mut s, "inspect.clearance", json!({"min_volume": 600, "review": true, "clearance": 0})), "least volume");
    run(&mut s, "edit.undo", json!({}));

    run(&mut s, "timeline.suppress", json!({"feature": "ClashBox", "suppressed": true}));
    not_checked(&reviewed(&mut s), "suppressed");
    let saved = save_check(&mut s);
    assert_eq!((&saved["counts"]["not_checked"], &saved["check"]["findings"]), (&json!(1), &json!(1)), "{saved}");
    run(&mut s, "timeline.suppress", json!({"feature": "ClashBox", "suppressed": false}));
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "accepted", "kept through a check that could not see it");

    // Stopped while it measures: the pair moved, so nothing of it is known from before.
    slide(&mut s, "Clash", [-3.0, 0.0, 0.0]);
    let p = json!({"clearance": 0.5, "review": true});
    let stopped = solidcraft_kernel::watch::watching(std::sync::Arc::new(Cancelled), || super::check_clearance(&mut s, &p)).unwrap();
    assert_eq!(state(&stopped, "Clash", "Plate"), "not_checked", "{stopped}");

    // Stopped by the user: no reply, and nothing saved.
    let before = s.doc.clone();
    let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let e = solidcraft_doc::progress::watch(progress, || s.execute("assembly.clash_review.save_check", &json!({"clearance": 0.5})));
    assert!(matches!(e, Err(crate::EngineError::Cancelled(_))), "{e:?}");
    assert_eq!(s.doc, before);
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "changed");
}

/// Saving a check, and a decision, is one undo step each, and reading leaves none.
#[test]
fn saving_is_one_undo_step_and_reviewing_none() {
    let mut s = clash_on_a_plate();
    let none = s.doc.clone();
    set(&mut s, "Clash", "Plate", "to_fix", "too deep");
    let decided = s.doc.clone();
    save_check(&mut s);
    let saved = s.doc.clone();
    reviewed(&mut s);
    run(&mut s, "assembly.clash_review.list", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly, decided.assembly);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly, none.assembly);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.assembly, saved.assembly);
}

/// Calls that say nothing sensible are refused and change nothing, and what a damaged design file
/// says about a review is no reason to fail.
#[test]
fn bad_review_calls_and_damaged_reviews_do_no_harm() {
    use solidcraft_doc::clash_review::{ClashDecision, MAX_CLASHES, Undone};
    use solidcraft_doc::motion::ContactSide;
    let mut s = clash_on_a_plate();
    let before = s.doc.clone();
    let cmd = "assembly.clash_review.set";
    for (cmd, p, says) in [
        (cmd, json!({"a": "Clash", "b": "Plate"}), "state"),
        (cmd, json!({"a": "Clash", "b": "Plate", "state": "fixed"}), "state"),
        (cmd, json!({"a": "Clash", "b": "Plate", "state": 3}), "state"),
        (cmd, json!({"a": "Clash", "b": "Plate", "state": "accepted"}), "reason"),
        (cmd, json!({"a": "Clash", "b": "Plate", "state": "accepted", "reason": " "}), "reason"),
        (cmd, json!({"a": "Clash", "b": "Plate", "state": "to_fix", "reason": "ü".repeat(501)}), "500"),
        (cmd, json!({"a": "Clash", "b": "Plate", "state": "to_fix", "clearance": -1}), "clearance"),
        (cmd, json!({"a": "Clash", "b": "Clash", "state": "open"}), "same part"),
        (cmd, json!({"a": "Clash", "b": "Nope", "state": "to_fix"}), "Nope"),
        (cmd, json!({"a": "Clash", "b": "Nope", "state": "open"}), "Nope"),
        (cmd, json!({"a": "Clash", "state": "to_fix"}), "`b`"),
        (cmd, json!({"a": [], "b": {}, "state": "open"}), "`a`"),
        ("assembly.clash_review.save_check", json!({"clearance": 1e300}), "clearance"),
        ("assembly.clash_review.save_check", json!({"min_volume": "x"}), "min_volume"),
        ("assembly.clash_review.save_check", json!({"skip_within": "body"}), "skip_within"),
        ("inspect.clearance", json!({"review": "yes"}), "review"),
    ] {
        let e = s.execute(cmd, &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(says), "{cmd} {p}: {e}");
        assert_eq!(s.doc, before, "{p}");
    }

    save_check(&mut s);
    let good = serde_json::to_value(&s.doc.assembly.clash_review).unwrap();
    let mut bad = good.clone();
    bad["check"] = json!({"clearance": -1e300, "min_volume": 1e300, "tolerance": 7, "skip_within": "x".repeat(99), "configuration": "gone"});
    let odd = json!({"volume": 0, "center": [1e308, -1e308, 0], "origin": [1e308, 0, 0], "axes": [[0, 0, 0], [1e300, 0, 0]]});
    let mut finding = good["findings"][0].clone();
    finding["a"]["stands"] = odd.clone();
    let mut twice = finding.clone();
    twice["a"] = json!({"body": "", "feature": u64::MAX, "path": [u64::MAX, 0], "stands": odd});
    let mut own = finding.clone();
    own["b"] = own["a"].clone();
    bad["findings"] = json!([finding.clone(), finding, twice, own]);
    bad["decisions"] = json!([{"a": {"gone_body": "Plate"}, "b": {"occurrence": u64::MAX}, "state": "open"}, {"a": {"body": "Clash"}, "b": {"body": "Clash"}, "state": "to_fix"}]);
    s.doc_mut().assembly.clash_review = serde_json::from_value(bad).unwrap();
    let r = reviewed(&mut s);
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(1), "{r}");
    save_check(&mut s);
    assert_eq!(state(&reviewed(&mut s), "Clash", "Plate"), "open");

    let full = |k: usize| ClashDecision { a: ContactSide::GoneBody(k.to_string()), b: ContactSide::Occurrence(7), state: Undone::Open, reason: None };
    s.doc_mut().assembly.clash_review.decisions = (0..MAX_CLASHES).map(full).collect();
    let e = s.execute(cmd, &json!({"a": "Clash", "b": "Plate", "state": "to_fix"})).unwrap_err().to_string();
    assert!(e.contains("at most 10000"), "{e}");
    assert_eq!(s.doc.assembly.clash_review.decisions.len(), MAX_CLASHES);
}

/// #27102: a ball in a socket of almost its radius. A 30 x 30 x 12 box with its top on Z 0 has a
/// radius 10 bowl cut at the origin; a ball of radius r sits in it, its centre off the bowl's by
/// 0.05 + (10 - r) - gap along (3, 0, -4) / 5. The two are nearest along the line through their
/// centres, so the gap is 10 - r less the centres' distance: each case's `gap`.
#[test]
fn a_ball_in_its_socket_reports_the_gap_between_them() {
    for (r, gap) in [(9.9, 0.05), (9.9, 0.01), (9.9, 0.005), (9.5, 0.05), (9.0, 0.05), (5.0, 0.05)] {
        let off = 10.0 - r - gap;
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 12, "corner": [-15, -15, -12], "body_name": "Socket"}));
        run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "operation": "cut"}));
        let centre = [off * 0.6, 0.0, -off * 0.8];
        run(&mut s, "solid.sphere", json!({"radius": r, "center": centre, "operation": "new", "body_name": "Ball"}));
        let c = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
        let near = &c["near"][0];
        assert!((f(&near["distance_mm"]) - gap).abs() < 1e-6, "r {r}, gap {gap}: {c}");
    }
}

/// #27102 too: two cylinders of radius 5 side by side, nearest along the line x = 5 + gap / 2,
/// y = 0. Touching, they read 0.0020 before, at points 1.15° round from that line.
#[test]
fn two_cylinders_side_by_side_report_the_gap_between_them() {
    for gap in [0.0, 0.001, 0.5] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [0, 0, 0], "axis": [0, 0, 1], "operation": "new", "body_name": "A"}));
        let b = json!({"radius": 5, "height": 20, "base": [10.0 + gap, 0, 0], "axis": [0, 0, 1], "operation": "new", "body_name": "B"});
        run(&mut s, "solid.cylinder", b);
        let c = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
        assert!((f(&c["near"][0]["distance_mm"]) - gap).abs() < 1e-6, "gap {gap}: {c}");
    }
}
