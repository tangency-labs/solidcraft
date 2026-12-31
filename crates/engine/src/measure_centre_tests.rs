//! Measure on holes, circles, arcs and slots (#1392): centre-to-centre and axis-to-edge
//! distances with the closest and farthest listed too, diameters and radii, slot sizes. Every
//! expected value is worked out by hand from the part's dimensions.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;

use crate::{MeasureDrawing, Reading, Sel, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn close(v: &Value, want: f64, tol: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() <= tol)
}

/// A 60 × 40 × 10 plate with a Ø6 hole at (15, 20) and a Ø8 hole at (45, 20).
fn plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"}));
    run(s, "solid.cylinder", json!({"radius": 4, "height": 12, "base": [45, 20, -1], "operation": "cut"}));
}

fn body(s: &Session) -> String {
    s.model.state().bodies.first().unwrap().name.clone()
}

/// The cylindrical face of radius `r`, as a pick.
fn hole(s: &Session, r: f64) -> Value {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let n = m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap();
    let f = (0..n)
        .find(|&f| matches!(solidcraft_kernel::face_surface(&b.body, f), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - r).abs() < 1e-6))
        .unwrap_or_else(|| panic!("no hole of radius {r}"));
    let p = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf as usize == f).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    json!({"type": "face", "body": b.name, "index": f, "point": p})
}

/// The planar face all of whose points satisfy `on`, as a pick.
fn flat(s: &Session, on: impl Fn(Vec3) -> bool) -> Value {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let n = m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap();
    let f = (0..n)
        .find(|&f| {
            let tris: Vec<_> = m.triangles.iter().zip(&m.tri_face).filter(|(_, tf)| **tf as usize == f).filter_map(|(t, _)| m.tri(t)).collect();
            !tris.is_empty() && tris.iter().all(|t| t.iter().all(|p| on(*p)))
        })
        .unwrap();
    let p = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf as usize == f).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    json!({"type": "face", "body": b.name, "index": f, "point": p})
}

/// The mesh edge all of whose points satisfy `on`, as a pick.
fn edge(s: &Session, on: impl Fn(Vec3) -> bool) -> Value {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let i = m.edges.iter().position(|e| e.iter().all(|p| on(*p))).expect("edge");
    let e = &m.edges[i];
    json!({"type": "edge", "body": b.name, "index": i, "point": e[e.len() / 2]})
}

/// The point a result has under `key`.
fn at(r: &Value, key: &str) -> Vec3 {
    let k = |i: usize| r[key][i].as_f64().unwrap_or(f64::NAN);
    Vec3::new(k(0), k(1), k(2))
}

fn measure(s: &mut Session, items: Vec<Value>) -> Value {
    run(s, "inspect.measure", json!({ "items": items }))
}

/// Curves drawn in a 3D sketch measure as a 2D sketch's do (#14051): a line its length, an arc
/// its radius, angle and arc length. The line (0, 0, 0)–(24, 0, 0) is 24 long, the next one on to
/// (24, 5, 12) is √(5² + 12²) = 13; the arc runs a quarter turn of radius 5 about (0, 10, 0) in the
/// plane y = 10, so it is 5 · π/2 long.
#[test]
fn curves_drawn_in_a_3d_sketch_measure_like_sketch_curves() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let lines = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [24, 0, 0], [24, 5, 12]]}));
    let h = std::f64::consts::FRAC_1_SQRT_2 * 5.0;
    let arc = run(&mut s, "sketch.arc3d", json!({"start": [5, 10, 0], "through": [h, 10, h], "end": [0, 10, 5]}));
    let sketch = run(&mut s, "sketch.finish", json!({}))["sketch"].as_u64().unwrap_or(1);
    let wire = |v: &Value, i: usize| v["created"]["wires"][i].as_str().unwrap_or_default().to_string();
    let curve = |id: &str| json!({"type": "sketch_curve", "id": id, "sketch": sketch});
    let (first, second, quarter) = (wire(&lines, 0), wire(&lines, 1), wire(&arc, 0));

    // One curve's sizes are its item's.
    let item = |s: &mut Session, pick: Value| measure(s, vec![pick])["items"][0].clone();
    let one = item(&mut s, curve(&first));
    assert!(close(&one["length_mm"], 24.0, 1e-9), "{one}");
    let two = item(&mut s, curve(&second));
    assert!(close(&two["length_mm"], 13.0, 1e-9), "{two}");
    let round = item(&mut s, curve(&quarter));
    assert!(close(&round["radius"], 5.0, 1e-9) && close(&round["angle_deg"], 90.0, 1e-6), "{round}");
    assert!(close(&round["arc_length"], 5.0 * PI / 2.0, 1e-6) && close(&round["length_mm"], 5.0 * PI / 2.0, 1e-6), "{round}");
    // Without a sketch named, the lines are found in the sketch that holds them.
    let found = item(&mut s, json!({"type": "sketch_curve", "id": first}));
    assert!(close(&found["length_mm"], 24.0, 1e-9), "{found}");
}

#[test]
fn connected_lines_measure_the_corner_regardless_of_endpoint_or_selection_order() {
    // cos(angle) = -3/5: the corner is 126.869898°, not its 53.130102° supplement.
    for (end, want) in [
        ([-24.0, 32.0], (-0.6f64).det_acos().to_degrees()),
        ([24.0, 32.0], 0.6f64.det_acos().to_degrees()),
        ([0.0, 40.0], 90.0),
        ([-40.0, 0.0], 180.0),
    ] {
        for reverse_a in [false, true] {
            for reverse_b in [false, true] {
                let mut s = Session::default();
                run(&mut s, "sketch.create", json!({"plane": "XY"}));
                let mut a = [[0.0, 0.0], [40.0, 0.0]];
                let mut b = [[0.0, 0.0], end];
                if reverse_a {
                    a.reverse();
                }
                if reverse_b {
                    b.reverse();
                }
                run(&mut s, "sketch.line", json!({"points": a}));
                run(&mut s, "sketch.line", json!({"points": b}));
                let (a, b) = (json!({"type": "sketch_curve", "id": "l1"}), json!({"type": "sketch_curve", "id": "l2"}));
                for items in [vec![a.clone(), b.clone()], vec![b, a]] {
                    let r = measure(&mut s, items);
                    assert!(close(&r["angle_deg"], want, 1e-8), "{reverse_a} {reverse_b}: {r}");
                }
            }
        }
    }
}

#[test]
fn solid_edges_measure_the_obtuse_corner() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [0, 0], [-24, 32]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let a = edge(&s, |p| p.z.abs() < 1e-8 && p.y.abs() < 1e-8);
    let b = edge(&s, |p| p.z.abs() < 1e-8 && (4.0 * p.x + 3.0 * p.y).abs() < 1e-8);
    for items in [vec![a.clone(), b.clone()], vec![b, a]] {
        let r = measure(&mut s, items);
        assert!(close(&r["angle_deg"], (-0.6f64).det_acos().to_degrees(), 1e-8), "{r}");
    }
}

/// A face or edge named by body and index alone measures as it does with a point on it (#14011).
#[test]
fn faces_and_edges_measure_by_index_without_a_point() {
    let mut s = Session::default();
    plate(&mut s);
    let strip = |mut v: Value| {
        v.as_object_mut().unwrap().remove("point");
        v
    };
    let (a, b) = (hole(&s, 3.0), hole(&s, 4.0));
    let r = measure(&mut s, vec![strip(a.clone()), strip(b.clone())]);
    assert!(close(&r["center_distance"], 30.0, 1e-9) && close(&r["min"], 23.0, 1e-9), "{r}");
    assert_eq!(r, measure(&mut s, vec![a, b]));
    let top = flat(&s, |p| (p.z - 10.0).abs() < 1e-9);
    let r = measure(&mut s, vec![strip(top.clone())]);
    assert!(r["items"][0]["planar"] == true && r["items"][0]["area_mm2"].as_f64().is_some_and(|a| a > 2300.0 && a < 2400.0), "{r}");
    assert_eq!(r, measure(&mut s, vec![top]));
    let e = edge(&s, |p| p.z.abs() < 1e-9 && p.y.abs() < 1e-9);
    let r = measure(&mut s, vec![strip(e.clone())]);
    assert!(close(&r["items"][0]["length_mm"], 60.0, 1e-9), "{r}");
    assert_eq!(r, measure(&mut s, vec![e]));
    // Neither a point nor an index, or an index the body doesn't have, is refused, not a panic.
    let name = body(&s);
    for bad in [
        json!({"type": "face", "body": name}),
        json!({"type": "face", "body": name, "index": 9999}),
        json!({"type": "edge", "body": name, "index": 9999}),
    ] {
        assert!(s.execute("inspect.measure", &json!({"items": [bad]})).is_err(), "{bad}");
    }
}

/// An edge and a face, or an edge and a plane, measure the angle between the edge and the face's
/// plane: 0° for an edge that runs along it, 90° for one square to it, and the slope's own angle
/// for a slope, in either order. It was the angle to the face's normal: an edge lying in a face
/// read 90°.
#[test]
fn an_edge_and_a_face_measure_the_angle_between_the_edge_and_the_faces_plane() {
    let mut s = Session::default();
    // A wedge 40 long and 30 high under a 3-4-5 slope, extruded 10 deep along Z.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    // The face on y = 0 and the one on z = 0.
    let floor = flat(&s, |p| p.y.abs() < 1e-9);
    let base = flat(&s, |p| p.z.abs() < 1e-9);
    // On z = 0: the edge along X, the edge along Y and the slope; and the edge along Z at the origin.
    let along_x = edge(&s, |p| p.z.abs() < 1e-9 && p.y.abs() < 1e-9);
    let along_y = edge(&s, |p| p.z.abs() < 1e-9 && p.x.abs() < 1e-9);
    let slope = edge(&s, |p| p.z.abs() < 1e-9 && (3.0 * p.x + 4.0 * p.y - 120.0).abs() < 1e-9);
    let along_z = edge(&s, |p| p.x.abs() < 1e-9 && p.y.abs() < 1e-9);
    let xz = json!({"type": "plane", "name": "XZ"});
    // The slope rises 30 over 40: atan(3/4) from y = 0.
    let rise = 0.75f64.det_atan().to_degrees();
    for (face, line, want) in [
        (&floor, &along_x, 0.0),
        (&floor, &along_y, 90.0),
        (&floor, &slope, rise),
        (&floor, &along_z, 0.0),
        (&base, &along_x, 0.0),
        (&base, &along_y, 0.0),
        (&base, &slope, 0.0),
        (&base, &along_z, 90.0),
        (&xz, &along_x, 0.0),
        (&xz, &along_y, 90.0),
        (&xz, &slope, rise),
        (&xz, &along_z, 0.0),
    ] {
        for items in [vec![face.clone(), line.clone()], vec![line.clone(), face.clone()]] {
            let r = measure(&mut s, items);
            assert!(close(&r["angle_deg"], want, 1e-8), "{face} {line}: {r}");
        }
    }
}

#[test]
fn separate_and_duplicate_lines_keep_the_undirected_angle() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [-24, 42]]}));
    let (a, b) = (json!({"type": "sketch_curve", "id": "l1"}), json!({"type": "sketch_curve", "id": "l2"}));
    let r = measure(&mut s, vec![a.clone(), b]);
    assert!(close(&r["angle_deg"], 0.6f64.det_acos().to_degrees(), 1e-8), "{r}");
    let r = measure(&mut s, vec![a.clone(), a]);
    assert!(close(&r["angle_deg"], 0.0, 1e-8), "{r}");
}

#[test]
fn two_holes_measure_centre_to_centre_with_min_and_max() {
    let mut s = Session::default();
    plate(&mut s);
    let (a, b) = (hole(&s, 3.0), hole(&s, 4.0));
    let r = measure(&mut s, vec![a.clone(), b.clone()]);
    assert!(close(&r["center_distance"], 30.0, 1e-9), "{r}");
    assert!(close(&r["min"], 30.0 - 3.0 - 4.0, 1e-9), "{r}");
    assert!(close(&r["max"], (37.0f64).det_hypot(10.0), 1e-9), "{r}");
    assert_eq!(r["measure"], "center");
    // Backward compatible: the closest distance is still `distance_mm`, with its points.
    assert!(close(&r["distance_mm"], 23.0, 1e-9) && r["from"].is_array() && r["to"].is_array(), "{r}");
    // The centre line runs between the two axes, square to them.
    let (f, t) = (&r["center_from"], &r["center_to"]);
    assert!(close(&f[0], 15.0, 1e-9) && close(&f[1], 20.0, 1e-9) && close(&t[0], 45.0, 1e-9) && close(&t[1], 20.0, 1e-9), "{r}");
    assert!(close(&f[2], t[2].as_f64().unwrap(), 1e-9), "{r}");
    // Each hole: Ø, R and circumference.
    assert!(close(&r["items"][0]["diameter"], 6.0, 1e-9) && close(&r["items"][0]["radius"], 3.0, 1e-9), "{r}");
    assert!(close(&r["items"][1]["circumference"], 8.0 * PI, 1e-9), "{r}");
    // The two rims on the top face: the same centres, the rims' gap and span.
    let rim = |c: f64, rr: f64| move |p: Vec3| (p.z - 10.0).abs() < 1e-6 && ((p - Vec3::new(c, 20.0, 10.0)).len() - rr).abs() < 1e-6;
    let (ea, eb) = (edge(&s, rim(15.0, 3.0)), edge(&s, rim(45.0, 4.0)));
    let r = measure(&mut s, vec![ea.clone(), eb]);
    assert!(close(&r["center_distance"], 30.0, 1e-9) && close(&r["min"], 23.0, 1e-9) && close(&r["max"], 37.0, 1e-9), "{r}");
    // The far sides of the two, on the line through their centres (#41441).
    let (from, to) = (at(&r, "max_from"), at(&r, "max_to"));
    assert!(from.dist(Vec3::new(12.0, 20.0, 10.0)) < 1e-9 && to.dist(Vec3::new(49.0, 20.0, 10.0)) < 1e-9, "{r}");
    // One rim: Ø, R and circumference first-class.
    let r = measure(&mut s, vec![ea]);
    assert!(close(&r["diameter"], 6.0, 1e-9) && close(&r["radius"], 3.0, 1e-9) && close(&r["circumference"], TAU * 3.0, 1e-9), "{r}");
    // Its length is its circumference, not the length of the polyline drawn for it (#9086).
    assert!(close(&r["items"][0]["length_mm"], TAU * 3.0, 1e-9), "{r}");
    assert_eq!(r["items"][0]["round"], "circle", "{r}");
}

/// A measured pair's length, ends and components along the axes are of one geometry (#41441), also
/// with the two exchanged. Circles of radius 3 and 5 with their centres (30, 40), 50, apart: the
/// nearest points (1.8, 2.4) and (27, 36), 42 apart, the farthest (-1.8, -2.4) and (33, 44), 58.
/// Radii 4 and 6, centres (20, 21), 29, apart: 19 and 39 along the same line. Radius 20 round
/// radius 5, centres (3, 4), 5, apart: 10 and 30. A point (7, 24), 25 from the centre of radius 3:
/// 22 and 28. A line 9 above the centre of radius 5, 40 to the left and 30 to the right: 4, and 5
/// more than √(40² + 9²) = 41; one 3 above it crosses it at (4, 3).
#[test]
fn circles_measure_from_the_points_their_distances_are_between() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let mut circle = |center: [f64; 2], radius: f64| {
        let made = run(&mut s, "sketch.circle.center", json!({"center": center, "radius": radius}));
        json!({"type": "sketch_curve", "id": made["curves"][0]})
    };
    let (origin, away) = (circle([0.0, 0.0], 3.0), circle([30.0, 40.0], 5.0));
    let (left, right) = (circle([100.0, 0.0], 4.0), circle([120.0, 21.0], 6.0));
    let (round, inside) = (circle([0.0, 200.0], 20.0), circle([3.0, 204.0], 5.0));
    let under = circle([0.0, 400.0], 5.0);
    let made = run(&mut s, "sketch.point", json!({"point": [7, 24]}));
    let point = json!({"type": "sketch_point", "id": made["created"]["points"][0]});
    let mut line = |y: f64| {
        let made = run(&mut s, "sketch.line", json!({"points": [[-40.0, 400.0 + y], [30.0, 400.0 + y]]}));
        json!({"type": "sketch_curve", "id": made["curves"][0]})
    };
    let (above, across) = (line(9.0), line(3.0));
    let along = |start: [f64; 2], way: [f64; 2], by: f64| [start[0] + way[0] * by, start[1] + way[1] * by];
    let (steep, flat, up) = ([0.6, 0.8], [20.0 / 29.0, 21.0 / 29.0], [0.28, 0.96]);
    let slant = [40.0 / 1609f64.sqrt(), -3.0 / 1609f64.sqrt()];
    let cases = [
        // (the two, near: from, to, length; far: from, to, length)
        (&origin, &away, ([1.8, 2.4], [27.0, 36.0], 42.0), ([-1.8, -2.4], [33.0, 44.0], 58.0)),
        (
            &left,
            &right,
            (along([100.0, 0.0], flat, 4.0), along([120.0, 21.0], flat, -6.0), 19.0),
            (along([100.0, 0.0], flat, -4.0), along([120.0, 21.0], flat, 6.0), 39.0),
        ),
        (
            &round,
            &inside,
            (along([0.0, 200.0], steep, 20.0), along([3.0, 204.0], steep, 5.0), 10.0),
            (along([0.0, 200.0], steep, -20.0), along([3.0, 204.0], steep, 5.0), 30.0),
        ),
        (&under, &above, ([0.0, 405.0], [0.0, 409.0], 4.0), (along([0.0, 400.0], [40.0 / 41.0, -9.0 / 41.0], 5.0), [-40.0, 409.0], 46.0)),
        (&under, &across, ([4.0, 403.0], [4.0, 403.0], 0.0), (along([0.0, 400.0], slant, 5.0), [-40.0, 403.0], 5.0 + 1609f64.sqrt())),
        (&origin, &point, (along([0.0, 0.0], up, 3.0), [7.0, 24.0], 22.0), (along([0.0, 0.0], up, -3.0), [7.0, 24.0], 28.0)),
    ];
    for (a, b, near, far) in cases {
        let (one, other) = (measure(&mut s, vec![a.clone(), b.clone()]), measure(&mut s, vec![b.clone(), a.clone()]));
        let sides = [(near, ["min", "from", "to", "delta"]), (far, ["max", "max_from", "max_to", "max_delta"])];
        for ((from, to, length), [value, start, end, delta]) in sides {
            for (r, from, to) in [(&one, from, to), (&other, to, from)] {
                assert!(close(&r[value], length, 1e-9), "{value}: {r}");
                for (k, (x, y)) in from.into_iter().zip(to).chain([(0.0, 0.0)]).enumerate() {
                    assert!(close(&r[start][k], x, 1e-9) && close(&r[end][k], y, 1e-9), "{value}: {r}");
                    assert!(close(&r[delta][k], y - x, 1e-9), "{value}: {r}");
                }
            }
        }
        assert_eq!(one["distance_mm"], one["min"]);
    }
}

/// Circles with no single nearest place: about one axis (radii 3 and 8: 5 and 11), crossing
/// (radii 10 and 17, centres 21 apart: they meet at (6, ±8), and reach 48), and touching (3 and
/// 7, centres (6, 8) apart: they meet at (1.8, 2.4)). Whichever place is named lies on both
/// circles, and exchanging the two exchanges it.
#[test]
fn circles_nearest_in_many_places_name_one_of_them() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let cases = [
        ([5.0, 7.0], 3.0, [5.0, 7.0], 8.0, 5.0, 11.0),
        ([0.0, 0.0], 10.0, [21.0, 0.0], 17.0, 0.0, 48.0),
        ([0.0, 0.0], 3.0, [6.0, 8.0], 7.0, 0.0, 20.0),
    ];
    for (ca, ra, cb, rb, min, max) in cases {
        let [a, b] = [(ca, ra), (cb, rb)].map(|(center, radius)| {
            let made = run(&mut s, "sketch.circle.center", json!({"center": center, "radius": radius}));
            json!({"type": "sketch_curve", "id": made["curves"][0]})
        });
        let (one, other) = (measure(&mut s, vec![a.clone(), b.clone()]), measure(&mut s, vec![b, a]));
        for (length, value, start, end) in [(min, "min", "from", "to"), (max, "max", "max_from", "max_to")] {
            let (from, to) = (at(&one, start), at(&one, end));
            assert!(close(&one[value], length, 1e-9) && (from.dist(to) - length).abs() < 1e-9, "{one}");
            let off = |p: Vec3, c: [f64; 2], r: f64| (p.dist(Vec3::new(c[0], c[1], 0.0)) - r).abs();
            assert!(off(from, ca, ra) < 1e-9 && off(to, cb, rb) < 1e-9, "{one}");
            assert!(from.dist(at(&other, end)) < 1e-7 && to.dist(at(&other, start)) < 1e-7, "{one}\n{other}");
        }
    }
}

/// Two circles of radius 3 about one axis, 9 above each other: 9 apart straight up, and at most
/// √(6² + 9²) across the axis. The places named are the same whichever circle is picked first.
#[test]
fn equal_circles_above_each_other_name_the_same_places_in_both_orders() {
    let mut s = Session::default();
    let [low, high] = [0, 9].map(|z| {
        let plane = json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let sketch = run(&mut s, "sketch.create", json!({ "plane": plane }))["sketch"].clone();
        let made = run(&mut s, "sketch.circle.center", json!({"center": [5, 7], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        json!({"type": "sketch_curve", "id": made["curves"][0], "sketch": sketch})
    });
    let (one, other) = (measure(&mut s, vec![low.clone(), high.clone()]), measure(&mut s, vec![high, low]));
    let (from, to) = (at(&one, "from"), at(&one, "to"));
    assert!(close(&one["min"], 9.0, 1e-9) && (to - from).dist(Vec3::new(0.0, 0.0, 9.0)) < 1e-9, "{one}");
    assert!(close(&one["max"], 117f64.sqrt(), 1e-9), "{one}");
    for (start, end) in [("from", "to"), ("max_from", "max_to")] {
        assert!(at(&one, start).dist(at(&other, end)) < 1e-7 && at(&one, end).dist(at(&other, start)) < 1e-7, "{one}\n{other}");
    }
}

/// An arc that ends before the places where its whole circle would be nearest and farthest is
/// measured where it is: of radius 5 about (30, 40) from 90° to 150°, against the circle of
/// radius 3 about the origin. Both places are its ends: (30 - 5 cos 30°, 42.5) and (30, 45).
#[test]
fn an_arc_measures_from_its_ends_where_its_circle_would_reach_further() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let circle = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}))["curves"][0].clone();
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [30, 40], "start": [30, 45], "sweep": 60}))["curves"][0].clone();
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": circle}), json!({"type": "sketch_curve", "id": arc})]);
    let (near, far) = (Vec3::new(30.0 - 5.0 * 30f64.to_radians().det_cos(), 42.5, 0.0), Vec3::new(30.0, 45.0, 0.0));
    assert!(at(&r, "to").dist(near) < 1e-9 && at(&r, "max_to").dist(far) < 1e-9, "{r}");
    // The circle is drawn with 128 chords, each at most 3 (1 - cos(π / 128)) < 0.001 inside it.
    assert!(close(&r["min"], near.len() - 3.0, 1e-3) && close(&r["max"], far.len() + 3.0, 1e-3), "{r}");
    assert!(close(&r["min"], at(&r, "from").dist(near), 1e-9) && close(&r["max"], at(&r, "max_from").dist(far), 1e-9), "{r}");
}

/// A curve or point drawn in a sketch of its own, on `plane`, as a pick.
fn drawn(s: &mut Session, plane: Value, command: &str, params: Value) -> Value {
    let sketch = run(s, "sketch.create", json!({ "plane": plane }))["sketch"].clone();
    let made = run(s, command, params);
    run(s, "sketch.finish", json!({}));
    if command == "sketch.point" {
        json!({"type": "sketch_point", "id": made["created"]["points"][0], "sketch": sketch})
    } else {
        json!({"type": "sketch_curve", "id": made["curves"][0], "sketch": sketch})
    }
}

/// A picked pair measured in both orders, the second result's ends exchanged: (length, from, to) of
/// the nearest points and of the farthest.
fn both_ways(s: &mut Session, a: &Value, b: &Value) -> [[(f64, Vec3, Vec3); 2]; 2] {
    let (one, other) = (measure(s, vec![a.clone(), b.clone()]), measure(s, vec![b.clone(), a.clone()]));
    let read = |r: &Value, value: &str, from: &str, to: &str| (r[value].as_f64().unwrap_or(f64::NAN), at(r, from), at(r, to));
    [
        [read(&one, "min", "from", "to"), read(&other, "min", "to", "from")],
        [read(&one, "max", "max_from", "max_to"), read(&other, "max", "max_to", "max_from")],
    ]
}

/// A face ends, so the point of its plane nearest a circle counts only where the face is. A face at
/// `y` from x = 1 to 2 and z = -1 to 1, and a circle of radius r about the origin, drawn flat: the
/// nearest is the face's edge at x = 1, √(1 + y²) - r, and the farthest a corner,
/// √((√(4 + y²) + r)² + 1). (Straight across it would be y - r and y + r.) A face from x = -5 to 5
/// is reached straight across: y - r.
#[test]
fn a_circle_measures_to_a_face_where_the_face_is() {
    for (r, y) in [(5.0, 9.0), (10.0, 12.0)] {
        let mut s = Session::default();
        for (name, x, length) in [("Narrow", 1, 1), ("Wide", -5, 10)] {
            run(&mut s, "solid.box", json!({"length": length, "width": 3, "height": 2, "corner": [x, y, -1], "operation": "new", "body_name": name}));
        }
        let circle = drawn(&mut s, json!("XY"), "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        let face = |name: &str, x: f64| json!({"type": "face", "body": name, "point": [x, y, 0]});
        let [near, far] = both_ways(&mut s, &circle, &face("Narrow", 1.5));
        let (near_by, far_by) = (1f64.det_hypot(y) - r, (2f64.det_hypot(y) + r).det_hypot(1.0));
        for (d, from, to) in near {
            // The circle is drawn with 128 chords: its corners are up to 0.01 further off.
            assert!((d - near_by).abs() < 0.01 && (d - from.dist(to)).abs() < 1e-9, "{d} for {near_by}");
            assert!((to.x - 1.0).abs() < 1e-9 && (to.y - y).abs() < 1e-9, "{to:?}");
        }
        for (d, from, to) in far {
            assert!((d - far_by).abs() < 0.01 && (d - from.dist(to)).abs() < 1e-9, "{d} for {far_by}");
            assert!((to.x - 2.0).abs() < 1e-9 && (to.y - y).abs() < 1e-9 && (to.z.abs() - 1.0).abs() < 1e-9, "{to:?}");
        }
        let [near, _] = both_ways(&mut s, &circle, &face("Wide", 1.5));
        for (d, from, to) in near {
            assert!((d - (y - r)).abs() < 1e-9, "{d}");
            assert!(from.dist(Vec3::new(0.0, r, 0.0)) < 1e-9 && to.dist(Vec3::new(0.0, y, 0.0)) < 1e-9, "{from:?} {to:?}");
        }
    }
}

/// A sketch profile ends too: a rectangle at y = 9, z = -1 to 1, against a circle of radius 5 about
/// the origin, drawn flat. From x = -1 to 1 it is reached straight across, 4 away, inside its
/// outline; from x = 1 to 2 at its near side or a corner there, √82 - 5 or more.
#[test]
fn a_circle_measures_to_a_profile_where_the_profile_is() {
    for (x, want) in [([-1, 1], 4.0), ([1, 2], 82f64.sqrt() - 5.0)] {
        let mut s = Session::default();
        let plane = json!({"origin": [0, 9, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]});
        let sketch = run(&mut s, "sketch.create", json!({ "plane": plane }))["sketch"].clone();
        let corners = json!([[x[0], -1], [x[1], -1], [x[1], 1], [x[0], 1]]);
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let circle = drawn(&mut s, json!("XY"), "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        let [near, _] = both_ways(&mut s, &circle, &json!({"type": "profile", "sketch": sketch, "index": 0}));
        for (d, from, to) in near {
            assert!((d - want).abs() < 1e-9 || (want > 4.0 && d >= want - 1e-9 && d < 4.3), "{d} for {want}");
            assert!((d - from.dist(to)).abs() < 1e-9, "{d} for {want}");
            assert!(to.x >= f64::from(x[0]) - 1e-9 && (to.y - 9.0).abs() < 1e-9, "{to:?}");
        }
    }
}

/// A whole circle square to a datum plane is as far from it as its exact nearest and farthest
/// points, which are no corners of the polyline drawn for it: radius 5 with its centre 40 from XZ,
/// drawn from the direction (0.6, 0.8), gives 35 and 45 at (30, 35) and (30, 45).
#[test]
fn a_circle_measures_to_a_datum_plane_from_its_exact_points() {
    let mut s = Session::default();
    let plane = json!({"origin": [30, 40, 0], "x_dir": [0.6, 0.8, 0], "y_dir": [-0.8, 0.6, 0]});
    let circle = drawn(&mut s, plane, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    let datum = json!({"type": "plane", "name": "XZ"});
    let r = measure(&mut s, vec![circle.clone(), datum.clone()]);
    assert!(r["closest_exact"].is_null() && r["closest_note"].is_null(), "{r}");
    let [near, far] = both_ways(&mut s, &circle, &datum);
    for (found, y) in [(near, 35.0), (far, 45.0)] {
        for (d, from, to) in found {
            assert!((d - y).abs() < 1e-9, "{d}");
            assert!(from.dist(Vec3::new(30.0, y, 0.0)) < 1e-9 && to.dist(Vec3::new(30.0, 0.0, 0.0)) < 1e-9, "{from:?} {to:?}");
        }
    }
}

/// Circles of radius 1000 whose planes lean 0.0000005 rad: straight above each other, 1 apart, the
/// second comes 0.0005 nearer where it leans down. Side by side, centres (2100, 2800) and 1 up, the
/// lean moves the near side by 0.0003 only, and the exact points stay: √(1500² + 1.0003²).
#[test]
fn circles_in_planes_that_lean_a_little_measure_to_the_low_side() {
    let mut s = Session::default();
    let lean = |origin: [i32; 3]| json!({"origin": origin, "x_dir": [1, 0, -5e-7], "y_dir": [0, 1, 0]});
    let mut circle = |plane: Value| drawn(&mut s, plane, "sketch.circle.center", json!({"center": [0, 0], "radius": 1000}));
    let (flat, above, beside) = (circle(json!("XY")), circle(lean([0, 0, 1])), circle(lean([2100, 2800, 1])));
    let [near, _] = both_ways(&mut s, &flat, &above);
    for (d, from, _) in near {
        assert!((d - 0.9995).abs() < 1e-6 && from.x > 999.0, "{d} {from:?}");
    }
    let [near, _] = both_ways(&mut s, &flat, &beside);
    for (d, from, _) in near {
        assert!((d - 1500f64.det_hypot(1.0003)).abs() < 1e-6 && from.dist(Vec3::new(600.0, 800.0, 0.0)) < 1e-3, "{d} {from:?}");
    }
}

/// An arc of radius 1000 that leaves out 0.00025 rad on either side of the x axis is measured from
/// its ends to a point on that axis, 2000 out, and as its whole circle where the arc runs: 1000 to
/// a point 2000 out along (0.28, 0.96).
#[test]
fn an_arc_almost_all_the_way_round_has_no_point_in_its_gap() {
    let mut s = Session::default();
    let gap = 0.00025f64;
    let end = Vec3::new(1000.0 * gap.det_cos(), 1000.0 * gap.det_sin(), 0.0);
    let arc = json!({"center": [0, 0], "start": [end.x, end.y], "sweep": (TAU - 2.0 * gap).to_degrees()});
    let arc = drawn(&mut s, json!("XY"), "sketch.arc.center_point", arc);
    let ahead = drawn(&mut s, json!("XY"), "sketch.point", json!({"point": [2000, 0]}));
    let aside = drawn(&mut s, json!("XY"), "sketch.point", json!({"point": [560, 1920]}));
    let [near, _] = both_ways(&mut s, &arc, &ahead);
    for (d, from, to) in near {
        assert!((from.y.abs() - end.y).abs() < 1e-6 && (d - end.dist(to)).abs() < 1e-6, "{d} {from:?}");
    }
    let [near, _] = both_ways(&mut s, &arc, &aside);
    for (d, from, _) in near {
        assert!((d - 1000.0).abs() < 1e-9 && from.dist(Vec3::new(280.0, 960.0, 0.0)) < 1e-6, "{d} {from:?}");
    }
}

/// A pin of radius 10 with a groove 2 wide along the side at y = -10: a circle of radius 5 beside
/// that, its centre 30 from the axis, is nearest one of the groove's edges at x = ±1, not the wall
/// that was cut away (15): √((30 - √99)² + 1) - 5. A circle of radius 3 about the pin's axis is 7
/// from the wall, at a place outside the groove.
#[test]
fn a_grooved_pin_has_no_wall_in_its_groove() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 3, "height": 12, "corner": [-1, -12, -1], "operation": "cut"}));
    let wall = hole(&s, 10.0);
    let level = json!({"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let beside = drawn(&mut s, level.clone(), "sketch.circle.center", json!({"center": [0, -30], "radius": 5}));
    let inside = drawn(&mut s, level, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    let want = (30.0 - 99f64.sqrt()).det_hypot(1.0) - 5.0;
    let [near, _] = both_ways(&mut s, &wall, &beside);
    for (d, from, _) in near {
        assert!((d - want).abs() < 0.01 && (from.x.abs() - 1.0).abs() < 0.01, "{d} for {want}: {from:?}");
    }
    let [near, _] = both_ways(&mut s, &wall, &inside);
    for (d, from, to) in near {
        assert!((d - 7.0).abs() < 1e-9 && (from.dist(to) - 7.0).abs() < 1e-9, "{d}");
        assert!(from.x.abs() > 1.0 - 1e-6 || from.y > 0.0, "{from:?}");
    }
}

/// A circle of radius 0.0001 on the edge of one of radius 10000 crosses it: 0 in both orders.
#[test]
fn a_tiny_circle_on_the_edge_of_a_huge_one_meets_it() {
    let mut s = Session::default();
    let huge = drawn(&mut s, json!("XY"), "sketch.circle.center", json!({"center": [0, 0], "radius": 10000}));
    let tiny = drawn(&mut s, json!("XY"), "sketch.circle.center", json!({"center": [10000, 0], "radius": 0.0001}));
    let [near, _] = both_ways(&mut s, &huge, &tiny);
    for (d, from, to) in near {
        assert!(d.abs() < 1e-9 && from.dist(to) < 1e-9 && (from.y.abs() - 1e-4).abs() < 1e-9, "{d} {from:?}");
    }
}

#[test]
fn elevated_cylinder_rims_measure_between_the_picked_circles_centres() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":10,"body_name":"A"}));
    run(&mut s, "solid.cylinder", json!({"base":[34,19,22],"radius":4,"height":10,"body_name":"B","operation":"new_body"}));
    let items: Vec<_> = s
        .model
        .state()
        .bodies
        .iter()
        .map(|b| {
            let z = if b.name == "A" { 10.0 } else { 32.0 };
            let m = b.mesh();
            let index = m.edges.iter().position(|e| e.len() > 2 && e.iter().all(|p| (p.z - z).abs() < 1e-9)).unwrap();
            let e = &m.edges[index];
            json!({"type":"edge","body":b.name,"index":index,"point":e[e.len()/2]})
        })
        .collect();
    assert_eq!(items.len(), 2);
    for picks in [items.clone(), items.into_iter().rev().collect()] {
        let r = measure(&mut s, picks);
        assert!(close(&r["center_distance"], 2001_f64.sqrt(), 1e-9), "{r}");
        for (endpoint, item) in [("center_from", 0), ("center_to", 1)] {
            for axis in 0..3 {
                assert!(close(&r[endpoint][axis], r["items"][item]["center"][axis].as_f64().unwrap(), 1e-9), "{r}");
            }
        }
        assert!((r["center_delta"][2].as_f64().unwrap().abs() - 22.0).abs() < 1e-9, "{r}");
        assert!(close(&r["min"], (1517_f64.sqrt() - 8.0).det_hypot(22.0), 1e-9), "{r}");
        assert!(close(&r["max"], (1517_f64.sqrt() + 8.0).det_hypot(22.0), 1e-9), "{r}");
    }
}

#[test]
fn an_elevated_circle_to_a_straight_edge_keeps_its_height_difference() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":68,"width":50,"height":6,"body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"base":[34,25,6],"radius":12,"height":14,"body_name":"Boss","operation":"new_body"}));
    let straight = edge(&s, |p| p.y.abs() < 1e-9 && (p.z - 6.0).abs() < 1e-9);
    let round = {
        let st = s.model.state();
        let b = st.bodies.iter().find(|b| b.name == "Boss").unwrap();
        let m = b.mesh();
        let index = m.edges.iter().position(|e| e.len() > 2 && e.iter().all(|p| (p.z - 20.0).abs() < 1e-9)).unwrap();
        let e = &m.edges[index];
        json!({"type":"edge","body":b.name,"index":index,"point":e[e.len()/2]})
    };
    for items in [vec![straight.clone(), round.clone()], vec![round, straight]] {
        let r = measure(&mut s, items);
        assert!(close(&r["center_distance"], 25_f64.det_hypot(14.0), 1e-9), "{r}");
        let (line, circle) = if r["items"][0]["round"] == "circle" { ("center_to", "center_from") } else { ("center_from", "center_to") };
        for (key, expected) in [(line, [34.0, 0.0, 6.0]), (circle, [34.0, 25.0, 20.0])] {
            for (axis, value) in expected.into_iter().enumerate() {
                assert!(close(&r[key][axis], value, 1e-9), "{r}");
            }
        }
        assert!((r["center_delta"][2].as_f64().unwrap().abs() - 14.0).abs() < 1e-9, "{r}");
        assert!(close(&r["min"], 13_f64.det_hypot(14.0), 1e-9), "{r}");
        assert!(close(&r["max"], (34_f64.det_hypot(25.0) + 12.0).det_hypot(14.0), 0.05), "{r}");
    }
}

#[test]
fn a_hole_to_the_plate_edge_and_side_measures_from_its_axis() {
    let mut s = Session::default();
    plate(&mut s);
    let a = hole(&s, 3.0);
    // The top front edge (y = 0, z = 10).
    let e = edge(&s, |p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
    let r = measure(&mut s, vec![a.clone(), e]);
    assert!(close(&r["center_distance"], 20.0, 1e-9), "{r}");
    assert!(close(&r["min"], 17.0, 1e-9), "{r}");
    assert!(r["max"].as_f64().unwrap() > 20.0, "{r}");
    // The front face (y = 0): axis to plane, the rim's nearest and farthest.
    let f = flat(&s, |p| p.y.abs() < 1e-9);
    let r = measure(&mut s, vec![f, a.clone()]);
    assert!(close(&r["center_distance"], 20.0, 1e-9) && close(&r["min"], 17.0, 1e-9), "{r}");
    // The face reaches past the hole: its far corners are farther than the rim's far side.
    assert!(r["max"].as_f64().unwrap() > 23.0, "{r}");
    // Picked plane first: the centre line still starts at the plane.
    assert!(close(&r["center_from"][1], 0.0, 1e-9) && close(&r["center_to"][1], 20.0, 1e-9), "{r}");
    // Two planes keep today's measure: no centre.
    let top = flat(&s, |p| (p.z - 10.0).abs() < 1e-9);
    let bottom = flat(&s, |p| p.z.abs() < 1e-9);
    let r = measure(&mut s, vec![top, bottom]);
    assert!(r.get("center_distance").is_none() && close(&r["distance_mm"], 10.0, 1e-9) && r["measure"] == "min", "{r}");
}

#[test]
fn sketch_circle_arc_and_slot() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let c = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}))["curves"][0].as_str().unwrap().to_string();
    let a =
        run(&mut s, "sketch.arc.center_point", json!({"center": [30, 0], "start": [34, 0], "sweep": 90}))["curves"][0].as_str().unwrap().to_string();
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": c})]);
    assert!(close(&r["diameter"], 10.0, 1e-9) && close(&r["radius"], 5.0, 1e-9) && close(&r["circumference"], 10.0 * PI, 1e-9), "{r}");
    assert!(close(&r["items"][0]["length_mm"], 10.0 * PI, 1e-9), "{r}");
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": a})]);
    assert!(close(&r["radius"], 4.0, 1e-9) && close(&r["diameter"], 8.0, 1e-9), "{r}");
    assert!(close(&r["angle_deg"], 90.0, 1e-9) && close(&r["arc_length"], 2.0 * PI, 1e-9), "{r}");
    assert!(close(&r["items"][0]["length_mm"], 2.0 * PI, 1e-9), "{r}");
    assert_eq!(r["items"][0]["round"], "arc");
    // Circle to arc: centre to centre.
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": c}), json!({"type": "sketch_curve", "id": a})]);
    assert!(close(&r["center_distance"], 30.0, 1e-9), "{r}");
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 40], "p1": [20, 40], "width": 6}));
    let sid = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let ss = st.sketch(sid).unwrap();
    let slot =
        ss.profiles.iter().position(|p| p.region.outer.segs.len() >= 4 && (p.area - (20.0 * 6.0 + PI * 9.0)).abs() < 1e-6).expect("slot profile");
    let circle = ss.profiles.iter().position(|p| (p.area - PI * 25.0).abs() < 1e-6).expect("circle profile");
    let r = measure(&mut s, vec![json!({"type": "profile", "sketch": sid, "index": slot})]);
    let sl = &r["slot"];
    assert!(close(&sl["width"], 6.0, 1e-9) && close(&sl["center_distance"], 20.0, 1e-9) && close(&sl["overall_length"], 26.0, 1e-9), "{r}");
    let r = measure(&mut s, vec![json!({"type": "profile", "sketch": sid, "index": circle})]);
    assert!(close(&r["diameter"], 10.0, 1e-9), "{r}");
}

#[test]
fn a_slot_cut_in_a_plate_reports_its_sizes_from_an_end() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [20, 20], "p1": [40, 20], "width": 8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "cut", "profiles": "all"}));
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let n = m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap();
    let end = (0..n)
        .find(|&f| matches!(solidcraft_kernel::face_surface(&b.body, f), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 4.0).abs() < 1e-6))
        .expect("slot end");
    let p = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf as usize == end).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    let name = body(&s);
    let r = measure(&mut s, vec![json!({"type": "face", "body": name, "index": end, "point": p})]);
    let sl = &r["slot"];
    assert!(close(&sl["width"], 8.0, 1e-9) && close(&sl["center_distance"], 20.0, 1e-9) && close(&sl["overall_length"], 28.0, 1e-9), "{r}");
    // The end is a half cylinder: R 4, half a turn.
    assert!(close(&r["radius"], 4.0, 1e-9) && close(&r["angle_deg"], 180.0, 1.0), "{r}");
}

#[test]
fn a_fillet_edge_is_an_arc() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 30, 10]], "radius": 5}));
    // The fillet's quarter circle on the top face: centre (35, 25, 20).
    let e = edge(&s, |p| (p.z - 20.0).abs() < 1e-9 && ((p - Vec3::new(35.0, 25.0, 20.0)).len() - 5.0).abs() < 1e-6);
    let r = measure(&mut s, vec![e]);
    assert!(close(&r["radius"], 5.0, 1e-9) && close(&r["diameter"], 10.0, 1e-9), "{r}");
    assert!(close(&r["angle_deg"], 90.0, 1e-6) && close(&r["arc_length"], 2.5 * PI, 1e-6), "{r}");
    assert!(close(&r["items"][0]["length_mm"], 2.5 * PI, 1e-6), "{r}");
    assert!(close(&r["center"][0], 35.0, 1e-9) && close(&r["center"][1], 25.0, 1e-9), "{r}");
}

/// Two edges measure between their exact curves, not the display mesh's chords (#17823). A half
/// arc of radius 20 about the origin and one of radius 35 about (cx, cy), both from -90° to 90°,
/// joined by lines and extruded 5. A point P of the inner arc is 35 - |P - C| from the outer
/// circle, and |P - C|² = 400 + cx² + cy² - 40 (cx cos θ + cy sin θ) is largest where P points
/// away from C. Concentric, the top arcs are 15 apart everywhere. The outer one 2 up, P is the
/// inner arc's lowest end (0, -20) and its nearest outer point the outer arc's lowest end
/// (0, -33): 13 apart, between the two lowest points. The outer one 3 to the left, P is (20, 0)
/// inside the inner arc, nearest (32, 0) inside the outer one: 12 apart. Then two half discs of
/// radius 10 about (0, 0) and (40, 0), the second's arc running from -10° to 170°: the full
/// circles come nearest on the line of centres, at 180° on the second, past its end, so the arcs
/// come nearest at that end E = (40 + 10 cos 170°, 10 sin 170°) and the first arc's point towards
/// it, |E| - 10 apart, |E|² = 1700 + 800 cos 170°.
#[test]
fn edges_measure_between_their_exact_arcs_within_the_arcs() {
    let point = |v: &Value| Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap());
    let pick = |s: &Session, at: [f64; 3]| json!({"type": "edge", "body": body(s), "point": at});
    // (outer centre, picks on the inner and outer top arcs, distance, witness points or None)
    type Case = ([f64; 2], [f64; 3], [f64; 3], f64, Option<([f64; 2], [f64; 2])>);
    let cases: [Case; 4] = [
        ([0.0, 0.0], [20.0, 0.0, 5.0], [35.0, 0.0, 5.0], 15.0, None),
        ([0.0, 0.0], [14.142, 14.142, 5.0], [24.749, 24.749, 5.0], 15.0, None),
        ([0.0, 2.0], [20.0, 0.0, 5.0], [35.0, 2.0, 5.0], 13.0, Some(([0.0, -20.0], [0.0, -33.0]))),
        ([-3.0, 0.0], [20.0, 0.0, 5.0], [32.0, 0.0, 5.0], 12.0, Some(([20.0, 0.0], [32.0, 0.0]))),
    ];
    for ([cx, cy], inner, outer, want, witnesses) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, -20], "end": [0, 20], "through": [20, 0]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [cx, cy - 35.0], "end": [cx, cy + 35.0], "through": [cx + 35.0, cy]}));
        run(&mut s, "sketch.line", json!({"points": [[0.0, -20.0], [cx, cy - 35.0]]}));
        run(&mut s, "sketch.line", json!({"points": [[0.0, 20.0], [cx, cy + 35.0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": "5 mm", "operation": "new_body"}));
        let items = vec![pick(&s, inner), pick(&s, outer)];
        let r = measure(&mut s, items);
        assert!(close(&r["distance_mm"], want, 1e-9), "{r}");
        let (p, q) = (point(&r["from"]), point(&r["to"]));
        assert!((p.x.det_hypot(p.y) - 20.0).abs() < 1e-9 && ((q.x - cx).det_hypot(q.y - cy) - 35.0).abs() < 1e-9, "{r}");
        assert!(p.x >= -1e-9 && q.x >= cx - 1e-9 && (p.z - 5.0).abs() < 1e-9 && (q.z - 5.0).abs() < 1e-9, "{r}");
        if let Some(([px, py], [qx, qy])) = witnesses {
            assert!(p.dist(Vec3::new(px, py, 5.0)) < 1e-9 && q.dist(Vec3::new(qx, qy, 5.0)) < 1e-9, "{r}");
        }
    }

    let mut s = Session::default();
    let at = |c: f64, deg: f64| [c + 10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin()];
    for (c, from, through, to) in [(0.0, -90.0, 0.0, 90.0), (40.0, -10.0, 80.0, 170.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": at(c, from), "end": at(c, to), "through": at(c, through)}));
        run(&mut s, "sketch.line", json!({"points": [at(c, to), at(c, from)]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": "5 mm", "operation": "new_body"}));
    }
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    let a = json!({"type": "edge", "body": names[0], "point": [10, 0, 5]});
    let b = json!({"type": "edge", "body": names[1], "point": [40, 10, 5]});
    let end = at(40.0, 170.0);
    let reach = (1700.0 + 800.0 * 170f64.to_radians().det_cos()).sqrt();
    let r = measure(&mut s, vec![a, b]);
    assert!(close(&r["distance_mm"], reach - 10.0, 1e-9), "{r}");
    let (p, q) = (point(&r["from"]), point(&r["to"]));
    assert!(q.dist(Vec3::new(end[0], end[1], 5.0)) < 1e-9, "{r}");
    assert!(p.dist(Vec3::new(end[0], end[1], 0.0) * (10.0 / reach) + Vec3::new(0.0, 0.0, 5.0)) < 1e-9, "{r}");
}

/// The report's concentric half-cylinder faces are 35 - 20 = 15 mm apart (#19061).
/// Both witnesses must lie on the exact cylinders, throughout their trimmed height.
#[test]
fn faces_measure_between_their_exact_half_cylinders() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -20], "end": [0, 20], "through": [20, 0]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -35], "end": [0, 35], "through": [35, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, -35]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5 mm", "operation": "new_body"}));
    let name = body(&s);
    for (inner, outer) in [([20.0, 0.0, 2.5], [35.0, 0.0, 2.5]), ([14.142, 14.142, 2.5], [24.749, 24.749, 2.5])] {
        let pick = |p| json!({"type": "face", "body": name, "point": p});
        for items in [vec![pick(inner), pick(outer)], vec![pick(outer), pick(inner)]] {
            let r = measure(&mut s, items);
            assert!(close(&r["distance_mm"], 15.0, 1e-9), "{r}");
            assert!(close(&r["min"], 15.0, 1e-9), "{r}");
            let from: Vec3 = serde_json::from_value(r["from"].clone()).unwrap();
            let to: Vec3 = serde_json::from_value(r["to"].clone()).unwrap();
            assert!((from.dist(to) - 15.0).abs() < 1e-9, "{r}");
            for (key, radius) in [("from", r["items"][0]["radius"].as_f64().unwrap()), ("to", r["items"][1]["radius"].as_f64().unwrap())] {
                let p: Vec3 = serde_json::from_value(r[key].clone()).unwrap();
                assert!((p.x.det_hypot(p.y) - radius).abs() < 1e-9 && p.x >= -1e-9 && p.z >= -1e-9 && p.z <= 5.0 + 1e-9, "{r}");
            }
        }
    }
    // A failed face solve must report its error instead of substituting display triangles.
    let _failing = solidcraft_doc::measure_sel::forced::fail();
    let error = s
        .execute(
            "inspect.measure",
            &json!({"items": [
                {"type": "face", "body": name, "point": [20, 0, 2.5]},
                {"type": "face", "body": name, "point": [35, 0, 2.5]}
            ]}),
        )
        .unwrap_err();
    assert!(error.to_string().contains("made to fail"), "{error}");
}

/// A vertex and a curved face measure to the face's exact surface, not its display mesh
/// (#16262): the report's bar of radius 20 along X and a block's corner at (0, 10, 50), which is
/// sqrt(10² + 50²) - 20 from the bar's side, the nearest point on the radius through it. The
/// same corner and a sphere of radius 20 about (60, 0, 0) give |(-60, 10, 50)| - 20.
#[test]
fn a_vertex_measures_to_the_exact_curved_face() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [-30, 0, 0], "axis": "X", "body_name": "Bar"}));
    run(&mut s, "solid.sphere", json!({"radius": 20, "center": [60, 0, 0], "body_name": "Ball", "operation": "new_body"}));
    run(&mut s, "solid.box", json!({"corner": [0, 10, 50], "length": 1, "width": 1, "height": 1, "body_name": "Block", "operation": "new_body"}));
    let corner = Vec3::new(0.0, 10.0, 50.0);
    let vertex = json!({"type": "vertex", "body": "Block", "point": [0, 10, 50]});
    let bar = json!({"type": "face", "body": "Bar", "point": [0, 0, 20]});
    let ball = json!({"type": "face", "body": "Ball", "point": [60, 0, 20]});
    for (face, centre) in [(bar, Vec3::new(0.0, 0.0, 0.0)), (ball, Vec3::new(60.0, 0.0, 0.0))] {
        let reach = corner.dist(centre);
        for items in [vec![vertex.clone(), face.clone()], vec![face.clone(), vertex.clone()]] {
            let swapped = items[0]["type"] == "face";
            let r = measure(&mut s, items);
            assert!(close(&r["min"], reach - 20.0, 1e-9) && close(&r["distance_mm"], reach - 20.0, 1e-9), "{r}");
            let (from, to): (Vec3, Vec3) = (serde_json::from_value(r["from"].clone()).unwrap(), serde_json::from_value(r["to"].clone()).unwrap());
            let (at_vertex, on_face) = if swapped { (to, from) } else { (from, to) };
            assert!(at_vertex.dist(corner) < 1e-9, "{r}");
            assert!(on_face.dist(centre + (corner - centre) * (20.0 / reach)) < 1e-9, "{r}");
        }
    }
}

/// At y = 10 the radius-20 cylinder crosses the sketch line at z = √300. When the
/// segment starts at z = 25, its closest point is that endpoint, at radius √725.
#[test]
fn sketch_lines_measure_to_the_exact_cylinder_face() {
    let face = json!({"type": "face", "body": "Bar", "point": [0, 10, 17.3205]});
    for (z, line_3d) in [(0.0_f64, false), (25.0, false), (25.0, true)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [-30, 0, 0], "axis": "X", "body_name": "Bar"}));
        run(&mut s, "sketch.create", json!({"plane": "YZ"}));
        let id = if line_3d {
            run(&mut s, "sketch.options", json!({"sketch_3d": true}));
            run(&mut s, "sketch.line3d", json!({"points": [[0, 10, z], [0, 10, 50]]}));
            "w1"
        } else {
            run(&mut s, "sketch.line", json!({"points": [[10, z], [10, 50]]}));
            "l1"
        };
        let line = json!({"type": "sketch_curve", "id": id});
        let on_line = Vec3::new(0.0, 10.0, z.max(300f64.sqrt()));
        let radius = 10f64.det_hypot(on_line.z);
        let on_face = on_line * (20.0 / radius);
        for (items, from, to) in [(vec![line.clone(), face.clone()], on_line, on_face), (vec![face.clone(), line.clone()], on_face, on_line)] {
            let r = measure(&mut s, items);
            assert!(close(&r["min"], radius - 20.0, 1e-9), "{r}");
            assert!(close(&r["distance_mm"], radius - 20.0, 1e-9), "{r}");
            let p: Vec3 = serde_json::from_value(r["from"].clone()).unwrap();
            let q: Vec3 = serde_json::from_value(r["to"].clone()).unwrap();
            assert!(p.dist(from) < 1e-9 && q.dist(to) < 1e-9, "{r}");
        }
    }
}

/// Where the kernel's exact solve can't answer for two edges, they still measure, on the display
/// mesh, and the reply says the distance is approximate: the issue's concentric arcs (#17823),
/// whose mesh chords run up to the chord tolerance inside the arcs, so a little under 15.
#[test]
fn edges_the_exact_solve_cant_answer_still_measure_marked_approximate() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -20], "end": [0, 20], "through": [20, 0]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -35], "end": [0, 35], "through": [35, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, -35]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5 mm", "operation": "new_body"}));
    let b = body(&s);
    let items = vec![json!({"type": "edge", "body": b, "point": [20, 0, 5]}), json!({"type": "edge", "body": b, "point": [35, 0, 5]})];
    let r = {
        let _failing = solidcraft_doc::measure_sel::forced::fail();
        measure(&mut s, items.clone())
    };
    assert!(close(&r["distance_mm"], 15.0, 0.1), "{r}");
    assert_eq!(r["closest_exact"], false, "{r}");
    assert!(r["closest_note"].as_str().is_some_and(|n| n.starts_with("approximate")), "{r}");
    let r = measure(&mut s, items);
    assert!(close(&r["distance_mm"], 15.0, 1e-9) && r.get("closest_exact").is_none(), "{r}");
}

/// Two whole bodies measure the distance between the bodies, not between their display meshes
/// (#28236): two spheres of radius 20 whose centres are 41 apart have a gap of exactly 1 mm,
/// which the chords of their display meshes put at 1.075 mm.
#[test]
fn two_bodies_measure_the_distance_between_the_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 20, "center": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.sphere", json!({"radius": 20, "center": [24, 23, 24], "operation": "new", "body_name": "B"}));
    let r = measure(&mut s, vec![json!({"type": "body", "name": "A"}), json!({"type": "body", "name": "B"})]);
    assert!(close(&r["distance_mm"], 1.0, 1e-9), "{r}");
    assert!(r.get("closest_exact").is_none(), "{r}");
}

/// A point and a whole body measure to the body's exact faces, not to its display mesh (#34560).
/// The point (20, 10, 20) is 30 from the centre of a ball of radius 10, so 20 from the ball at a
/// third of the way out; the mesh puts it at 20.0139. It is (30, 40) across from the axis of a post
/// of radius 10, so 50 - 10 = 40 from its side. A corner inside the ball, 5 from its centre, is 5
/// from its surface. Each reads the same from either end, for a construction point and a vertex.
#[test]
fn a_point_measures_to_the_exact_faces_of_a_whole_body() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "operation": "new", "body_name": "Ball"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [50, 50, 0], "operation": "new", "body_name": "Post"}));
    run(&mut s, "solid.box", json!({"corner": [20, 10, 20], "length": 1, "width": 1, "height": 1, "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [0, 3, 4], "length": 1, "width": 1, "height": 1, "operation": "new", "body_name": "Inner"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 20, "name": "PX"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 10, "name": "PY"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "PZ"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "PX", "b": "PY", "c": "PZ", "name": "Q"}));
    let body = |name: &str| json!({"type": "body", "name": name});
    let construction = json!({"type": "construction_point", "name": "Q"});
    let vertex = json!({"type": "vertex", "body": "Block", "point": [20, 10, 20]});
    let inner = json!({"type": "vertex", "body": "Inner", "point": [0, 3, 4]});
    let ball_face = json!({"type": "face", "body": "Ball", "point": [0, 0, 10]});
    let q = Vec3::new(20.0, 10.0, 20.0);
    let on_post = Vec3::new(44.0, 42.0, 20.0);
    for (point, at, other, want, nearest) in [
        (&construction, q, body("Ball"), 20.0, q * (1.0 / 3.0)),
        (&vertex, q, body("Ball"), 20.0, q * (1.0 / 3.0)),
        (&construction, q, body("Post"), 40.0, on_post),
        (&vertex, q, body("Post"), 40.0, on_post),
        (&inner, Vec3::new(0.0, 3.0, 4.0), body("Ball"), 5.0, Vec3::new(0.0, 6.0, 8.0)),
        // A construction point reads one face exactly too, as a vertex does.
        (&construction, q, ball_face, 20.0, q * (1.0 / 3.0)),
    ] {
        for (items, from, to) in [(vec![point.clone(), other.clone()], at, nearest), (vec![other.clone(), point.clone()], nearest, at)] {
            let r = measure(&mut s, items);
            assert!(close(&r["distance_mm"], want, 1e-9) && close(&r["min"], want, 1e-9), "{r}");
            assert!(r.get("closest_exact").is_none(), "{r}");
            let end = |key: &str| serde_json::from_value::<Vec3>(r[key].clone()).unwrap();
            assert!(end("from").dist(from) < 1e-6 && end("to").dist(to) < 1e-6, "{r}");
        }
    }
    // Where the kernel's solve can't answer, the mesh does, and the reply says so.
    let r = {
        let _failing = solidcraft_doc::measure_sel::forced::fail();
        measure(&mut s, vec![construction.clone(), body("Ball")])
    };
    assert!(close(&r["distance_mm"], 20.0, 0.05) && r["closest_exact"] == false, "{r}");
}

/// An edge or a face and a whole body measure to the body's exact faces too, and so do those of a
/// section's cut (#6620). The block's edge and face nearest the ball come nearest it at the corner
/// (20, 10, 20), 30 from its centre, so 20 from it; cut at X = 20.5, at (20.5, 10, 20).
#[test]
fn an_edge_or_a_face_measures_to_the_exact_faces_of_a_whole_body() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "operation": "new", "body_name": "Ball"}));
    run(&mut s, "solid.box", json!({"corner": [20, 10, 20], "length": 1, "width": 1, "height": 1, "operation": "new", "body_name": "Block"}));
    run(&mut s, "inspect.section", json!({"plane": "YZ", "at": 20.5}));
    let cut = |kind: &str, point: [f64; 3]| json!({"type": kind, "body": "Block", "plane": 1, "point": point});
    let ball = json!({"type": "body", "name": "Ball"});
    let of_cut = Vec3::new(20.5, 10.0, 20.0).len() - 10.0;
    for (item, want) in [
        (json!({"type": "edge", "body": "Block", "point": [20, 10.5, 20]}), 20.0),
        (json!({"type": "face", "body": "Block", "point": [20, 10.5, 20.5]}), 20.0),
        (cut("cut_edge", [20.5, 10.5, 20.0]), of_cut),
        (cut("cut_face", [20.5, 10.5, 20.5]), of_cut),
    ] {
        for items in [vec![item.clone(), ball.clone()], vec![ball.clone(), item.clone()]] {
            let r = measure(&mut s, items);
            assert!(close(&r["distance_mm"], want, 1e-9) && r.get("closest_exact").is_none(), "{r}");
        }
    }
}

/// A mesh body's triangles are its geometry, so a point measures to them: the corner (20, 10, 20)
/// comes nearest a 10 mm cube inserted from an STL at its corner (10, 10, 10), √(10² + 10²) away
/// (#34560).
#[test]
fn a_point_measures_to_a_mesh_bodys_triangles() {
    let dir = std::env::temp_dir().join(format!("solidcraft-measure-point-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    run(&mut s, "solid.box", json!({"corner": [20, 10, 20], "length": 1, "width": 1, "height": 1, "operation": "new", "body_name": "Block"}));
    let name = s.model.state().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
    let vertex = json!({"type": "vertex", "body": "Block", "point": [20, 10, 20]});
    let r = measure(&mut s, vec![vertex, json!({"type": "body", "name": name})]);
    assert!(close(&r["distance_mm"], 200f64.sqrt(), 1e-5) && r.get("closest_exact").is_none(), "{r}");
}

/// A cylinder's top circle is as long as its circumference, in the same reply: the length
/// comes from the exact circle, not from the polyline drawn for it, which runs inside it
/// (#9086, the report's own cylinder).
#[test]
fn a_cylinders_top_circle_is_as_long_as_its_circumference() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 10, 0], "operation": "new"}));
    let e = edge(&s, |p| (p.z - 20.0).abs() < 1e-9 && ((p - Vec3::new(40.0, 10.0, 20.0)).len() - 5.0).abs() < 1e-6);
    let r = measure(&mut s, vec![e]);
    assert!(close(&r["circumference"], TAU * 5.0, 1e-9), "{r}");
    assert!(close(&r["items"][0]["length_mm"], TAU * 5.0, 1e-9), "{r}");
}

/// A datum axis has no ends (#37731): the part measures the same beside it wherever it stands
/// along it, and its farthest point is the one farthest out from the axis.
#[test]
fn an_axis_measures_the_same_all_along_it() {
    let axis = || json!({"type": "axis", "name": "Z"});
    for z in [0.0, 1e6, -5e6] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [3, 4, z], "length": 3, "width": 4, "height": 5}));
        let name = body(&s);
        // The far corner of the box, 6 and 8 across, and the near one, 3 and 4.
        let corner = |p: [f64; 3]| json!({"type": "vertex", "body": name, "point": p});
        for (at, d) in [([6.0, 8.0, z + 5.0], 10.0), ([3.0, 4.0, z], 5.0)] {
            let r = measure(&mut s, vec![axis(), corner(at)]);
            assert!(close(&r["distance_mm"], d, 1e-6) && close(&r["max"], d, 1e-6), "{r}");
            assert!(close(&r["from"][0], 0.0, 1e-6) && close(&r["from"][2], at[2], 1e-6), "the axis at the corner's height: {r}");
            let r = measure(&mut s, vec![corner(at), axis()]);
            assert!(close(&r["distance_mm"], d, 1e-6) && close(&r["to"][2], at[2], 1e-6), "{r}");
        }
        // The upright edge nearest the axis and the face it bounds, and the whole box.
        let upright = edge(&s, |p| (p.x - 3.0).abs() < 1e-6 && (p.y - 4.0).abs() < 1e-6);
        let side = flat(&s, |p| (p.x - 3.0).abs() < 1e-6);
        for (item, near, far) in [(upright, 5.0, 5.0), (side, 5.0, 73.0_f64.sqrt()), (json!({"type": "body", "name": name}), 5.0, 10.0)] {
            let r = measure(&mut s, vec![axis(), item]);
            assert!(close(&r["distance_mm"], near, 1e-6) && close(&r["max"], far, 1e-6), "{z}: {r}");
        }
    }
    // A cylinder beside the axis: 20 to its own axis, 15 to its wall and 25 to the far side of it.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [20, 0, 3e6], "radius": 5, "height": 10}));
    let wall = hole(&s, 5.0);
    let r = measure(&mut s, vec![axis(), wall]);
    assert!(close(&r["center_distance"], 20.0, 1e-6) && close(&r["distance_mm"], 15.0, 0.05) && close(&r["max"], 25.0, 0.05), "{r}");
}

/// An axis measures to an arc's centre, which can lie far along it from the arc itself: an arc of
/// radius 100 and 10° about the origin has its centre on the X axis, and the same arc about
/// (5, 7) has it 7 off the axis.
#[test]
fn an_axis_reaches_the_centre_of_a_short_arc() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    for (centre, off) in [([0.0, 0.0], 0.0), ([5.0, 7.0], 7.0)] {
        let made = run(&mut s, "sketch.arc.center_point", json!({"center": centre, "start": [centre[0] + 100.0, centre[1]], "sweep": 10}));
        let (axis, arc) = (json!({"type": "axis", "name": "X"}), json!({"type": "sketch_curve", "id": made["curves"][0]}));
        for (items, on_axis, on_arc) in [(vec![axis.clone(), arc.clone()], "center_from", "center_to"), (vec![arc, axis], "center_to", "center_from")]
        {
            let r = measure(&mut s, items);
            assert!(close(&r["center_distance"], off, 1e-6) && r["measure"] == "center", "{r}");
            let at = |key: &str, p: [f64; 2]| close(&r[key][0], p[0], 1e-6) && close(&r[key][1], p[1], 1e-6);
            assert!(at(on_axis, [centre[0], 0.0]) && at(on_arc, centre), "{r}");
        }
    }
}

/// Two axes come nearest where the endless lines do, and have no farthest points; nor have an
/// axis and a datum plane.
#[test]
fn two_axes_and_an_axis_and_a_plane_have_no_farthest_points() {
    let mut s = Session::default();
    let axis = |name: &str| json!({"type": "axis", "name": name});
    let r = measure(&mut s, vec![axis("X"), axis("Z")]);
    assert!(close(&r["distance_mm"], 0.0, 1e-9) && close(&r["angle_deg"], 90.0, 1e-9) && r.get("max").is_none(), "{r}");
    let r = measure(&mut s, vec![axis("Z"), json!({"type": "plane", "name": "YZ"})]);
    assert!(close(&r["distance_mm"], 0.0, 1e-9) && r.get("max").is_none(), "{r}");
}

/// An elliptic edge is as long as its exact curve, as `model.edges` lists it, and so is the
/// perimeter of the face it bounds: a curve that is neither a line nor a circle was measured
/// along the polyline drawn for it, which runs inside it. The prism's top is the ellipse with
/// semi-axes 15 and 8, whose perimeter is ∫ √(15² sin² t + 8² cos² t) dt over a whole turn.
#[test]
fn an_elliptic_edge_is_as_long_as_its_exact_curve() {
    let (a, b) = (15.0_f64, 8.0_f64);
    let steps = 100_000;
    let perimeter: f64 = (0..steps)
        .map(|i| {
            let t = TAU * (f64::from(i) + 0.5) / f64::from(steps);
            (a * a * t.det_sin() * t.det_sin() + b * b * t.det_cos() * t.det_cos()).sqrt() * TAU / f64::from(steps)
        })
        .sum();
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [30, 20], "major": [45, 20], "minor_radius": 8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": 10, "operation": "new"}));
    let name = body(&s);
    let listed = run(&mut s, "model.edges", json!({"body": name}));
    let st = s.model.state();
    let m = st.bodies.first().unwrap().mesh();
    let top: Vec<usize> = (0..m.edges.len()).filter(|&i| m.edges[i].iter().all(|p| (p.z - 10.0).abs() < 1e-9)).collect();
    assert!(!top.is_empty(), "the top ellipse has edges");
    let mut sum = 0.0;
    for i in top {
        let e = &m.edges[i];
        let r = measure(&mut s, vec![json!({"type": "edge", "body": name, "index": i, "point": e[e.len() / 2]})]);
        let got = r["items"][0]["length_mm"].as_f64().unwrap();
        let exact = listed["edges"].as_array().unwrap().iter().find(|x| x["index"] == i).and_then(|x| x["length"].as_f64()).unwrap();
        assert!((got - exact).abs() < 1e-9, "edge {i} measures {got}, its exact curve is {exact} long: {r}");
        sum += got;
    }
    assert!((sum - perimeter).abs() < 1e-3, "the top ellipse measures {sum}, its perimeter is {perimeter}");
    let face = flat(&s, |p| (p.z - 10.0).abs() < 1e-9);
    let r = measure(&mut s, vec![face]);
    assert!(close(&r["items"][0]["perimeter_mm"], sum, 1e-9), "the top face's perimeter is its ellipse's {sum}: {r}");
}

/// The first face whose analytic surface satisfies `want`, as a pick.
fn face_of(s: &Session, want: impl Fn(solidcraft_kernel::FaceSurface) -> bool) -> Value {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let n = m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap();
    let f = (0..n).find(|&f| solidcraft_kernel::face_surface(&b.body, f).is_some_and(&want)).expect("face");
    let p = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf as usize == f).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    json!({"type": "face", "body": b.name, "index": f, "point": p})
}

/// A fillet round the foot of a boss is a toroidal face: it measures its radius (the fillet's)
/// next to its area, and says it is a torus with its ring radius too.
#[test]
fn a_fillet_round_a_boss_reports_its_radius() {
    use solidcraft_kernel::FaceSurface;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [20, 20, 10], "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[25, 20, 10]], "radius": 3}));
    let fillet = face_of(&s, |f| matches!(f, FaceSurface::Torus { minor, .. } if (minor - 3.0).abs() < 1e-6));
    let r = measure(&mut s, vec![fillet]);
    assert!(close(&r["radius"], 3.0, 1e-6) && close(&r["diameter"], 6.0, 1e-6), "{r}");
    assert_eq!(r["items"][0]["surface"], "torus", "{r}");
    // The ring through the middle of the rolling ball: the boss's radius plus the fillet's.
    assert!(close(&r["items"][0]["major_radius"], 8.0, 1e-6), "{r}");
    // The area is still there.
    assert!(r["items"][0]["area_mm2"].as_f64().is_some_and(|a| a > 1.0), "{r}");
}

/// A ball's face reports its radius.
#[test]
fn a_sphere_face_reports_its_radius() {
    use solidcraft_kernel::FaceSurface;
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 7, "center": [0, 0, 0]}));
    let ball = face_of(&s, |f| matches!(f, FaceSurface::Sphere { .. }));
    let r = measure(&mut s, vec![ball]);
    assert!(close(&r["radius"], 7.0, 1e-6) && close(&r["diameter"], 14.0, 1e-6), "{r}");
    assert_eq!(r["items"][0]["surface"], "sphere", "{r}");
}

/// A plate with holes through STEP: the holes come back as cylinders, and measure the same.
#[test]
fn step_round_trip_of_a_plate_with_holes() {
    let dir = std::env::temp_dir().join(format!("solidcraft-measure-1392-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Plate.step");
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    let mut t = Session::default();
    run(&mut t, "doc.open", json!({"path": path.to_string_lossy()}));
    let (a, b) = (hole(&t, 3.0), hole(&t, 4.0));
    let r = measure(&mut t, vec![a, b]);
    assert!(close(&r["center_distance"], 30.0, 1e-6), "{r}");
    assert!(close(&r["min"], 23.0, 1e-6), "{r}");
    assert!(close(&r["items"][0]["diameter"], 6.0, 1e-6) && close(&r["items"][1]["diameter"], 8.0, 1e-6), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

// A part ring cut by `solid.combine` (two prisms through its ends, a notch through its chamfer)
// measures what it encloses, wherever it is moved. The reference mesher left a crack where the
// notch meets the chamfer's cone; the volume beside it was left out (0.2 %), and integrated
// about the world origin the loss grew with the distance (7 % moved 1000 mm away).

fn volume(s: &mut Session, body: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": [body]}))["total"]["volume_mm3"].as_f64().unwrap()
}

fn prism(s: &mut Session, offset: f64, points: Value, distance: f64, name: &str) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": offset}));
    run(s, "sketch.line", json!({"points": points, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": distance, "operation": "new", "body_name": name}));
}

/// A part ring (210° of a chamfered section) less two oblique prisms and a notch.
fn cut_ring(s: &mut Session) {
    let (c, si) = (15f64.to_radians().det_cos(), 15f64.to_radians().det_sin());
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [si, c, 0], "y_dir": [0, 0, -1]}}));
    let section = json!([[16.6, 0], [17.5, 0], [18.5, -1.0], [18.5, -7.0], [17.5, -8.0], [16.6, -8.0], [16.4, -7.8], [16.4, -0.2]]);
    run(s, "sketch.line", json!({"points": section, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.revolve", json!({"axis": "Z", "angle": "210 deg", "body_name": "Ring"}));
    let quad = |sy: f64| json!([[4.644832, 15.101839 * sy], [5.17399, 16.822301 * sy], [4.555215, 17.000295 * sy], [2.187187, 15.574386 * sy]]);
    prism(s, -1.0, quad(1.0), 10.0, "T0");
    prism(s, -1.0, quad(-1.0), 10.0, "T1");
    prism(s, 7.1, json!([[-17.6, 0.45], [-19.5, 0.45], [-19.5, -0.45], [-17.6, -0.45]]), 1.9, "N0");
    run(s, "solid.combine", json!({"target": "Ring", "tools": ["T0", "T1", "N0"], "operation": "cut"}));
}

#[test]
fn combine_cut_volume_does_not_depend_on_placement() {
    let mut s = Session::default();
    cut_ring(&mut s);
    let here = volume(&mut s, "Ring");
    // The 210° ring by Pappus less what the prisms and the notch take (a fine grid quadrature
    // of each, independent of the kernel's meshes): 1005.489 − 2 × 5.639 − 0.287.
    let want = 993.924;
    assert!((here - want).abs() <= 2e-4 * want, "at the origin: {here} vs {want}");
    let mut moved = Vec::new();
    for by in [[100.0, 0.0, 0.0], [900.0, 0.0, 0.0], [-1000.0, 100.0, 0.0], [0.0, 0.0, 10000.0], [0.0, -10000.0, 0.0]] {
        run(&mut s, "solid.move", json!({"bodies": ["Ring"], "translate": by}));
        moved.push((by, volume(&mut s, "Ring")));
    }
    for (by, v) in moved {
        assert!((v - here).abs() <= 1e-6 * here, "after a move by {by:?}: {v} vs {here} at the origin");
    }
}

#[test]
fn box_faces_measure_by_point_only() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "body_name": "Box"}));
    for (point, area) in [([5.0, 5.0, 20.0], 100.0), ([10.0, 5.0, 10.0], 200.0)] {
        let pick = json!({"type": "face", "body": "Box", "point": point});
        let r = measure(&mut s, vec![pick.clone()]);
        assert!(close(&r["items"][0]["area_mm2"], area, 1e-9), "{r}");
        let index = solidcraft_doc::appearance::face_index_at(s.model.state().body("Box").unwrap(), Vec3::from(point)).unwrap();
        let mut indexed = pick.clone();
        indexed["index"] = json!(index);
        assert_eq!(measure(&mut s, vec![indexed.clone()]), r);
        assert_eq!(measure(&mut s, vec![pick, indexed]), r);
    }
    for pick in [
        json!({"type": "face", "body": "Missing", "point": [5, 5, 20]}),
        json!({"type": "face", "body": "Box", "point": [100, 100, 100]}),
        json!({"type": "face", "body": "Box"}),
    ] {
        assert!(s.execute("inspect.measure", &json!({"items": [pick]})).is_err());
    }
}

#[test]
fn box_edges_measure_by_point_only() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 15, "height": 20, "body_name": "Box"}));
    for (point, length) in [([5, 0, 0], 10.0), ([10, 15, 10], 20.0)] {
        let pick = json!({"type": "edge", "body": "Box", "point": point});
        let r = measure(&mut s, vec![pick]);
        assert!(close(&r["items"][0]["length_mm"], length, 1e-9), "{r}");
    }
    for pick in [json!({"type": "edge", "body": "Missing", "point": [5, 0, 0]}), json!({"type": "edge", "body": "Box", "point": [100, 100, 100]})] {
        assert!(s.execute("inspect.measure", &json!({"items": [pick]})).is_err());
    }
}

fn open_revolve(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(s, "sketch.line", json!({"points": [[30, 0], [30, 40]], "ids": ["side"]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.revolve", json!({"sketch": "Profile", "curves": ["side"], "axis": "y", "angle": "270 deg", "body_name": "OpenTube"}));
}

#[test]
fn open_surface_measurements_have_no_volume_properties() {
    let mut s = Session::default();
    open_revolve(&mut s);
    let r = run(&mut s, "inspect.measure", json!({"bodies": ["OpenTube"]}));
    let b = &r["bodies"][0];
    assert_eq!(b["closed"], false);
    for key in ["volume_mm3", "center_of_mass", "density_g_cm3", "mass_g"] {
        assert!(b[key].is_null(), "{key}: {b}");
    }
    assert!(b["area_mm2"].as_f64().unwrap() > 0.0);
    assert!(b["bbox"].is_object() && b["faces"].as_u64().unwrap() > 0);
    assert_eq!(r["total"]["open_bodies_skipped"], 1);
    assert_eq!(r["total"]["volume_mm3"], 0.0);
    assert_eq!(r["total"]["mass_g"], 0.0);
    let document = run(&mut s, "document.inspect", json!({"measure": true}));
    assert_eq!(document["bodies"][0]["closed"], false);
    assert!(document["bodies"][0]["center_of_mass"].is_null());
    let picked = run(&mut s, "inspect.measure", json!({"items": [{"type": "body", "name": "OpenTube"}]}));
    assert_eq!(picked["items"][0]["closed"], false);
    assert!(picked["items"][0]["volume_mm3"].is_null());
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["total"]["open_bodies_skipped"], 1);
    assert!(props["bodies"][0]["mass_g"].is_null());
    assert!(props["total"]["center_of_mass"].is_null());
    assert!(s.execute("inspect.center_of_mass", &json!({"bodies": ["OpenTube"]})).is_err(), "an open surface has no centre of mass");
}

#[test]
fn volume_totals_skip_open_surfaces_and_keep_closed_box_properties() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box"}));
    let before = run(&mut s, "inspect.measure", json!({}));
    let b = &before["bodies"][0];
    assert_eq!(b["closed"], true);
    assert!(close(&b["volume_mm3"], 6000.0, 1e-9));
    assert!(close(&b["mass_g"], 6.0 * s.doc.density("Box"), 1e-9));
    for (axis, expected) in [5.0, 10.0, 15.0].into_iter().enumerate() {
        assert!(close(&b["center_of_mass"][axis], expected, 1e-9));
    }
    let props_before = run(&mut s, "component.properties", json!({"component": "root"}));
    open_revolve(&mut s);
    let after = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(after["body_count"], 2);
    assert_eq!(after["total"]["open_bodies_skipped"], 1);
    for key in ["volume_mm3", "mass_g"] {
        assert_eq!(before["total"][key], after["total"][key]);
    }
    assert!(after["total"]["area_mm2"].as_f64().unwrap() > before["total"]["area_mm2"].as_f64().unwrap());
    let props_after = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props_after["total"]["open_bodies_skipped"], 1);
    for key in ["volume_mm3", "mass_g", "center_of_mass"] {
        assert_eq!(props_before["total"][key], props_after["total"][key]);
    }
    let com = run(&mut s, "inspect.center_of_mass", json!({}));
    assert_eq!(com["skipped"].as_array().map(Vec::len), Some(1), "{com}");
    assert_eq!(com["bodies"].as_array().map(Vec::len), Some(1), "{com}");
    assert!(close(&com["volume"], 6000.0, 1e-9), "{com}");
    for (axis, expected) in [5.0, 10.0, 15.0].into_iter().enumerate() {
        assert!(close(&com["center"][axis], expected, 1e-9), "{com}");
    }
}

/// #35999: a closed surface body in a part is still a surface once the part is moved: no
/// volume, no mass, the same area (the can's 600π: its bottom 100π, its side 400π, its top 100π).
/// A solid in a moved part still measures as a solid (2000π).
#[test]
fn a_closed_surface_in_a_moved_part_stays_a_surface() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 20], [0, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "S", "axis": "Z", "curves": ["l1", "l2", "l3"], "body_name": "Can"}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 10, "height": 20, "body_name": "Rod"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let check = |s: &mut Session| {
        let r = run(s, "inspect.measure", json!({"bodies": ["Can"]}));
        let can = &r["bodies"][0];
        assert_eq!(can["closed"], false, "{r}");
        for key in ["volume_mm3", "mass_g", "center_of_mass"] {
            assert!(can[key].is_null(), "{key}: {r}");
        }
        assert!(close(&can["area_mm2"], 600.0 * PI, 1e-6), "{r}");
        assert_eq!(r["total"]["open_bodies_skipped"], 1, "{r}");
        assert_eq!(r["total"]["mass_g"], 0.0, "{r}");
        let rod = run(s, "inspect.measure", json!({"bodies": ["Rod"]}));
        assert_eq!(rod["bodies"][0]["closed"], true, "{rod}");
        assert!(close(&rod["bodies"][0]["volume_mm3"], 2000.0 * PI, 1e-6), "{rod}");
        assert!(rod["bodies"][0]["mass_g"].as_f64().is_some_and(|m| m > 0.0), "{rod}");
        let props = run(s, "component.properties", json!({"component": "root"}));
        assert_eq!(props["total"]["open_bodies_skipped"], 1, "{props}");
        assert!(close(&props["total"]["volume_mm3"], 2000.0 * PI, 1e-6), "{props}");
    };
    check(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [40, 0, 0]}));
    check(&mut s);
    // Interference reads the same placed body: a block through the moved can's wall (x = 50) is
    // an open-body pair, not checked, as for a can that was never moved; no volume is counted.
    run(&mut s, "solid.box", json!({"corner": [45, -5, -15], "length": 10, "width": 10, "height": 5, "body_name": "Block"}));
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["count"], 0, "{i}");
    let unchecked = i["unchecked"].as_array().cloned().unwrap_or_default();
    assert!(
        unchecked.iter().any(|u| u["reason"].as_str().is_some_and(|r| r.starts_with("open body")) && (u["a"] == "Can" || u["b"] == "Can")),
        "{i}"
    );
}

/// #6173: Center of Mass reports the volume and centre Measure does. It measured the display
/// mesh, whose flat facets cut curved faces short: a sphere of radius 10 came out 0.13 % small.
#[test]
fn center_of_mass_reports_the_same_volume_and_centre_as_measure() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 10, "height": 20, "body_name": "Cup"}));
    run(&mut s, "solid.shell", json!({"faces": [[50, 0, 20]], "thickness": 2}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let com = run(&mut s, "inspect.center_of_mass", json!({}));
    let entry = |list: &Value, key: &str, name: &str| -> Value {
        list.as_array().and_then(|l| l.iter().find(|b| b[key] == name)).cloned().unwrap_or_else(|| panic!("{name} in {list}"))
    };
    for name in ["Ball", "Cup"] {
        let (m, c) = (entry(&measured["bodies"], "name", name), entry(&com["bodies"], "body", name));
        assert!(close(&c["volume"], m["volume_mm3"].as_f64().unwrap(), 1e-9), "{name}: {c} vs {m}");
        for axis in 0..3 {
            assert!(close(&c["center"][axis], m["center_of_mass"][axis].as_f64().unwrap(), 1e-9), "{name}: {c} vs {m}");
        }
    }
    assert!(close(&com["volume"], measured["total"]["volume_mm3"].as_f64().unwrap(), 1e-6), "{com} vs {measured}");
    assert_eq!(com["skipped"].as_array().map(Vec::len), Some(0), "{com}");
    // Worked out by hand: the sphere is 4/3 pi r^3, the cup a cylinder less its 8 x 18 bore.
    let ball = 4.0 / 3.0 * PI * 1000.0;
    let cup = PI * (100.0 * 20.0 - 64.0 * 18.0);
    let (b, c) = (entry(&com["bodies"], "body", "Ball"), entry(&com["bodies"], "body", "Cup"));
    assert!(close(&b["volume"], ball, ball * 2e-4), "{b}: want {ball}");
    assert!(close(&c["volume"], cup, cup * 2e-4), "{c}: want {cup}");
}

/// An ASCII STL of the tetrahedron (0,0,0), (10,0,0), (0,10,0), (0,0,10), outward facing; `open`
/// leaves its slanted face out.
fn tetra_stl(open: bool) -> String {
    let faces: &[[[i32; 3]; 3]] = &[
        [[0, 0, 0], [0, 10, 0], [10, 0, 0]],
        [[0, 0, 0], [10, 0, 0], [0, 0, 10]],
        [[0, 0, 0], [0, 0, 10], [0, 10, 0]],
        [[10, 0, 0], [0, 10, 0], [0, 0, 10]],
    ];
    let mut stl = String::from("solid t\n");
    for f in &faces[..if open { 3 } else { 4 }] {
        stl += "facet normal 0 0 0\nouter loop\n";
        for [x, y, z] in f {
            stl += &format!("vertex {x} {y} {z}\n");
        }
        stl += "endloop\nendfacet\n";
    }
    stl + "endsolid t\n"
}

#[test]
fn a_watertight_mesh_keeps_its_volume_and_an_open_mesh_has_none() {
    let dir = std::env::temp_dir().join(format!("solidcraft-measure-open-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::default();
    for (name, open) in [("Closed", false), ("Open", true)] {
        let path = dir.join(format!("{name}.stl"));
        std::fs::write(&path, tetra_stl(open)).unwrap();
        run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let r = run(&mut s, "inspect.measure", json!({}));
    let bodies = r["bodies"].as_array().unwrap();
    let by = |n: &str| bodies.iter().find(|b| b["name"] == n).unwrap_or_else(|| panic!("{n}: {r}"));
    assert_eq!(by("Closed")["closed"], true);
    assert!(close(&by("Closed")["volume_mm3"], 1000.0 / 6.0, 1e-6), "{r}");
    assert_eq!(by("Open")["closed"], false);
    assert!(by("Open")["volume_mm3"].is_null() && by("Open")["mass_g"].is_null(), "{r}");
    assert_eq!(r["total"]["open_bodies_skipped"], 1);
    assert!(close(&r["total"]["volume_mm3"], 1000.0 / 6.0, 1e-6), "{r}");
}

/// The perimeter of an ellipse of semi-axes `a` and `b` by the arithmetic-geometric mean, an exact
/// method independent of the one measured.
fn ellipse_perimeter(a: f64, b: f64) -> f64 {
    let (mut x, mut y) = (a, b);
    let (mut sum, mut power) = ((a * a - b * b) / 2.0, 0.5);
    for _ in 0..8 {
        let c = (x - y) / 2.0;
        (x, y) = ((x + y) / 2.0, (x * y).sqrt());
        power *= 2.0;
        sum += power * c * c;
    }
    2.0 * PI * (a * a - sum) / x
}

/// A sketch ellipse measures its true length, alone and against a circle (#21129): 20 by 10 about
/// the origin, 35 from the edge of a Ø10 circle at (60, 0); and 7 by 3 on the XZ plane, tilted.
#[test]
fn a_sketch_ellipse_measures_its_true_length() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let e = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 10}))["curves"][0].as_str().unwrap().to_string();
    let c = run(&mut s, "sketch.circle.center", json!({"center": [60, 0], "radius": 5}))["curves"][0].as_str().unwrap().to_string();
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": e})]);
    assert!(close(&r["items"][0]["length_mm"], ellipse_perimeter(20.0, 10.0), 1e-6), "{r}");
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": e}), json!({"type": "sketch_curve", "id": c})]);
    assert!(close(&r["distance_mm"], 35.0, 1e-6), "{r}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let tilted = run(&mut s, "sketch.ellipse", json!({"center": [1, 2], "major": [4.0, 2.0 + 40f64.sqrt()], "minor_radius": 3}));
    let tilted = tilted["curves"][0].as_str().unwrap().to_string();
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": tilted})]);
    assert!(close(&r["items"][0]["length_mm"], ellipse_perimeter(7.0, 3.0), 1e-6), "{r}");
}

/// A sketch ellipse's distance to a line is the ellipse's own, not its drawn polyline's (#22981).
/// The ellipse has semi-axes 500 and 100; the line has unit normal (cos 30°, sin 30°) at offset
/// 500, so it lies 500 − √(500²·cos²30° + 100²·sin²30°) = 500 − √190000 from it (the ellipse's
/// support function). The polyline's corners miss the touching point and read up to 0.26 mm far.
/// Against a face, whose exact distance the ellipse can't give yet, the reply says it is
/// approximate.
#[test]
fn a_sketch_ellipse_measures_its_exact_distance_to_a_line() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let e =
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [500, 0], "minor_radius": 100}))["curves"][0].as_str().unwrap().to_string();
    let (nx, ny) = (3f64.sqrt() / 2.0, 0.5);
    let (foot, along) = ([500.0 * nx, 500.0 * ny], [-ny * 300.0, nx * 300.0]);
    let line = run(&mut s, "sketch.line", json!({"points": [[foot[0] - along[0], foot[1] - along[1]], [foot[0] + along[0], foot[1] + along[1]]]}));
    let line = line["curves"][0].as_str().unwrap_or_else(|| panic!("{line}")).to_string();
    run(&mut s, "sketch.finish", json!({}));
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": e}), json!({"type": "sketch_curve", "id": line})]);
    let want = 500.0 - 190_000f64.sqrt();
    assert!(close(&r["distance_mm"], want, 1e-9), "{r}: want {want}");
    assert!(r.get("closest_exact").is_none(), "{r}");
    let from = &r["from"];
    let (x, y) = (from[0].as_f64().unwrap(), from[1].as_f64().unwrap());
    assert!((x * x / 250_000.0 + y * y / 10_000.0 - 1.0).abs() < 1e-12, "{r}: the near point lies on the ellipse");
    // The other way round reads the same.
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": line}), json!({"type": "sketch_curve", "id": e})]);
    assert!(close(&r["distance_mm"], want, 1e-9), "{r}: want {want}");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [600, -5, -5], "body_name": "Block"}));
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": e}), json!({"type": "face", "body": "Block", "point": [600, 0, 0]})]);
    assert!(close(&r["distance_mm"], 100.0, 0.5), "{r}");
    assert_eq!(r["closest_exact"], false, "{r}");
    assert!(r["closest_note"].as_str().is_some_and(|n| n.starts_with("approximate")), "{r}");
}

/// A sketch ellipse whose distance is the same all the way round can't have its search's bound
/// closed within the split cap: a round ellipse of radius 10 against a circle of radius 20 about
/// the same centre is 10 from it everywhere. The distance is still right, and the reply says it
/// isn't proved, with how much lower it could be.
#[test]
fn a_sketch_ellipse_search_that_cannot_close_says_it_is_approximate() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let e = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 10}))["curves"][0].as_str().unwrap().to_string();
    let c = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    let c = c["curves"][0].as_str().unwrap_or_else(|| panic!("{c}")).to_string();
    run(&mut s, "sketch.finish", json!({}));
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": e}), json!({"type": "sketch_curve", "id": c})]);
    assert!(close(&r["distance_mm"], 10.0, 1e-9), "{r}");
    assert_eq!(r["closest_exact"], false, "{r}");
    assert!(r["closest_note"].as_str().is_some_and(|n| n.starts_with("approximate") && n.contains("mm less")), "{r}");
}

/// Two bodies' curved edges (#42337): a conic with its apex near one end and an ellipse. 0.75.0 gave
/// 50.934968 for the first pair, where the two points named are 50.677175 apart, and too much for
/// the second too (43.123361 by bisecting both curves down to 1e-8), with nothing said.
#[test]
fn a_lopsided_conic_edge_and_an_ellipse_edge_are_measured_where_they_come_nearest() {
    let major: [f64; 2] = [13.905362695537775 - 1.165, -47.22250726189816 + 49.141];
    for (up, turn, want) in [(0.0, 0.0, 50.67717524), (7.683348508946888, -0.003912572903252143, 43.12336129)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.conic", json!({"start": [16.322, 12.948], "end": [-18.414, 4.644], "apex": [13.78, 10.685], "rho": 0.79}));
        run(&mut s, "sketch.line", json!({"points": [[-18.414, 4.644], [16.322, 12.948]], "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": 1, "distance": 5, "operation": "new", "body_name": "A"}));
        let (c, center) = ((turn.det_cos(), turn.det_sin()), [1.165, -49.141 + up]);
        let u = [major[0] * c.0 - major[1] * c.1, major[0] * c.1 + major[1] * c.0];
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.ellipse", json!({"center": center, "major": [center[0] + u[0], center[1] + u[1]], "minor_radius": 5.784}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": 3, "distance": 5, "operation": "new", "body_name": "B"}));
        let far = [center[0] - u[0], center[1] - u[1], 0.0];
        let (conic, ellipse) =
            (json!({"type": "edge", "body": "A", "point": [-3.620958015267178, 7.43175, 0]}), json!({"type": "edge", "body": "B", "point": far}));
        // The walls stand on these edges side by side, so they are as far apart.
        let conic_wall = json!({"type": "face", "body": "A", "point": [-3.620958015267178, 7.43175, 2.5]});
        let ellipse_wall = json!({"type": "face", "body": "B", "point": [far[0], far[1], 2.5]});
        for pair in
            [vec![conic.clone(), ellipse.clone()], vec![ellipse, conic.clone()], vec![conic, ellipse_wall.clone()], vec![conic_wall, ellipse_wall]]
        {
            let r = measure(&mut s, pair);
            assert!(close(&r["distance_mm"], want, 1e-6), "{r}: want {want}");
            assert!(r.get("closest_exact").is_none(), "{r}");
        }
    }
}

/// The two rims of a wall shelled inside a spline side run at one distance: the search can't prove
/// the last bit of it, keeps the distance it found on the exact edges and says how much less it
/// could be (#42337).
#[test]
fn the_rims_of_a_shelled_spline_wall_say_how_far_their_distance_is_proved() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [20, 8], [40, -4], [60, 9], [80, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40], [80, -40], [80, 0]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "A"}));
    run(&mut s, "solid.shell", json!({"faces": [[40, -20, 10]], "thickness": 2}));
    // The spline passes (40, 2.25) at its middle, and the inner rim runs 2 below it.
    let rim = |y: f64| json!({"type": "edge", "body": "A", "point": [40, y, 10]});
    let r = measure(&mut s, vec![rim(2.25), rim(0.25)]);
    assert!(close(&r["distance_mm"], 2.0, 1e-4), "{r}");
    assert_eq!(r["closest_exact"], false, "{r}");
    assert!(r["closest_note"].as_str().is_some_and(|n| n.starts_with("approximate") && n.contains("mm less")), "{r}");
}

/// An arc 0.5e-3 rad short of a full turn is measured as an arc, not as the whole circle. The
/// ellipse (semi-axes 10 and 4, centred at (5, 0)) comes nearest a whole circle of radius 20
/// about the origin at (20, 0), 5 away; the arc's missing piece is centred there, so the arc
/// comes nearest at an end, (20·cos 0.25e-3, ±20·sin 0.25e-3), and the distance is that end's
/// to the ellipse (Eberly's), a little over 5. Exact.
#[test]
fn a_sketch_ellipse_against_an_arc_just_short_of_a_full_turn_measures_the_arc() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let e = run(&mut s, "sketch.ellipse", json!({"center": [5, 0], "major": [15, 0], "minor_radius": 4}))["curves"][0].as_str().unwrap().to_string();
    let half: f64 = 0.25e-3;
    let (c, sn) = (cad_geom::det::cos(half), cad_geom::det::sin(half));
    let (start, end) = ([20.0 * c, 20.0 * sn], [20.0 * c, -20.0 * sn]);
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": start, "end": end}));
    let arc = arc["curves"][0].as_str().unwrap_or_else(|| panic!("{arc}")).to_string();
    run(&mut s, "sketch.finish", json!({}));
    let r = measure(&mut s, vec![json!({"type": "sketch_curve", "id": e}), json!({"type": "sketch_curve", "id": arc})]);
    let ellipse = cad_geom::ellipse_distance::Ellipse {
        center: cad_values::Vec3::new(5.0, 0.0, 0.0),
        u: cad_values::Vec3::new(10.0, 0.0, 0.0),
        v: cad_values::Vec3::new(0.0, 4.0, 0.0),
    };
    let tip = cad_values::Vec3::new(start[0], start[1], 0.0);
    let want = cad_geom::vec_geom::Vec3Geom::dist(ellipse.nearest(tip), tip);
    assert!(want > 5.0 + 1e-9, "{want}: the end is further than the whole circle's 5");
    assert!(close(&r["distance_mm"], want, 1e-9), "{r}: want {want}");
    assert!(r.get("closest_exact").is_none(), "{r}");
}

/// A measure whose ellipse search is cancelled stops promptly and says so. A round sketch
/// ellipse against a concentric circle is the same distance all round, the search's slowest case
/// (it runs to its split limit); with the watch over the work saying stop, the measure is
/// refused as cancelled, well before the search could finish.
#[test]
fn a_cancelled_ellipse_measure_returns_promptly() {
    struct Stop;
    impl solidcraft_kernel::watch::Watch for Stop {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let e = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 10}))["curves"][0].as_str().unwrap().to_string();
    let c = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    let c = c["curves"][0].as_str().unwrap_or_else(|| panic!("{c}")).to_string();
    run(&mut s, "sketch.finish", json!({}));
    let items = json!({"items": [{"type": "sketch_curve", "id": e}, {"type": "sketch_curve", "id": c}]});
    let started = std::time::Instant::now();
    let r = solidcraft_kernel::watch::watching(std::sync::Arc::new(Stop), || s.execute("inspect.measure", &items));
    let took = started.elapsed();
    assert!(matches!(r, Err(crate::EngineError::Cancelled(_))), "{r:?}");
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

/// #2668: a translated plate with an off-centre bore has a mass centre that moves away
/// from the removed cylinder. Its volume, surface area and first moments are analytic.
#[test]
fn mass_properties_of_a_translated_plate_with_an_off_centre_bore() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [100, -70, 20], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [115, -40, 19], "operation": "cut"}));
    let r = run(&mut s, "inspect.measure", json!({}));
    let b = &r["bodies"][0];
    let hole = PI * 25.0 * 10.0;
    let volume = 24000.0 - hole;
    let area = 2.0 * (60.0 * 40.0 + 60.0 * 10.0 + 40.0 * 10.0) - 2.0 * PI * 25.0 + TAU * 5.0 * 10.0;
    let center = [(24000.0 * 130.0 - hole * 115.0) / volume, (24000.0 * -50.0 + hole * 40.0) / volume, 25.0];
    assert_eq!(r["body_count"], 1, "{r}");
    assert_eq!(b["closed"], true, "{r}");
    assert!(close(&b["volume_mm3"], volume, 1e-6), "{r}");
    assert!(close(&b["area_mm2"], area, 1e-6), "{r}");
    for (i, (lo, hi)) in [(100.0, 160.0), (-70.0, -30.0), (20.0, 30.0)].into_iter().enumerate() {
        assert!(close(&b["center_of_mass"][i], center[i], 1e-6), "{r}");
        assert!(close(&b["bbox"]["min"][i], lo, 1e-6), "{r}");
        assert!(close(&b["bbox"]["max"][i], hi, 1e-6), "{r}");
    }
}

/// Draws a sketch curve with `command` and gives its pick in sketch `sketch`.
fn drawn_curve(s: &mut Session, sketch: &Value, command: &str, params: Value) -> Value {
    let made = run(s, command, params);
    assert!(made["curves"][0].is_string(), "{made}");
    json!({"type": "external_sketch_curve", "sketch": sketch, "id": made["curves"][0]})
}

/// A sketch curve's length as Measure gives it, or why it gives none.
fn curve_length(s: &mut Session, curve: &Value) -> Result<f64, String> {
    let r = s.execute("inspect.measure", &json!({"items": [curve]})).map_err(|e| e.to_string())?;
    r["items"][0]["length_mm"].as_f64().ok_or_else(|| r.to_string())
}

/// The length of the parabola with control points (0, 0), (10, 20) and (20, 0): the integral of
/// √(20² + (40 − 80t)²) over t from 0 to 1, which is 10√5 + 5 asinh 2.
fn parabola_length() -> f64 {
    10.0 * 5f64.sqrt() + 5.0 * 2f64.det_asinh()
}

/// #30971: a sketch spline is as long as the body edges it makes when it is extruded: fit point
/// and control point splines, open (closed by a line along y = 0) and closed.
#[test]
fn a_sketch_spline_is_as_long_as_the_edge_it_extrudes_to() {
    let ring = json!([[30, 0], [15, 20], [-15, 20], [-30, 0], [-15, -20], [15, -20]]);
    for (command, params, open) in [
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [10, 12], [30, 12], [40, 0]]}), true),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [5, 20], [20, 5], [35, 20], [40, 0]]}), true),
        ("sketch.spline.control_point_5", json!({"points": [[0, 0], [5, 20], [12, 30], [20, 5], [30, 25], [38, 20], [40, 0]]}), true),
        ("sketch.spline.fit_point", json!({"points": ring, "periodic": true}), false),
        ("sketch.spline.control_point", json!({"points": ring, "periodic": true}), false),
    ] {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
        let spline = drawn_curve(&mut s, &sketch, command, params.clone());
        if open {
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let length = curve_length(&mut s, &spline);
        run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "new"}));
        let name = body(&s);
        let picks: Vec<Value> = {
            let st = s.model.state();
            let m = st.bodies.first().unwrap().mesh();
            let along_spline = |e: &[Vec3]| e.iter().all(|p| p.z.abs() < 1e-9) && !e.iter().all(|p| p.y.abs() < 1e-9);
            m.edges
                .iter()
                .enumerate()
                .filter(|(_, e)| along_spline(e))
                .map(|(i, e)| json!({"type": "edge", "body": name, "index": i, "point": e[e.len() / 2]}))
                .collect()
        };
        assert!(!picks.is_empty(), "{command} {params}: the spline makes an edge");
        let edges: f64 = picks.into_iter().map(|pick| measure(&mut s, vec![pick])["items"][0]["length_mm"].as_f64().unwrap()).sum();
        assert!(length.as_ref().is_ok_and(|l| (l - edges).abs() < 1e-6), "{command} {params}: {length:?}, its edges are {edges} long");
    }
}

/// #30971: splines and conics whose length has a closed form. A degree 2 spline on three control
/// points and a conic of rho 0.5 are both the parabola of [`parabola_length`]; a degree 1 spline
/// is its control polygon, here 5 + 6.
#[test]
fn a_sketch_spline_or_conic_measures_its_closed_form_length() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].clone();
    for (command, params, want) in [
        ("sketch.spline.control_point", json!({"points": [[0, 0], [10, 20], [20, 0]], "degree": 2}), parabola_length()),
        ("sketch.conic", json!({"start": [0, 50], "end": [20, 50], "apex": [10, 70], "rho": 0.5}), parabola_length()),
        ("sketch.spline.control_point", json!({"points": [[50, 0], [53, 4], [53, 10]], "degree": 1}), 11.0),
    ] {
        let curve = drawn_curve(&mut s, &sketch, command, params);
        let length = curve_length(&mut s, &curve);
        assert!(length.as_ref().is_ok_and(|l| (l - want).abs() < 1e-6), "{command}: {length:?}, want {want}");
    }
}

/// #30971: a spline in a component that is moved and turned keeps its length.
#[test]
fn a_sketch_spline_in_a_moved_component_keeps_its_length() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    let spline = drawn_curve(&mut s, &sketch, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 20], [20, 0]], "degree": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [30, 5, 2], "axis": [1, 2, 0], "angle": "35 deg"}));
    let placed = s.world_state().unwrap().sketch(sketch.as_u64().unwrap()).unwrap().plane.origin;
    assert!(placed.dist(Vec3::ZERO) > 1.0, "the sketch moved with its component: {placed:?}");
    let length = curve_length(&mut s, &spline);
    let want = parabola_length();
    assert!(length.as_ref().is_ok_and(|l| (l - want).abs() < 1e-6), "{length:?}, want {want}");
}

/// `a` and `b` measured both ways round: the distance is `want` each way, the ends swap, and
/// neither is marked approximate. Returns the point on `a`.
fn exact_both_ways(s: &mut Session, a: &Value, b: &Value, want: f64) -> Vec3 {
    let there = measure(s, vec![a.clone(), b.clone()]);
    let back = measure(s, vec![b.clone(), a.clone()]);
    let at = |v: &Value| Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap());
    for r in [&there, &back] {
        assert!(close(&r["distance_mm"], want, 1e-6), "want {want}: {r}");
        assert!(r.get("closest_exact").is_none(), "{r}");
        assert!((at(&r["from"]).dist(at(&r["to"])) - want).abs() < 1e-6, "the ends are that far apart: {r}");
    }
    assert!(at(&there["from"]).dist(at(&back["to"])) < 1e-4, "{there} and {back}");
    at(&there["from"])
}

/// A sketch spline or conic measures its exact distance to every other kind of item. Each curve is
/// the parabola y = 2x − x²/10 from (0, 0) over its top (10, 10) to (20, 0), as a degree 2 spline,
/// a cubic one (the same curve raised in degree) and a conic; every item lies straight above the
/// top, where the parabola curves away from it, so the gap is read off the numbers.
#[test]
fn a_sketch_spline_or_conic_measures_its_exact_distance_to_other_items() {
    let third = 40.0 / 3.0;
    for (command, params) in [
        ("sketch.spline.control_point", json!({"points": [[0, 0], [10, 20], [20, 0]], "degree": 2})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [20.0 / 3.0, third], [third, third], [20, 0]], "degree": 3})),
        ("sketch.conic", json!({"start": [0, 0], "end": [20, 0], "apex": [10, 20], "rho": 0.5})),
    ] {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
        let curve = drawn_curve(&mut s, &sketch, command, params);
        let line = drawn_curve(&mut s, &sketch, "sketch.line", json!({"points": [[-5, 13], [25, 13]]}));
        let circle = drawn_curve(&mut s, &sketch, "sketch.circle.center", json!({"center": [10, 30], "radius": 5}));
        let ellipse = drawn_curve(&mut s, &sketch, "sketch.ellipse", json!({"center": [10, 50], "major": [18, 50], "minor_radius": 4}));
        let above = drawn_curve(&mut s, &sketch, "sketch.spline.control_point", json!({"points": [[0, 80], [10, 60], [20, 80]], "degree": 2}));
        run(&mut s, "sketch.point", json!({"point": [10, 17], "id": "over", "connect": false}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [-10, 100, -5], "body_name": "Block"}));
        let near_side = |p: Vec3| (p.y - 100.0).abs() < 1e-9;
        let items = [
            (line, 3.0),
            (circle, 15.0),
            (ellipse, 36.0),
            (above, 60.0),
            (json!({"type": "external_sketch_point", "sketch": sketch, "id": "over"}), 7.0),
            (flat(&s, near_side), 90.0),
            (edge(&s, |p| near_side(p) && (p.z - 5.0).abs() < 1e-9), 90f64.det_hypot(5.0)),
            (json!({"type": "body", "name": "Block"}), 90.0),
        ];
        for (item, want) in items {
            let top = exact_both_ways(&mut s, &curve, &item, want);
            assert!(top.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-3, "{command} against {item}: nearest at its top, not {top:?}");
        }
        // The X axis runs through both of the curve's ends.
        exact_both_ways(&mut s, &curve, &json!({"type": "axis", "name": "X"}), 0.0);
    }
}

/// A spline's distance is the least over all its pieces, not one piece's: against points and small
/// circles all round a wavy open spline and a closed one, it is never more than that of the
/// nearest of 401 points on each piece, and at most a micrometre less.
#[test]
fn a_sketch_spline_of_many_pieces_measures_its_nearest_piece() {
    let ring = json!([[30, 0], [15, 20], [-15, 20], [-30, 0], [-15, -20], [15, -20]]);
    let wave = json!([[-40, 0], [-30, 18], [-20, -18], [-10, 18], [0, -18], [10, 18], [20, -18], [30, 18], [40, 0]]);
    for (command, params) in [
        ("sketch.spline.fit_point", json!({"points": wave.clone()})),
        ("sketch.spline.control_point", json!({"points": wave})),
        ("sketch.spline.fit_point", json!({"points": ring.clone(), "periodic": true})),
        ("sketch.spline.control_point", json!({"points": ring, "periodic": true})),
    ] {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
        let spline = drawn_curve(&mut s, &sketch, command, params.clone());
        let probes = [[0.0, 0.0], [3.0, 4.0], [-22.0, 7.0], [35.0, 30.0], [-50.0, -9.0], [8.0, -27.0]];
        let mut drawn_circles = Vec::new();
        for (i, at) in probes.iter().enumerate() {
            run(&mut s, "sketch.point", json!({"point": at, "id": format!("probe{i}"), "connect": false}));
            drawn_circles.push(drawn_curve(&mut s, &sketch, "sketch.circle.center", json!({"center": at, "radius": 0.25})));
        }
        run(&mut s, "sketch.finish", json!({}));
        let drawn: Vec<cad_values::Vec2> = {
            let st = s.world_state().unwrap();
            let sk = &st.sketch(sketch.as_u64().unwrap()).unwrap().sketch;
            let index = sk.curve_index(spline["id"].as_str().unwrap()).unwrap();
            let pieces = sk.exact_segs(index).unwrap();
            pieces.iter().flat_map(|piece| (0..=400).map(|k| piece.point_at(f64::from(k) / 400.0))).collect()
        };
        for (i, at) in probes.iter().enumerate() {
            let sampled = drawn.iter().map(|p| (p.x - at[0]).det_hypot(p.y - at[1])).fold(f64::INFINITY, f64::min);
            let point = json!({"type": "external_sketch_point", "sketch": sketch, "id": format!("probe{i}")});
            // A circle about the same point is nearer by its radius, by the curve-to-curve solve.
            let circle = drawn_circles[i].clone();
            for (other, nearer) in [(point, 0.0), (circle, 0.25)] {
                let r = measure(&mut s, vec![spline.clone(), other]);
                let (d, want) = (r["distance_mm"].as_f64().unwrap(), sampled - nearer);
                assert!(d <= want + 1e-9 && d > want - 1e-3, "{command} {params} from {at:?}: {d}, sampled {want}");
                assert!(r.get("closest_exact").is_none(), "{r}");
            }
        }
    }
}

/// What a spline is measured against without an exact solve is said to be approximate: a datum
/// plane and a square sketch region. A region is measured to its outline, so a round one is exact.
#[test]
fn a_sketch_spline_against_a_plane_or_a_square_region_says_it_is_approximate() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    let spline = drawn_curve(&mut s, &sketch, "sketch.spline.control_point", json!({"points": [[0, 5], [10, 25], [20, 5]], "degree": 2}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 40], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let square = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    drawn_curve(&mut s, &square, "sketch.line", json!({"points": [[0, 40], [20, 40], [20, 60], [0, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    exact_both_ways(&mut s, &spline, &json!({"type": "profile", "sketch": sketch, "index": 0}), 20.0);
    for (other, want) in [(json!({"type": "plane", "name": "XZ"}), 5.0), (json!({"type": "profile", "sketch": square, "index": 0}), 25.0)] {
        let r = measure(&mut s, vec![spline.clone(), other]);
        assert!(close(&r["distance_mm"], want, 0.1), "{r}: want about {want}");
        assert_eq!(r["closest_exact"], false, "{r}");
        assert!(r["closest_note"].as_str().is_some_and(|n| n.starts_with("approximate")), "{r}");
    }
}

/// `a` and `b` measured both ways round: both say the distance is approximate, or neither does.
fn approximate_both_ways(s: &mut Session, a: &Value, b: &Value, approximate: bool) {
    for items in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
        let r = measure(s, items);
        assert!(r["distance_mm"].is_number(), "{r}");
        assert_eq!(r.get("closest_exact"), approximate.then_some(&json!(false)), "{a} and {b}: {r}");
        assert_eq!(r["closest_note"].as_str().is_some_and(|n| n.starts_with("approximate")), approximate, "{r}");
    }
}

/// Three pairs of a sketch conic and another curve that measured 10.08, 11.68 and 0.95 mm too large
/// before the kernel proved its answer (#42337). The distances wanted are from a dense search over
/// both curves, refined.
#[test]
fn a_sketch_conic_and_another_curve_are_measured_where_they_come_nearest() {
    let conic =
        |start: [f64; 2], end: [f64; 2], apex: [f64; 2], rho: f64| ("sketch.conic", json!({"start": start, "end": end, "apex": apex, "rho": rho}));
    for (first, second, want) in [
        (
            conic([3.546, -169.232], [165.2614, -154.4482], [-149.3354, -52.5422], 0.786),
            ("sketch.circle.center", json!({"center": [97.0829, -15.2472], "radius": 76.45})),
            35.15110151,
        ),
        (
            conic([105.9232, -50.9211], [-116.6672, 119.0345], [181.8739, -146.4918], 0.783),
            conic([-30.6266, -166.5181], [-143.4502, -126.528], [-87.0228, 21.9385], 0.348),
            131.36536522,
        ),
        (
            conic([-17.156, 14.2325], [6.9536, -1.6344], [10.3833, -1.9574], 0.873),
            (
                "sketch.arc.three_point",
                json!({
                    "start": [-48.800159097598936, -35.932556905277735],
                    "through": [-30.628350369207233, -44.81698839668847],
                    "end": [-36.53024769839216, -25.46975698486669]
                }),
            ),
            43.09665637,
        ),
    ] {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
        let a = drawn_curve(&mut s, &sketch, first.0, first.1);
        let b = drawn_curve(&mut s, &sketch, second.0, second.1);
        run(&mut s, "sketch.finish", json!({}));
        approximate_both_ways(&mut s, &a, &b, false);
        let r = measure(&mut s, vec![a, b]);
        assert!(close(&r["distance_mm"], want, 1e-6), "{r}: want {want}");
    }
}

/// A sketch spline that runs beside a shelled wall's rim at one distance: the kernel can't prove the
/// last bit of it, and the reply says so as it does for two edges.
#[test]
fn a_sketch_spline_beside_an_edge_says_how_far_its_distance_is_proved() {
    let mut s = Session::default();
    let points = json!([[0, 0], [20, 8], [40, -4], [60, 9], [80, 0]]);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40], [80, -40], [80, 0]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "A"}));
    run(&mut s, "solid.shell", json!({"faces": [[40, -20, 10]], "thickness": 2}));
    // The same spline again, on the plane of the open rim.
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}))["sketch"].clone();
    let spline = drawn_curve(&mut s, &sketch, "sketch.spline.control_point", json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    let inner = json!({"type": "edge", "body": "A", "point": [40, 0.25, 10]});
    approximate_both_ways(&mut s, &spline, &inner, true);
    let r = measure(&mut s, vec![spline, inner]);
    assert!(close(&r["distance_mm"], 2.0, 1e-4), "{r}");
    assert!(r["closest_note"].as_str().is_some_and(|n| n.contains("mm less")), "{r}");
}

/// Only a conic and a curved face or body are approximate, as the kernel doesn't prove those: a conic
/// is exact against another curve, a point, a line, an axis and a box, and a spline against
/// everything but a body with a conic edge. A cylinder's flat end is curved too, by its rim.
#[test]
fn a_sketch_conic_is_approximate_only_against_curved_faces_and_bodies() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    let conic = drawn_curve(&mut s, &sketch, "sketch.conic", json!({"start": [0, 0], "end": [20, 0], "apex": [10, 20], "rho": 0.7}));
    let spline = drawn_curve(&mut s, &sketch, "sketch.spline.control_point", json!({"points": [[0, -10], [10, -30], [20, -10]], "degree": 2}));
    let line = drawn_curve(&mut s, &sketch, "sketch.line", json!({"points": [[-5, 23], [25, 23]]}));
    let ellipse = drawn_curve(&mut s, &sketch, "sketch.ellipse", json!({"center": [10, 50], "major": [18, 50], "minor_radius": 4}));
    run(&mut s, "sketch.point", json!({"point": [10, 27], "id": "over", "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [-10, 100, -5], "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, 150, -5], "radius": 8, "height": 10, "operation": "new", "body_name": "Rod"}));
    let closed = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    drawn_curve(&mut s, &closed, "sketch.conic", json!({"start": [60, 0], "end": [80, 0], "apex": [70, 20], "rho": 0.7}));
    drawn_curve(&mut s, &closed, "sketch.line", json!({"points": [[80, 0], [60, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": closed, "distance": 5, "operation": "new", "body_name": "Hill"}));

    let point = json!({"type": "external_sketch_point", "sketch": sketch, "id": "over"});
    let body = |name: &str| json!({"type": "body", "name": name});
    let near_side = |p: Vec3| (p.y - 100.0).abs() < 1e-9;
    let (side, rim) = (flat(&s, near_side), edge(&s, |p| near_side(p) && (p.z - 5.0).abs() < 1e-9));
    let end = json!({"type": "face", "body": "Rod", "point": [10, 150, 5]});
    let axis = json!({"type": "axis", "name": "X"});
    for (other, with_conic, with_spline) in [
        (&point, false, false),
        (&line, false, false),
        (&axis, false, false),
        (&side, false, false),
        (&rim, false, false),
        (&body("Block"), false, false),
        (&ellipse, false, false),
        (&end, true, false),
        (&body("Rod"), true, false),
        (&body("Hill"), true, true),
    ] {
        approximate_both_ways(&mut s, &conic, other, with_conic);
        approximate_both_ways(&mut s, &spline, other, with_spline);
    }
    approximate_both_ways(&mut s, &conic, &spline, false);
}

/// Three or more items measure as round ones only, a spline among them or not.
#[test]
fn a_sketch_spline_among_three_items_is_refused() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    let spline = drawn_curve(&mut s, &sketch, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0]]}));
    let circle = drawn_curve(&mut s, &sketch, "sketch.circle.center", json!({"center": [60, 0], "radius": 5}));
    let other = drawn_curve(&mut s, &sketch, "sketch.circle.center", json!({"center": [80, 0], "radius": 5}));
    let err = s.execute("inspect.measure", &json!({"items": [spline, circle, other]})).unwrap_err().to_string();
    assert!(err.contains(crate::schema::inspect::MEASURE_ITEM_COUNT), "{err}");
}

/// Two sketches with a point `corner5` each, a `corner1` in the first only and a `corner9` in the
/// second only.
pub(crate) fn two_sketches_sharing_a_point_id(s: &mut Session) -> (u64, u64) {
    let first = run(s, "sketch.create", json!({"plane": "XY", "name": "First"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.point", json!({"point": [10, 20], "id": "corner1", "connect": false}));
    run(s, "sketch.point", json!({"point": [30, 40], "id": "corner5", "connect": false}));
    run(s, "sketch.finish", json!({}));
    let second = run(s, "sketch.create", json!({"plane": "XY", "offset": 50, "name": "Second"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.point", json!({"point": [70, 80], "id": "corner5", "connect": false}));
    run(s, "sketch.point", json!({"point": [90, 10], "id": "corner9", "connect": false}));
    run(s, "sketch.finish", json!({}));
    (first, second)
}

/// A sketch point measured with its `sketch` is that sketch's point: never the point of the same
/// id in another sketch, and a point the sketch doesn't have is refused, naming the sketch.
#[test]
fn a_sketch_point_measured_with_its_sketch_is_that_sketchs_point() {
    let mut s = Session::default();
    let (first, second) = two_sketches_sharing_a_point_id(&mut s);
    let point = |sketch: Value, id: &str| json!({"type": "sketch_point", "sketch": sketch, "id": id});
    let at = |s: &mut Session, item: Value| measure(s, vec![item])["items"][0]["position"].clone();
    let near = |v: &Value, want: [f64; 3]| v.as_array().is_some_and(|a| a.len() == 3 && a.iter().zip(want).all(|(x, w)| close(x, w, 1e-9)));

    let own = at(&mut s, point(json!(first), "corner5"));
    assert!(near(&own, [30.0, 40.0, 0.0]), "the first sketch's corner5, not the second's: {own}");
    let other = at(&mut s, point(json!(second), "corner5"));
    assert!(near(&other, [70.0, 80.0, 50.0]), "{other}");
    // An id that already names the same sketch is taken as it is.
    let named = at(&mut s, point(json!(first), &format!("{first}:corner5")));
    assert!(near(&named, [30.0, 40.0, 0.0]), "{named}");
    // Without a sketch, the point is found as before: the latest sketch that has it.
    let found = at(&mut s, json!({"type": "sketch_point", "id": "corner5"}));
    assert!(near(&found, [70.0, 80.0, 50.0]), "{found}");

    // A sketch without that point refuses it; the first sketch's corner1 does not stand in.
    let measure_err = |s: &mut Session, item: Value| s.execute("inspect.measure", &json!({"items": [item]})).unwrap_err().to_string();
    let err = measure_err(&mut s, point(json!(second), "corner1"));
    assert!(err.contains(&format!("sketch {second} has no point `corner1`")), "{err}");
    let err = measure_err(&mut s, point(json!(999_999), "corner1"));
    assert!(err.contains("no sketch 999999"), "{err}");
    let err = measure_err(&mut s, point(json!("first"), "corner1"));
    assert!(err.contains("`sketch` must be a sketch id"), "{err}");
    // An id naming another sketch than `sketch` is refused, not read as a point of `sketch`.
    let err = measure_err(&mut s, point(json!(first), &format!("{second}:corner5")));
    assert!(err.contains(&format!("`sketch` {first} and id `{second}:corner5` name different sketches")), "{err}");
}

/// A circle square to a datum plane it stands off is measured from its exact nearest point (centres
/// 40 and 30 off, radius 5: 35 and 25). One the plane cuts, or that lies along it, is measured
/// along its drawn polyline, and says so: a sketch circle and a body's rim alike.
#[test]
fn a_circle_measures_to_the_datum_plane_and_is_marked_approximate_where_it_is() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let mut circle = |centre: [f64; 2]| {
        let c = run(&mut s, "sketch.circle.center", json!({"center": centre, "radius": 5}));
        json!({"type": "sketch_curve", "id": c["curves"][0]})
    };
    let (off, across) = (circle([30.0, 40.0]), circle([80.0, 2.0]));
    run(&mut s, "solid.cylinder", json!({"base": [-30, 1, 10], "radius": 5, "height": 10, "operation": "new", "body_name": "Pin"}));
    let rim = json!({"type": "edge", "body": "Pin", "point": [-25, 1, 10]});
    let mut to = |item: &Value, plane: &str| run(&mut s, "inspect.measure", json!({"items": [item, {"type": "plane", "name": plane}]}));
    let value = |r: &Value, key: &str, i: usize| r[key][i].as_f64().unwrap_or(f64::NAN);
    for (item, plane, want, exact) in [(&off, "XZ", 35.0, true), (&rim, "XY", 10.0, false), (&rim, "YZ", 25.0, true)] {
        let r = to(item, plane);
        assert!(close(&r["distance_mm"], want, if exact { 1e-9 } else { 0.05 }), "{plane} {r}");
        assert_eq!(r["closest_exact"], if exact { Value::Null } else { json!(false) }, "{plane} {r}");
    }
    // Cut by XZ: 0, at one point on the plane and on the circle (within the polyline's chords).
    for (item, x, y) in [(&across, 80.0, 2.0), (&rim, -30.0, 1.0)] {
        let r = to(item, "XZ");
        assert!(close(&r["distance_mm"], 0.0, 1e-9) && r["closest_exact"] == false, "{r}");
        assert_eq!(r["from"], r["to"], "{r}");
        assert!(value(&r, "from", 1).abs() < 1e-9, "{r}");
        let from_axis = (value(&r, "from", 0) - x).det_hypot(value(&r, "from", 1) - y);
        assert!((from_axis - 5.0).abs() < 0.05, "{from_axis} {r}");
    }
}

/// A datum plane runs on for ever: a body, a cylinder face or a sphere face measured against it
/// is as far from it as its nearest point, not as far as the point where the plane is drawn
/// (the origin). Each part stands well off the origin, so the two answers differ.
#[test]
fn a_body_or_a_curved_face_measures_to_the_datum_plane_not_to_its_origin() {
    let mut s = Session::default();
    let cube = |s: &mut Session, name: &str, z: f64| {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 40, z], "operation": "new", "body_name": name}));
    };
    cube(&mut s, "Above", 5.0);
    cube(&mut s, "Across", -5.0);
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [30, -40, 20], "operation": "new", "body_name": "Ball"}));
    run(&mut s, "solid.cylinder", json!({"base": [-30, 40, 10], "radius": 3, "height": 10, "operation": "new", "body_name": "Pin"}));
    let to = |s: &mut Session, item: Value, plane: &str| {
        let r = run(s, "inspect.measure", json!({"items": [item, {"type": "plane", "name": plane}]}));
        (r["distance_mm"].as_f64().unwrap_or(f64::NAN), r)
    };
    let body = |name: &str| json!({"type": "body", "name": name});
    // The box's underside is 5 above XY; its far side of the plane is nothing.
    let (d, r) = to(&mut s, body("Above"), "XY");
    assert!((d - 5.0).abs() < 1e-9, "{r}");
    assert!((r["from"][2].as_f64().unwrap_or(f64::NAN) - 5.0).abs() < 1e-9 && r["to"][2].as_f64().unwrap_or(f64::NAN).abs() < 1e-9, "{r}");
    // A box the plane passes through touches it; the plane named first reads the same.
    let (d, r) = to(&mut s, body("Across"), "XY");
    assert!(d.abs() < 1e-9, "{r}");
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "plane", "name": "XY"}, body("Above")]}));
    assert!((r["distance_mm"].as_f64().unwrap_or(f64::NAN) - 5.0).abs() < 1e-9, "{r}");
    assert!(r["from"][2].as_f64().unwrap_or(f64::NAN).abs() < 1e-9 && (r["to"][2].as_f64().unwrap_or(f64::NAN) - 5.0).abs() < 1e-9, "{r}");
    // The ball (centre 20 above XY): its lowest point is 15 above XY, on its exact surface.
    let (d, r) = to(&mut s, body("Ball"), "XY");
    assert!((d - 15.0).abs() < 1e-6 && r["closest_exact"].is_null(), "{r}");
    let ball = Vec3::new(30.0, -40.0, 20.0);
    assert!((at(&r, "from").dist(ball) - 5.0).abs() < 1e-6 && (at(&r, "from").z - 15.0).abs() < 1e-6, "{r}");
    assert!(at(&r, "to").z.abs() < 1e-9, "{r}");
    // A face is read off the display mesh, and says so.
    let (d, r) = to(&mut s, json!({"type": "face", "body": "Ball", "point": [30, -40, 25]}), "XY");
    assert!((d - 15.0).abs() < 0.1 && r["closest_exact"] == false, "{r}");
    // The pin's side stands 40 - 3 from the XZ plane: exactly, as its circle does.
    let (d, r) = to(&mut s, json!({"type": "face", "body": "Pin", "point": [-27, 40, 15]}), "XZ");
    assert!((d - 37.0).abs() < 1e-9 && r["closest_exact"].is_null(), "{r}");
    let (d, r) = to(&mut s, body("Pin"), "XZ");
    assert!((d - 37.0).abs() < 1e-6 && r["closest_exact"].is_null(), "{r}");
    // Turned, the ball's lowest point is no corner of its display mesh.
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [90, -40, 20], "operation": "new", "body_name": "Turned"}));
    run(&mut s, "solid.move", json!({"bodies": ["Turned"], "axis": [1, 0, 0], "angle": "17.3 deg"}));
    let (sin, cos) = 17.3_f64.to_radians().det_sin_cos();
    let (d, r) = to(&mut s, body("Turned"), "XY");
    let x = at(&r, "from");
    assert!((d - (20.0 * cos - 40.0 * sin - 5.0)).abs() < 1e-6 && r["closest_exact"].is_null(), "{r}");
    assert!((x.z - d).abs() < 1e-6 && at(&r, "to").z.abs() < 1e-9, "{r}");
    // A ball the plane cuts: 0, at a point that is on the ball and on the plane.
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [-60, -60, 3], "operation": "new", "body_name": "Cut"}));
    let (d, r) = to(&mut s, body("Cut"), "XY");
    let x = at(&r, "from");
    assert!(d.abs() < 1e-9 && r["closest_exact"].is_null() && x == at(&r, "to"), "{r}");
    assert!(x.z.abs() < 1e-6 && (x.dist(Vec3::new(-60.0, -60.0, 3.0)) - 5.0).abs() < 1e-6, "{r}");
    // One body in two pieces, one each side of the plane, meets it nowhere.
    cube(&mut s, "Split", 100.0);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 40, -18], "operation": "new", "body_name": "Under"}));
    run(&mut s, "solid.combine", json!({"target": "Split", "tools": ["Under"], "operation": "join"}));
    let (d, r) = to(&mut s, body("Split"), "XY");
    assert!((d - 8.0).abs() < 1e-6 && (at(&r, "from").z + 8.0).abs() < 1e-6, "{r}");
}

/// The greatest distance to a datum plane is the height of the item's farthest point off it, not
/// the way to where the plane is drawn (its origin).
#[test]
fn the_farthest_distance_to_a_datum_plane_is_the_height_above_it() {
    let mut s = Session::default();
    let cube = |s: &mut Session, name: &str, z: f64| {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 40, z], "operation": "new", "body_name": name}));
    };
    cube(&mut s, "Above", 5.0);
    cube(&mut s, "Below", -18.0);
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [90, -40, 20], "operation": "new", "body_name": "Turned"}));
    run(&mut s, "solid.move", json!({"bodies": ["Turned"], "axis": [1, 0, 0], "angle": "17.3 deg"}));
    run(&mut s, "solid.cylinder", json!({"base": [-30, 40, 10], "radius": 3, "height": 10, "operation": "new", "body_name": "Pin"}));
    let measure = |s: &mut Session, a: Value, b: Value| run(s, "inspect.measure", json!({"items": [a, b]}));
    let body = |name: &str| json!({"type": "body", "name": name});
    let plane = |name: &str| json!({"type": "plane", "name": name});
    let max = |r: &Value| r["max"].as_f64().unwrap_or(f64::NAN);
    let (sin, cos) = 17.3_f64.to_radians().det_sin_cos();
    for (name, on, want) in [("Above", "XY", 15.0), ("Below", "XY", 18.0), ("Turned", "XY", 20.0 * cos - 40.0 * sin + 5.0), ("Pin", "XZ", 43.0)] {
        let r = measure(&mut s, body(name), plane(on));
        assert!((max(&r) - want).abs() < 1e-6, "{name}: {r}");
        // Both ends are on their items: one on the plane, straight below or above the other.
        let (from, to) = (at(&r, "max_from"), at(&r, "max_to"));
        assert!((from.dist(to) - want).abs() < 1e-6, "{name}: {r}");
        assert!(if on == "XY" { to.z.abs() < 1e-9 } else { to.y.abs() < 1e-9 }, "{name}: {r}");
        // The plane named first reads the same, its end first.
        let back = measure(&mut s, plane(on), body(name));
        assert!((max(&back) - want).abs() < 1e-6 && at(&back, "max_to").dist(from) < 1e-6, "{name}: {back}");
    }
    // A face and a corner against the plane, read the same way.
    let r = measure(&mut s, json!({"type": "face", "body": "Pin", "point": [-27, 40, 15]}), plane("XZ"));
    assert!((max(&r) - 43.0).abs() < 0.1, "{r}");
    let r = measure(&mut s, json!({"type": "vertex", "body": "Above", "point": [40, 50, 15]}), plane("XY"));
    assert!((max(&r) - 15.0).abs() < 1e-9, "{r}");
}

/// An axis, and a sketch line along it, measure to the exact wall, rim and body (#37732). The
/// cylinder's centre line is sqrt(6² + 8²) = 10 from the Z axis. At radius 10 the axis touches the
/// wall along z = 2..12, the lower rim at (0, 0, 2) and so the body. At radius 2 each gap is
/// 10 - 2 = 8, at (6, 8) × 8/10 = (4.8, 6.4). A line along the axis from z = 20 up is
/// 20 - 2 = 18 above the radius-10 lower rim, and 20 - 12 = 8 above its wall.
#[test]
fn an_axis_and_a_sketch_line_measure_to_the_exact_wall_rim_and_body() {
    for radius in [10.0, 2.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [6, 8, 2], "height": 10, "radius": radius, "body_name": "Roll"}));
        let rim = json!({"type": "edge", "body": "Roll", "point": [6.0, 8.0 + radius, 2.0]});
        let wall = json!({"type": "face", "body": "Roll", "point": [6.0, 8.0 + radius, 5.0]});
        let body = json!({"type": "body", "name": "Roll"});
        let gap = 10.0 - radius;
        let axis = json!({"type": "axis", "name": "Z"});
        for (other, on_rim) in [(&rim, true), (&wall, false), (&body, false)] {
            for swapped in [false, true] {
                let items = if swapped { vec![other.clone(), axis.clone()] } else { vec![axis.clone(), other.clone()] };
                let r = measure(&mut s, items);
                assert!(close(&r["min"], gap, 1e-7) && close(&r["distance_mm"], gap, 1e-7), "{r}");
                assert!(r["closest_exact"].is_null(), "{r}");
                let (from, to): (Vec3, Vec3) = (serde_json::from_value(r["from"].clone()).unwrap(), serde_json::from_value(r["to"].clone()).unwrap());
                let (on_axis, on_body) = if swapped { (to, from) } else { (from, to) };
                assert!(on_axis.x.abs() < 1e-7 && on_axis.y.abs() < 1e-7, "{r}");
                // At radius 2 the body's nearest points run all the way up its wall.
                if on_rim {
                    assert!((on_body.z - 2.0).abs() < 1e-7, "{r}");
                }
                let k = gap / 10.0;
                assert!((on_body.x - 6.0 * k).abs() < 1e-6 && (on_body.y - 8.0 * k).abs() < 1e-6, "{r}");
            }
        }
    }
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [6, 8, 2], "height": 10, "radius": 10, "body_name": "Roll"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 20], [0, 0, 30]]}));
    let line = json!({"type": "sketch_curve", "id": "w1"});
    let rim = json!({"type": "edge", "body": "Roll", "point": [6, 18, 2]});
    let body = json!({"type": "body", "name": "Roll"});
    for (other, gap) in [(rim, 18.0), (body, 8.0)] {
        for swapped in [false, true] {
            let items = if swapped { vec![other.clone(), line.clone()] } else { vec![line.clone(), other.clone()] };
            let r = measure(&mut s, items);
            assert!(close(&r["min"], gap, 1e-7), "{r}");
        }
    }
}

/// A 60 × 40 × 10 plate with a Ø10 hole through (20, 20) and the vertical corner at (60, 40)
/// rounded to R5: every reading of #44972 has a place on it.
fn marked_plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
    run(s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [20, 20, -1], "operation": "cut"}));
    run(s, "solid.fillet", json!({"edges": [[60, 40, 5]], "radius": 5}));
}

/// How `reading` of the picked `items` is drawn.
fn drawing(s: &Session, items: &[&Value], reading: Reading) -> MeasureDrawing {
    let sels: Vec<Sel> = items.iter().map(|item| serde_json::from_value((*item).clone()).unwrap()).collect();
    s.measure_drawing(&sels, reading).unwrap_or_else(|| panic!("{reading:?} of {items:?} has no drawing"))
}

fn near(a: Vec3, b: [f64; 3]) -> bool {
    a.dist(Vec3::from(b)) < 1e-9
}

/// The two ends of a line, in either order.
fn joins(from: Vec3, to: Vec3, a: [f64; 3], b: [f64; 3]) -> bool {
    (near(from, a) && near(to, b)) || (near(from, b) && near(to, a))
}

#[test]
fn a_straight_edges_length_is_drawn_end_to_end_off_the_material() {
    let mut s = Session::default();
    marked_plate(&mut s);
    let long = edge(&s, |p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
    let MeasureDrawing::Beside { from, to, out } = drawing(&s, &[&long], Reading::Length) else { panic!("beside the edge") };
    assert!(joins(from, to, [0.0, 0.0, 10.0], [60.0, 0.0, 10.0]), "{from:?} {to:?}");
    let half = std::f64::consts::FRAC_1_SQRT_2;
    assert!(near(out.unwrap(), [0.0, -half, half]), "between the front's and the top's normals: {out:?}");
}

#[test]
fn a_rounded_corners_arc_draws_each_of_its_values() {
    let mut s = Session::default();
    marked_plate(&mut s);
    let arc = edge(&s, |p| (p.z - 10.0).abs() < 1e-9 && ((p - Vec3::new(55.0, 35.0, 10.0)).len() - 5.0).abs() < 1e-6);
    let measured = measure(&mut s, vec![arc.clone()]);
    assert!(close(&measured["radius"], 5.0, 1e-9) && close(&measured["angle_deg"], 90.0, 1e-9) && close(&measured["arc_length"], 2.5 * PI, 1e-9));
    let half = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let (middle, far) = ([55.0 + half, 35.0 + half, 10.0], [55.0 - half, 35.0 - half, 10.0]);
    let MeasureDrawing::Across { from, to } = drawing(&s, &[&arc], Reading::Diameter) else { panic!("across") };
    assert!(near(from, far) && near(to, middle), "through the centre onto the arc: {from:?} {to:?}");
    let MeasureDrawing::Across { from, to } = drawing(&s, &[&arc], Reading::Radius) else { panic!("across") };
    assert!(near(from, [55.0, 35.0, 10.0]) && near(to, middle), "{from:?} {to:?}");
    let MeasureDrawing::Arc { mark, radius: Some(radius), .. } = drawing(&s, &[&arc], Reading::Angle) else { panic!("an arc") };
    assert!(near(mark.centre, [55.0, 35.0, 10.0]) && (radius - 5.0).abs() < 1e-9 && (mark.angle - PI / 2.0).abs() < 1e-9, "{mark:?}");
    assert!(joins(mark.at(0.0, radius), mark.at(1.0, radius), [60.0, 35.0, 10.0], [55.0, 40.0, 10.0]), "{mark:?}");
    let MeasureDrawing::Edges { lines, at } = drawing(&s, &[&arc], Reading::Length) else { panic!("the edge") };
    assert!(at.dist(Vec3::from(middle)) < 1e-6, "halfway along it: {at:?}");
    let on = |p: &Vec3| (p.dist(Vec3::new(55.0, 35.0, 10.0)) - 5.0).abs() < 1e-9;
    assert!(lines.len() == 1 && lines[0].iter().all(on) && joins(lines[0][0], *lines[0].last().unwrap(), [60.0, 35.0, 10.0], [55.0, 40.0, 10.0]));
}

#[test]
fn a_hole_walls_size_is_drawn_across_it_level_with_the_pick() {
    let mut s = Session::default();
    marked_plate(&mut s);
    let mut wall = hole(&s, 5.0);
    for z in [2.0, 8.0] {
        wall["point"] = json!([25.0, 20.0, z]);
        let MeasureDrawing::Across { from, to } = drawing(&s, &[&wall], Reading::Diameter) else { panic!("across") };
        assert!(near(from, [15.0, 20.0, z]) && near(to, [25.0, 20.0, z]), "both ends on the wall: {from:?} {to:?}");
        let MeasureDrawing::Across { from, to } = drawing(&s, &[&wall], Reading::Radius) else { panic!("across") };
        assert!(near(from, [20.0, 20.0, z]) && near(to, [25.0, 20.0, z]), "{from:?} {to:?}");
        // Its circumference is the rim nearest the pick, all of it.
        let MeasureDrawing::Edges { lines, .. } = drawing(&s, &[&wall], Reading::Length) else { panic!("the rim") };
        let level = if z < 5.0 { 0.0 } else { 10.0 };
        assert!(lines.iter().flatten().all(|p| (p.dist(Vec3::new(20.0, 20.0, level)) - 5.0).abs() < 1e-9), "{lines:?}");
        let drawn: f64 = lines.iter().map(|line| line.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
        assert!((drawn - 10.0 * PI).abs() < 0.05, "{drawn}");
    }
}

#[test]
fn a_part_walls_sweep_is_drawn_on_the_arc_that_ends_it() {
    let mut s = Session::default();
    marked_plate(&mut s);
    // The rounded corner's wall, not the hole's: both have a radius of 5.
    let point = Vec3::new(55.0, 35.0, 8.0) + Vec3::new(0.6, 0.8, 0.0) * 5.0;
    let index = solidcraft_doc::appearance::face_index_at(s.model.state().body("Plate").unwrap(), point).unwrap();
    let mut wall = json!({"type": "face", "body": "Plate", "index": index, "point": point});
    for (z, level) in [(8.0, 10.0), (1.0, 0.0)] {
        wall["point"] = json!([58.0, 39.0, z]);
        let MeasureDrawing::Arc { mark, radius: Some(radius), .. } = drawing(&s, &[&wall], Reading::Angle) else { panic!("an arc") };
        assert!(near(mark.centre, [55.0, 35.0, level]) && (mark.angle - PI / 2.0).abs() < 1e-9, "{mark:?}");
        assert!(joins(mark.at(0.0, radius), mark.at(1.0, radius), [60.0, 35.0, level], [55.0, 40.0, level]), "{mark:?}");
    }
}

/// Three quarters of a disc with a block across the rim at both ends: every rim is in pieces.
#[test]
fn a_part_walls_sweep_is_drawn_where_its_rims_are_cut_into_pieces() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "body_name": "Disc"}));
    run(&mut s, "solid.box", json!({"corner": [0, -20, -1], "length": 20, "width": 20, "height": 12, "operation": "cut"}));
    for z in [-2, 10] {
        run(&mut s, "solid.box", json!({"corner": [-15, 3, z], "length": 10, "width": 2, "height": 2, "operation": "join"}));
    }
    let body = s.model.state().bodies[0].name.clone();
    for (z, level) in [(9.0, 10.0), (1.0, 0.0)] {
        let st = s.model.state();
        let index = solidcraft_doc::appearance::face_index_at(st.body(&body).unwrap(), Vec3::new(0.0, 10.0, z)).unwrap();
        let wall = json!({"type": "face", "body": body, "index": index, "point": [0.0, 10.0, z]});
        let made = run(&mut s, "inspect.measure", json!({"items": [wall]}));
        assert!((made["items"][0]["angle_deg"].as_f64().unwrap() - 270.0).abs() < 0.1, "{made}");
        let MeasureDrawing::Arc { mark, radius: Some(radius), .. } = drawing(&s, &[&wall], Reading::Angle) else { panic!("an arc") };
        assert!(near(mark.centre, [0.0, 0.0, level]) && (mark.angle - 1.5 * PI).abs() < 1e-9, "{mark:?}");
        assert!(joins(mark.at(0.0, radius), mark.at(1.0, radius), [10.0, 0.0, level], [0.0, -10.0, level]), "{mark:?}");
    }
}

#[test]
fn an_angle_stands_where_the_two_picks_meet_or_at_the_first() {
    let mut s = Session::default();
    marked_plate(&mut s);
    let at = |mut face: Value, p: [f64; 3]| {
        face["point"] = json!(p);
        face
    };
    let top = at(flat(&s, |p| (p.z - 10.0).abs() < 1e-9), [40.0, 10.0, 10.0]);
    let front = at(flat(&s, |p| p.y.abs() < 1e-9), [30.0, 0.0, 4.0]);
    let back = at(flat(&s, |p| (p.y - 40.0).abs() < 1e-9), [30.0, 40.0, 4.0]);
    let MeasureDrawing::Arc { mark, radius: None, meets: true } = drawing(&s, &[&top, &front], Reading::Angle) else { panic!("an arc") };
    assert!(near(mark.centre, [35.0, 0.0, 10.0]) && (mark.angle - PI / 2.0).abs() < 1e-9, "at the common edge: {mark:?}");
    assert!(near(mark.from, [0.0, 1.0, 0.0]) && near(mark.direction(mark.angle), [0.0, 0.0, -1.0]), "along the two faces: {mark:?}");
    // Two parallel faces, back to back: at the first pick, and half a turn.
    let MeasureDrawing::Arc { mark, meets: false, .. } = drawing(&s, &[&front, &back], Reading::Angle) else { panic!("an arc") };
    assert!(near(mark.centre, [30.0, 0.0, 4.0]) && (mark.angle - PI).abs() < 1e-9, "{mark:?}");
    // Two edges that share a corner, and two that pass each other.
    let long = edge(&s, |p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
    let left = edge(&s, |p| p.x.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
    let below = edge(&s, |p| p.x.abs() < 1e-9 && p.z.abs() < 1e-9);
    let MeasureDrawing::Arc { mark, meets: true, .. } = drawing(&s, &[&long, &left], Reading::Angle) else { panic!("an arc") };
    assert!(near(mark.centre, [0.0, 0.0, 10.0]) && near(mark.from, [1.0, 0.0, 0.0]) && near(mark.across, [0.0, 1.0, 0.0]), "{mark:?}");
    let MeasureDrawing::Arc { mark, meets: false, .. } = drawing(&s, &[&long, &below], Reading::Angle) else { panic!("an arc") };
    assert!(mark.centre.y.abs() < 1e-9 && (mark.centre.z - 10.0).abs() < 1e-9, "on the first edge: {mark:?}");
}

/// Two sides that lean 1° to each other meet 40 / tan 1° = 2292 mm away: the arc stays at the
/// first pick and turns through the angle measured.
#[test]
fn an_angle_whose_sides_meet_far_off_stays_at_the_first_pick() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let lean = 60.0 * 1f64.to_radians().det_tan();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40.0 + lean], [0, 40], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let mut front = flat(&s, |p| p.y.abs() < 1e-9);
    front["point"] = json!([30.0, 0.0, 5.0]);
    let back = flat(&s, |p| p.y > 39.0);
    let measured = measure(&mut s, vec![front.clone(), back.clone()]);
    let MeasureDrawing::Arc { mark, meets: false, .. } = drawing(&s, &[&front, &back], Reading::Angle) else { panic!("an arc") };
    assert!(near(mark.centre, [30.0, 0.0, 5.0]), "{mark:?}");
    assert!(close(&measured["angle_deg"], 179.0, 1e-9) && close(&measured["angle_deg"], mark.angle.to_degrees(), 1e-9), "{measured} {mark:?}");
}

#[test]
fn an_area_is_led_to_a_point_of_the_face_and_its_perimeters_follow_their_edges() {
    let mut s = Session::default();
    marked_plate(&mut s);
    let top = flat(&s, |p| (p.z - 10.0).abs() < 1e-9);
    let measured = measure(&mut s, vec![top.clone()]);
    assert!(close(&measured["items"][0]["area_mm2"], 2316.095, 5e-4), "{measured}");
    let MeasureDrawing::Face { fill, at } = drawing(&s, &[&top], Reading::Area) else { panic!("the face") };
    let clear = |p: Vec3| p.dist(Vec3::new(20.0, 20.0, 10.0)) > 5.0 && p.x > 0.0 && p.x < 60.0 && p.y > 0.0 && p.y < 40.0;
    assert!((at.z - 10.0).abs() < 1e-9 && clear(at), "on the face, not in the hole: {at:?}");
    assert!(!fill.is_empty() && fill.iter().flatten().all(|p| (p.z - 10.0).abs() < 1e-9));
    let length = |reading| {
        let MeasureDrawing::Edges { lines, at } = drawing(&s, &[&top], reading) else { panic!("edges") };
        assert!(lines.iter().flatten().all(|p| (p.z - 10.0).abs() < 1e-9) && (at.z - 10.0).abs() < 1e-9);
        lines.iter().map(|line| line.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum::<f64>()
    };
    let (outer, inner) = (190.0 + 2.5 * PI, 10.0 * PI);
    assert!((length(Reading::OuterPerimeter) - outer).abs() < 0.01 && (length(Reading::InnerPerimeter) - inner).abs() < 0.05);
    assert!((length(Reading::Perimeter) - outer - inner).abs() < 0.05);
}

/// The area inside the four edges round an opening, where there is no face: 60 × 40 less the hole's
/// corner. The plate's own outline stands for one here, with its rounded corner.
#[test]
fn the_area_inside_a_loop_is_led_to_a_point_inside_it() {
    let mut s = Session::default();
    marked_plate(&mut s);
    let on = |p: Vec3| p.z.abs() < 1e-9;
    let round = |p: Vec3| on(p) && (p.dist(Vec3::new(55.0, 35.0, 0.0)) - 5.0).abs() < 1e-6;
    let edges = [
        edge(&s, |p| on(p) && p.y.abs() < 1e-9),
        edge(&s, |p| on(p) && (p.x - 60.0).abs() < 1e-9),
        edge(&s, round),
        edge(&s, |p| on(p) && (p.y - 40.0).abs() < 1e-9),
        edge(&s, |p| on(p) && p.x.abs() < 1e-9),
    ];
    let edges: Vec<&Value> = edges.iter().collect();
    let MeasureDrawing::Face { at, fill } = drawing(&s, &edges, Reading::Area) else { panic!("the inside") };
    assert!(at.z.abs() < 1e-9 && at.x > 0.0 && at.x < 60.0 && at.y > 0.0 && at.y < 40.0 && !fill.is_empty(), "{at:?}");
    let MeasureDrawing::Edges { lines, at } = drawing(&s, &edges, Reading::Perimeter) else { panic!("the loop") };
    assert!(lines.len() == 5 && near(at, [30.0, 0.0, 0.0]), "in the middle of the longest edge: {at:?}");
}

#[test]
fn sketch_curves_regions_slots_and_rings_draw_their_values() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, -20], [30, -20]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 40], "p1": [20, 40], "width": 6}));
    run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 10}));
    let sid = s.active_sketch.unwrap();
    let line = json!({"type": "sketch_curve", "id": line});
    let MeasureDrawing::Beside { from, to, out: None } = drawing(&s, &[&line], Reading::Length) else { panic!("beside the line") };
    assert!(joins(from, to, [0.0, -20.0, 0.0], [30.0, -20.0, 0.0]), "{from:?} {to:?}");
    // A spline and a conic, whose Length rows Measure lists too: along the curve, end to end.
    let spline = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, -60], [10, -55], [20, -60]]}));
    let conic = run(&mut s, "sketch.conic", json!({"start": [40, -60], "apex": [50, -40], "end": [60, -60], "rho": 0.5}));
    for (made, from, to) in [(spline, 0.0, 20.0), (conic, 40.0, 60.0)] {
        let curve = json!({"type": "sketch_curve", "id": made["curves"][0]});
        let MeasureDrawing::Edges { lines, at } = drawing(&s, &[&curve], Reading::Length) else { panic!("along {made}") };
        let [line] = lines.as_slice() else { panic!("{lines:?}") };
        assert!(joins(line[0], line[line.len() - 1], [from, -60.0, 0.0], [to, -60.0, 0.0]) && line.contains(&at), "{line:?}");
    }
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let region = |area: f64| {
        let index = st.sketch(sid).unwrap().profiles.iter().position(|p| (p.area - area).abs() < 1e-6).unwrap();
        json!({"type": "profile", "sketch": sid, "index": index})
    };
    let slot = region(120.0 + 9.0 * PI);
    let line = |reading| match drawing(&s, &[&slot], reading) {
        MeasureDrawing::Span { from, to } => [from, to],
        other => panic!("{other:?}"),
    };
    let [a, b] = line(Reading::SlotWidth);
    assert!(joins(a, b, [10.0, 37.0, 0.0], [10.0, 43.0, 0.0]), "{a:?} {b:?}");
    let [a, b] = line(Reading::SlotCentres);
    assert!(joins(a, b, [0.0, 40.0, 0.0], [20.0, 40.0, 0.0]), "{a:?} {b:?}");
    let [a, b] = line(Reading::SlotLength);
    assert!(joins(a, b, [-3.0, 40.0, 0.0], [23.0, 40.0, 0.0]), "{a:?} {b:?}");
    let disc = region(100.0 * PI);
    let MeasureDrawing::Face { at, .. } = drawing(&s, &[&disc], Reading::Area) else { panic!("the region") };
    assert!(at.dist(Vec3::new(100.0, 0.0, 0.0)) < 10.0, "{at:?}");

    let mut s = Session::default();
    run(&mut s, "solid.torus", json!({"major": 20, "minor": 4, "operation": "new", "body_name": "Ring"}));
    let ring = json!({"type": "face", "body": "Ring", "index": 0, "point": [0.0, 24.0, 0.0]});
    let MeasureDrawing::Across { from, to } = drawing(&s, &[&ring], Reading::Radius) else { panic!("across") };
    assert!(near(from, [0.0, 20.0, 0.0]) && near(to, [0.0, 24.0, 0.0]), "the tube's: {from:?} {to:?}");
    // A place and a body have nothing to draw.
    let corner = json!({"type": "vertex", "body": "Ring", "point": [0.0, 24.0, 0.0]});
    let sels: Vec<Sel> = vec![serde_json::from_value(corner).unwrap()];
    assert_eq!(s.measure_drawing(&sels, Reading::Length), None);
}
