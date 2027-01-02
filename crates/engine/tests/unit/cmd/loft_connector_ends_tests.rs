//! Connectors on a loft whose ends are above g0 (#33518), solid and surface, and on closed sections
//! drawn in 3D sketches: a connector chooses the points that pair, an end how each pair leaves.
//!
//! The pairs here turn sections of one size a quarter round. Two sections `h` apart whose paired
//! points lie `d` apart across have straight ways of length L = √(d² + h²), and a wall from P on the
//! first to Q on the second is P + (Q - P) w(u), at the height z(u). An end above g0 leaves square to
//! its section at the speed L:
//! - g1, g2 or g3 at the first end alone fixes n = 2, 3 or 4 conditions there: w = uⁿ and
//!   z = L u + (h - L) uⁿ.
//! - g1 at both: w = s = 3u² - 2u³ and z = h s + L (2u³ - 3u² + u).
//!
//! The section at w, of a shape of area A turned a quarter round, is that shape scaled by
//! √(w² + (1 - w)²), so V = A ∫ (1 - 2w + 2w²) z' du:
//! - A (2h/3 + L (1/3 - 2/(n + 1) + 2/(2n + 1))): L/15 for g1, 5L/42 for g2, 7L/45 for g3;
//! - A (2h/3 + 8L/105) for g1 at both, A 2h/3 for g0 at both.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_doc::Document;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn measured(s: &mut Session, what: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": ["Loft"]}))["bodies"][0][what].as_f64().unwrap()
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-6 * want, "{what}: {got} for {want}");
}

/// Whether the loft has an edge from `a` to `b` (either way round).
fn has_edge(s: &Session, a: [f64; 3], b: [f64; 3]) -> bool {
    let st = s.model.state();
    let body = &st.bodies.iter().find(|m| m.name == "Loft").unwrap().body;
    let ends: Vec<[[f64; 3]; 2]> = body.edge_ends(1e-3).unwrap().iter().map(|[p, q]| [[p.x, p.y, p.z], [q.x, q.y, q.z]]).collect();
    let near = |p: [f64; 3], q: [f64; 3]| p.iter().zip(q).all(|(x, y)| (x - y).abs() < 1e-6);
    ends.iter().any(|[p, q]| (near(*p, a) && near(*q, b)) || (near(*p, b) && near(*q, a)))
}

/// Whether the loft's edge from `a` to `b` passes through `mid`.
fn edge_passes(s: &Session, a: [f64; 3], mid: [f64; 3], b: [f64; 3]) -> bool {
    let st = s.model.state();
    let body = &st.bodies.iter().find(|m| m.name == "Loft").unwrap().body;
    let ends = body.edge_ends(1e-3).unwrap();
    let near = |p: [f64; 3], q: [f64; 3]| p.iter().zip(q).all(|(x, y)| (x - y).abs() < 1e-6);
    body.edges_within(mid.into(), 1e-6).unwrap().iter().any(|(e, _)| {
        let [p, q] = ends[*e].map(|p| [p.x, p.y, p.z]);
        (near(p, a) && near(q, b)) || (near(p, b) && near(q, a))
    })
}

/// The corners of a square of side 20, counter-clockwise; `l1` runs from the first to the second.
const CORNERS: [[f64; 2]; 4] = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];

fn corner(i: usize, z: f64) -> [f64; 3] {
    let [x, y] = CORNERS[i % 4];
    [x, y, z]
}

/// The square's side from corner `i` to the next as [`wall`] takes it.
fn side(i: usize) -> impl Fn(f64) -> [f64; 4] {
    let ([ax, ay], [bx, by]) = (CORNERS[i % 4], CORNERS[(i + 1) % 4]);
    move |v| [ax + (bx - ax) * v, ay + (by - ay) * v, bx - ax, by - ay]
}

/// The sketch `name` of the square in the plane through (0, 0, `z`) that leans `lean` (its x
/// direction's x and z).
fn square(s: &mut Session, name: &str, z: f64, lean: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [lean[0], 0, lean[1]], "y_dir": [0, 1, 0]}, "name": name}));
    run(s, "sketch.line", json!({"points": CORNERS, "closed": true}));
    run(s, "sketch.finish", json!({}));
}

fn circle(s: &mut Session, name: &str, z: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
    run(s, "sketch.finish", json!({}));
}

/// Connectors that join every corner of each square to the next corner of the next square, its
/// lines named `prefix`1 to `prefix`4.
fn corners_turned(prefix: &str, sections: usize) -> Value {
    let point = |i: usize| json!({"curve": format!("{prefix}{}", i % 4 + 1), "at": 0});
    (0..4).map(|i| (0..sections).map(|k| point(i + k)).collect::<Value>()).collect()
}

/// That the area of the loft differs from the one `command` makes of it with both ends g0: its ends
/// count, beside its connectors.
fn bulges(s: &mut Session, command: &str, sections: &Value, mut more: Value) {
    let area = measured(s, "area_mm2");
    more["continuity"] = json!(["g0", "g0"]);
    more["body_name"] = json!("Ruled");
    loft(s, command, sections.clone(), more).unwrap();
    let ruled = run(s, "inspect.measure", json!({"bodies": ["Ruled"]}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    assert!((area - ruled).abs() > 1.0, "{command}: {area}, and {ruled} with both ends g0");
}

/// The loft `command` makes through `sections` with `more` of its parameters.
fn loft(s: &mut Session, command: &str, sections: Value, more: Value) -> Result<(), String> {
    let mut p = json!({"sections": sections, "body_name": "Loft"});
    if command == "solid.loft" {
        p["operation"] = json!("new");
    }
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute(command, &p).map(|_| ()).map_err(|e| e.to_string())
}

/// ∫ over u and v in 0 to 1 by the midpoint rule of the area of a wall: `way(u)` gives w, its
/// derivative and that of z; the wall runs from the line or arc `from(v)` to `to(v)`, each with its
/// derivative.
fn wall(way: impl Fn(f64) -> [f64; 3], from: impl Fn(f64) -> [f64; 4], to: impl Fn(f64) -> [f64; 4]) -> f64 {
    let n = 1500_u32;
    let mid = |i: u32| (f64::from(i) + 0.5) / f64::from(n);
    let mut sum = 0.0;
    for i in 0..n {
        let [w, dw, dz] = way(mid(i));
        for j in 0..n {
            let ([px, py, pdx, pdy], [qx, qy, qdx, qdy]) = (from(mid(j)), to(mid(j)));
            let u = [(qx - px) * dw, (qy - py) * dw, dz];
            let v = [pdx + (qdx - pdx) * w, pdy + (qdy - pdy) * w];
            let cross = [u[2] * v[1], u[2] * v[0], u[0] * v[1] - u[1] * v[0]];
            sum += cross.iter().map(|c| c * c).sum::<f64>().sqrt();
        }
    }
    sum / (f64::from(n) * f64::from(n))
}

/// Each continuity of the two ends, the part of L in the volume of its loft per area of its section
/// (see the module) and the wall's [w, w', z'] at u.
type Ends = (&'static str, &'static str, f64, fn(f64, f64) -> [f64; 3]);
const HEIGHT: f64 = 20.0;
const ENDS: [Ends; 4] = [
    ("g1", "g0", 1.0 / 15.0, |l, u| [u * u, 2.0 * u, l + 2.0 * (HEIGHT - l) * u]),
    ("g2", "g0", 5.0 / 42.0, |l, u| [u * u * u, 3.0 * u * u, l + 3.0 * (HEIGHT - l) * u * u]),
    ("g3", "g0", 7.0 / 45.0, |l, u| [u * u * u * u, 4.0 * u * u * u, l + 4.0 * (HEIGHT - l) * u * u * u]),
    ("g1", "g1", 8.0 / 105.0, |l, u| {
        let ds = 6.0 * u - 6.0 * u * u;
        [3.0 * u * u - 2.0 * u * u * u, ds, HEIGHT * ds + l * (6.0 * u * u - 6.0 * u + 1.0)]
    }),
];

/// Two circles of radius 10, 20 apart, the start of each joined to the point a quarter round the
/// other (d = 10√2, L = √600). With g1 at the first end the solid is π 100 (40/3 + √600/15) =
/// 4701.81. Dropped, the connector would leave the cylinder, 6283.19, which the ends leave too.
#[test]
fn a_connector_turns_a_loft_between_circles_whose_ends_are_above_g0() {
    let mut s = Session::default();
    circle(&mut s, "A", 0.0);
    circle(&mut s, "B", HEIGHT);
    let sections = json!([{"sketch": "A"}, {"sketch": "B"}]);
    let turned = json!([[{"curve": "c", "at": 0}, {"curve": "c", "at": 0.25}]]);
    let l = 600.0_f64.sqrt();
    let arc = |from: f64| {
        move |v: f64| {
            let a = from + 2.0 * PI * v;
            [10.0 * a.det_cos(), 10.0 * a.det_sin(), -20.0 * PI * a.det_sin(), 20.0 * PI * a.det_cos()]
        }
    };
    for (first, last, part, way) in ENDS {
        let ends = json!([first, last]);
        let mut solid = s.scratch();
        loft(&mut solid, "solid.loft", sections.clone(), json!({"continuity": ends, "connectors": turned})).unwrap();
        close(measured(&mut solid, "volume_mm3"), 100.0 * PI * (40.0 / 3.0 + l * part), &format!("solid {ends}"));
        assert!(has_edge(&solid, [10.0, 0.0, 0.0], [0.0, 10.0, 20.0]), "{ends}: the seam runs through the connector");
        let mut sheet = s.scratch();
        loft(&mut sheet, "surface.loft", sections.clone(), json!({"continuity": ends, "connectors": turned})).unwrap();
        close(measured(&mut sheet, "area_mm2"), wall(|u| way(l, u), arc(0.0), arc(PI / 2.0)), &format!("surface {ends}"));
        // The ends the other way round, and the sections picked from the top: mirror images.
        let back = json!([last, first]);
        let from_top = json!([[{"curve": "c", "at": 0.25}, {"curve": "c", "at": 0}]]);
        let down = json!([{"sketch": "B"}, {"sketch": "A"}]);
        for (sections, ends, connectors) in [(&sections, &back, &turned), (&down, &ends, &from_top), (&down, &back, &from_top)] {
            let mut s = s.scratch();
            loft(&mut s, "solid.loft", sections.clone(), json!({"continuity": ends, "connectors": connectors})).unwrap();
            close(measured(&mut s, "volume_mm3"), 100.0 * PI * (40.0 / 3.0 + l * part), &format!("solid {sections} {ends}"));
            assert!(has_edge(&s, [10.0, 0.0, 0.0], [0.0, 10.0, 20.0]), "{sections} {ends}");
        }
        // Without the connector the ends alone make the cylinder.
        let mut plain = s.scratch();
        loft(&mut plain, "solid.loft", sections.clone(), json!({"continuity": ends})).unwrap();
        close(measured(&mut plain, "volume_mm3"), 2000.0 * PI, &format!("cylinder {ends}"));
    }
}

/// Two squares of side 20, 20 apart, each corner joined to the next one round (d = 20, L = √800):
/// 400 (40/3 + √800/15) = 6087.58 with g1 at the first end, and walls of 1581.47. The surface loft's
/// walls are the solid's. Saved and opened again it is the same.
///
/// Walls with g3 at one end reach z = L u + (h - L) u⁴, past the other end where L > 4h/3: at 20
/// (28.28 > 26.67) they come back through the cap, and the solid is refused; at 25 (32.02 < 33.33)
/// it is made. So are they with g1 at a height of 5 (20.62 > 10).
#[test]
fn connectors_turn_a_loft_between_squares_whose_ends_are_above_g0() {
    let mut s = Session::default();
    square(&mut s, "A", 0.0, [1.0, 0.0]);
    square(&mut s, "B", HEIGHT, [1.0, 0.0]);
    square(&mut s, "C", 25.0, [1.0, 0.0]);
    square(&mut s, "Low", 5.0, [1.0, 0.0]);
    let near = json!([{"sketch": "A"}, {"sketch": "Low"}]);
    let why = loft(&mut s, "solid.loft", near, json!({"continuity": ["g1", "g0"], "connectors": corners_turned("l", 2)})).unwrap_err();
    assert!(why.contains("pass through a cap"), "{why}");
    let sections = json!([{"sketch": "A"}, {"sketch": "B"}]);
    let l = 800.0_f64.sqrt();
    for (first, last, part, way) in ENDS {
        let ends = json!([first, last]);
        let more = json!({"continuity": ends, "connectors": corners_turned("l", 2)});
        let walls = 4.0 * wall(|u| way(l, u), side(0), side(1));
        if first == "g3" {
            let mut low = s.scratch();
            let why = loft(&mut low, "solid.loft", sections.clone(), more.clone()).unwrap_err();
            assert!(why.contains("pass through a cap"), "{why}");
            let mut high = s.scratch();
            loft(&mut high, "solid.loft", json!([{"sketch": "A"}, {"sketch": "C"}]), more.clone()).unwrap();
            close(measured(&mut high, "volume_mm3"), 400.0 * (50.0 / 3.0 + 1025.0_f64.sqrt() * part), "solid g3, 25 high");
        } else {
            let mut solid = s.scratch();
            loft(&mut solid, "solid.loft", sections.clone(), more.clone()).unwrap();
            let mut reopened = Session::new(Document::from_json(&solid.doc.to_json()).unwrap());
            for s in [&mut solid, &mut reopened] {
                close(measured(s, "volume_mm3"), 400.0 * (40.0 / 3.0 + l * part), &format!("solid {ends}"));
                close(measured(s, "area_mm2"), 800.0 + walls, &format!("solid {ends}"));
            }
        }
        let mut sheet = s.scratch();
        loft(&mut sheet, "surface.loft", sections.clone(), more).unwrap();
        let mut reopened = Session::new(Document::from_json(&sheet.doc.to_json()).unwrap());
        for s in [&mut sheet, &mut reopened] {
            close(measured(s, "area_mm2"), walls, &format!("surface {ends}"));
        }
    }
}

/// The second square in a plane that leans 30 degrees. Started at its nearest corner, as a loft
/// without connectors starts it, its edges would run straight up; every corner runs to the
/// next one round, on the solid and on the surface.
#[test]
fn connectors_hold_on_a_section_that_leans() {
    let (c, t) = (3.0_f64.sqrt() / 2.0, 0.5);
    let mut s = Session::default();
    square(&mut s, "A", 0.0, [1.0, 0.0]);
    square(&mut s, "B", 30.0, [c, t]);
    let leaning = |i: usize| {
        let [x, y] = CORNERS[i % 4];
        [x * c, y, 30.0 + x * t]
    };
    for command in ["solid.loft", "surface.loft"] {
        let mut s = s.scratch();
        let more = json!({"continuity": ["g1", "g0"], "connectors": corners_turned("l", 2)});
        let sections = json!([{"sketch": "A"}, {"sketch": "B"}]);
        loft(&mut s, command, sections.clone(), more.clone()).unwrap();
        bulges(&mut s, command, &sections, more);
        for i in 0..4 {
            assert!(has_edge(&s, corner(i, 0.0), leaning(i + 1)), "{command}: corner {i}");
        }
    }
}

/// Three squares, each corner one further round on each: with both ends g1 the edges run from a
/// corner of the first through the next to the one opposite on the last.
#[test]
fn connectors_run_through_an_inner_section_with_both_ends_above_g0() {
    let mut s = Session::default();
    for (name, z) in [("A", 0.0), ("B", 20.0), ("C", 40.0)] {
        square(&mut s, name, z, [1.0, 0.0]);
    }
    let sections = json!([{"sketch": "A"}, {"sketch": "B"}, {"sketch": "C"}]);
    for command in ["solid.loft", "surface.loft"] {
        let mut s = s.scratch();
        let more = json!({"continuity": ["g1", "g1"], "connectors": corners_turned("l", 3)});
        loft(&mut s, command, sections.clone(), more.clone()).unwrap();
        bulges(&mut s, command, &sections, more);
        for i in 0..4 {
            assert!(edge_passes(&s, corner(i, 0.0), corner(i + 1, 20.0), corner(i + 2, 40.0)), "{command}: corner {i}");
        }
    }
}

/// Open sections: two sides of a square each, the middle of the first line of one joined to the
/// corner of the other. The edge between them is there, and the corners no longer meet.
#[test]
fn a_connector_pairs_open_sections_whose_ends_are_above_g0() {
    let mut s = Session::default();
    for (name, z) in [("A", 0.0), ("B", 20.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.line", json!({"points": CORNERS[..3]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = json!([{"sketch": "A", "curves": ["l1", "l2"]}, {"sketch": "B", "curves": ["l1", "l2"]}]);
    let joined = json!([[{"curve": "l1", "at": 0.5}, {"curve": "l1", "at": 1}]]);
    for ends in [json!(["g1", "g0"]), json!(["g2", "g1"])] {
        let mut s = s.scratch();
        let more = json!({"continuity": ends, "connectors": joined});
        loft(&mut s, "surface.loft", sections.clone(), more.clone()).unwrap();
        bulges(&mut s, "surface.loft", &sections, more);
        assert!(has_edge(&s, [0.0, -10.0, 0.0], [10.0, -10.0, 20.0]), "{ends}");
        assert!(!has_edge(&s, [10.0, -10.0, 0.0], [10.0, -10.0, 20.0]), "{ends}");
    }
}

/// A solid loft along a guide rail that runs as the connector does, a quarter round two circles:
/// with the first end g1 the seam still runs from the connector's point to its partner.
#[test]
fn a_connector_holds_along_a_guide_rail_with_an_end_above_g0() {
    let mut s = Session::default();
    circle(&mut s, "A", 0.0);
    circle(&mut s, "B", HEIGHT);
    run(&mut s, "sketch.create3d", json!({"name": "Rail"}));
    let rail = run(&mut s, "sketch.line3d", json!({"points": [[10, 0, 0], [0, 10, 20]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let more = json!({
        "continuity": ["g1", "g0"],
        "rails": [{"sketch": "Rail", "curves": [rail]}],
        "connectors": [[{"curve": "c", "at": 0}, {"curve": "c", "at": 0.25}]],
    });
    let sections = json!([{"sketch": "A"}, {"sketch": "B"}]);
    loft(&mut s, "solid.loft", sections.clone(), more.clone()).unwrap();
    assert!(has_edge(&s, [10.0, 0.0, 0.0], [0.0, 10.0, 20.0]));
    // A surface loft takes no rails with an end above g0, connectors or not.
    let why = loft(&mut s, "surface.loft", sections, more).unwrap_err();
    assert!(why.contains("guide rails") && why.contains("above g0"), "{why}");
}

/// Two rails that turn the sections, one of them from the side of the lower square onto the next
/// side of the upper: at 0.8 of the height it passes the corner between. The loft is made there,
/// with both ends g0 and a connector, and with an end at g1 and none; the two together are
/// refused. The volume by hand is the rails' stretch integrated over the height, 1,600,022.68
/// (`stretch_rails_that_turn_the_loft_gently_keep_its_stations` in the kernel adapter has it).
#[test]
fn a_connector_with_an_end_above_g0_is_refused_where_a_rail_passes_a_corner() {
    let mut s = Session::default();
    for (name, z, low, high) in [("A", 0.0, [-50.0, -50.0], [50.0, 50.0]), ("B", 200.0, [-35.0, -40.0], [45.0, 40.0])] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.line", json!({"points": [low, [high[0], low[1]], high, [low[0], high[1]]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, points) in [("R", [[-30, -50, 0], [-15, -40, 200]]), ("S", [[50, -30, 0], [41, -40, 200]])] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        run(&mut s, "sketch.line3d", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = json!([{"sketch": "A"}, {"sketch": "B"}]);
    let rails = json!([{"sketch": "R", "curves": ["w1"]}, {"sketch": "S", "curves": ["w1"]}]);
    let joined = json!([[{"curve": "l1", "at": 0}, {"curve": "l1", "at": 0}]]);
    for more in [json!({"connectors": joined}), json!({"continuity": ["g1", "g0"]})] {
        let mut s = s.scratch();
        let mut p = json!({"rails": rails, "rail_fit": "stretch"});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        loft(&mut s, "solid.loft", sections.clone(), p).unwrap();
        let volume = measured(&mut s, "volume_mm3");
        assert!((volume - 1_600_022.68).abs() < 1_000.0, "{more}: {volume}");
    }
    let before = s.doc.features.len();
    let both = json!({"rails": rails, "rail_fit": "stretch", "continuity": ["g1", "g0"], "connectors": joined});
    let why = loft(&mut s, "solid.loft", sections, both).unwrap_err();
    assert!(why.contains("not supported yet: loft connectors") && why.contains("passes a corner"), "{why}");
    assert_eq!(s.doc.features.len(), before);
}

/// What still takes no connectors above g0 says so, and nothing is built without them: ends
/// sampled as older designs have them, and a section that is one straight line.
#[test]
fn connectors_above_g0_are_refused_where_the_ends_are_sampled() {
    let mut s = Session::default();
    square(&mut s, "A", 0.0, [1.0, 0.0]);
    square(&mut s, "B", HEIGHT, [1.0, 0.0]);
    let before = s.doc.features.len();
    let sampled = json!({"continuity": ["g1", "g0"], "sampled_ends": true, "connectors": corners_turned("l", 2)});
    let why = loft(&mut s, "surface.loft", json!([{"sketch": "A"}, {"sketch": "B"}]), sampled).unwrap_err();
    assert!(why.contains("sampled_ends"), "{why}");
    let joined = json!([[{"curve": "l1", "at": 0.5}, {"curve": "l1", "at": 0.25}]]);
    let lines = json!([{"sketch": "A", "curves": ["l1"]}, {"sketch": "B", "curves": ["l1"]}]);
    let why = loft(&mut s, "surface.loft", lines, json!({"continuity": ["g1", "g0"], "connectors": joined})).unwrap_err();
    assert!(why.contains("one straight line"), "{why}");
    assert_eq!(s.doc.features.len(), before);
}

/// The closed 3D polyline `points`, whose lines are `w1`, `w2`, ... in order.
fn loop_3d(s: &mut Session, name: &str, points: &[[f64; 3]]) {
    let mut round = points.to_vec();
    round.push(points[0]);
    run(s, "sketch.create3d", json!({"name": name}));
    run(s, "sketch.line3d", json!({"points": round}));
    run(s, "sketch.finish", json!({}));
}

/// The squares drawn as loops of 3D sketches, both or one of them, the planar one given by its
/// sketch, its profile or its curves: with every corner joined to the
/// next one round the ruled walls are the planar loft's, 4 ∫∫ |(20 (1 - v), 20 v, 20) x
/// (20 (1 - u), 20 u, 0)| = 1441.1395.
#[test]
fn connectors_turn_a_loft_between_closed_3d_sketch_loops() {
    let mut s = Session::default();
    square(&mut s, "A", 0.0, [1.0, 0.0]);
    square(&mut s, "B", HEIGHT, [1.0, 0.0]);
    for (name, z) in [("P", 0.0), ("Q", HEIGHT)] {
        loop_3d(&mut s, name, &[0, 1, 2, 3].map(|i| corner(i, z)));
    }
    let flat = |name: &str| json!({"sketch": name});
    let space = |name: &str| json!({"sketch": name, "curves": ["w1", "w2", "w3", "w4"]});
    let mixed = |a: &str, b: &str| -> Value {
        (0..4).map(|i| json!([{"curve": format!("{a}{}", i + 1), "at": 0}, {"curve": format!("{b}{}", (i + 1) % 4 + 1), "at": 0}])).collect()
    };
    for (sections, connectors) in [
        (json!([flat("A"), flat("B")]), mixed("l", "l")),
        (json!([space("P"), space("Q")]), mixed("w", "w")),
        (json!([flat("A"), space("Q")]), mixed("l", "w")),
        (json!([{"sketch": "A", "profiles": [0]}, space("Q")]), mixed("l", "w")),
        (json!([{"sketch": "A", "curves": ["l1", "l2", "l3", "l4"]}, space("Q")]), mixed("l", "w")),
        (json!([space("P"), flat("B")]), mixed("w", "l")),
    ] {
        let mut s = s.scratch();
        loft(&mut s, "surface.loft", sections.clone(), json!({"connectors": connectors})).unwrap();
        close(measured(&mut s, "area_mm2"), 1_441.139_55, &sections.to_string());
        for i in 0..4 {
            assert!(has_edge(&s, corner(i, 0.0), corner(i + 1, HEIGHT)), "{sections}: corner {i}");
        }
    }
}

/// Closed loops that lie in no plane. A is a half circle of radius 20 about the origin that stands
/// square to y from (20, 0, 0) over (0, 0, 20) to (-20, 0, 0), and the lines on to (0, 30, 5) and
/// back; B the same 40 further along y. The point at a third of an arc is at 60 degrees, (10, 0,
/// 10√3), also where the arc is seen at a slant: joined to the middle of B's, (0, 40, 20), the
/// surface has that edge.
#[test]
fn a_connector_part_way_along_an_arc_of_a_closed_3d_loop_is_at_its_angle() {
    let mut s = Session::default();
    let mut sections = Vec::new();
    for (name, y) in [("A", 0.0), ("B", 40.0)] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        let arc = run(&mut s, "sketch.arc3d", json!({"start": [20, y, 0], "through": [0, y, 20], "end": [-20, y, 0]}))["curves"][0].clone();
        let lines = run(&mut s, "sketch.line3d", json!({"points": [[-20, y, 0], [0, y + 30.0, 5], [20, y, 0]]}))["curves"].clone();
        run(&mut s, "sketch.finish", json!({}));
        sections.push((json!({"sketch": name, "curves": [arc, lines[0], lines[1]]}), arc));
    }
    let [(a, arc_a), (b, arc_b)] = &sections[..] else { panic!("two sections") };
    let connectors = json!([[{"curve": arc_a, "at": 1.0 / 3.0}, {"curve": arc_b, "at": 0.5}]]);
    loft(&mut s, "surface.loft", json!([a, b]), json!({"connectors": connectors})).unwrap();
    assert!(has_edge(&s, [10.0, 0.0, 10.0 * 3.0_f64.sqrt()], [0.0, 40.0, 20.0]));
}

/// What connectors on closed 3D loops are refused with, as on planar sections: not one point a
/// section, two that come round in another order, and a curve that is gone or not the section's: one
/// its sketch has beside the loop (`w5`, `l5`), or none of that name (`w9`, `l9`), on a section in
/// space and on a planar one given by its sketch.
#[test]
fn connectors_on_closed_3d_loops_are_refused_where_they_do_not_pair() {
    let mut s = Session::default();
    for (name, z) in [("P", 0.0), ("Q", HEIGHT)] {
        loop_3d(&mut s, name, &[0, 1, 2, 3].map(|i| corner(i, z)));
    }
    let space = |name: &str| json!({"sketch": name, "curves": ["w1", "w2", "w3", "w4"]});
    let sections = json!([space("P"), space("Q")]);
    let on = |a: &str, b: &str| json!([{"curve": a, "at": 0}, {"curve": b, "at": 0}]);
    for (connectors, says) in [
        (json!([[{"curve": "w1", "at": 0}]]), "one on each"),
        (json!([on("w1", "w9")]), "w9"),
        (json!([on("w1", "w1"), on("w2", "w3"), on("w3", "w2")]), "cross"),
    ] {
        let why = loft(&mut s, "surface.loft", sections.clone(), json!({"connectors": connectors})).unwrap_err();
        assert!(why.contains(says), "{why}");
    }
    run(&mut s, "sketch.create3d", json!({"name": "R"}));
    run(&mut s, "sketch.line3d", json!({"points": [corner(0, 0.0), corner(1, 0.0), corner(2, 0.0), corner(3, 0.0), corner(0, 0.0)]}));
    run(&mut s, "sketch.line3d", json!({"points": [[30, 0, 0], [40, 0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.line", json!({"points": CORNERS, "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let planar = json!({"sketch": "A"});
    // Each of them lofts with a connector on a curve it has.
    for (first, own) in [(space("R"), "w1"), (planar.clone(), "l1")] {
        let sections = json!([first, space("Q")]);
        loft(&mut s.scratch(), "surface.loft", sections, json!({"connectors": [on(own, "w1")]})).unwrap();
    }
    for (first, curve) in [(space("R"), "w5"), (space("R"), "w9"), (planar.clone(), "l5"), (planar, "l9")] {
        let sections = json!([first, space("Q")]);
        let why = loft(&mut s, "surface.loft", sections, json!({"connectors": [on(curve, "w1")]})).unwrap_err();
        assert!(why.contains("no point on section 1") && why.contains(curve), "{why}");
    }
}

/// A section drawn on the top face of a disc whose wall leans out 5 degrees: the loft leaves it
/// along that wall, and a connector pairs its points with those a quarter round the other circle.
#[test]
fn a_connector_holds_on_an_end_that_follows_a_drafted_wall() {
    let mut s = Session::default();
    circle(&mut s, "Base", 0.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "taper": 5, "operation": "new", "body_name": "Stock"}));
    let top = 10.0 * (1.0 + 5.0_f64.to_radians().det_tan());
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10]}, "project_edges": false, "name": "Rim"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": top, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    circle(&mut s, "Small", 30.0);
    let turned = json!([[{"curve": "c", "at": 0}, {"curve": "c", "at": 0.25}]]);
    let sections = json!([{"sketch": "Rim"}, {"sketch": "Small"}]);
    loft(&mut s, "solid.loft", sections, json!({"continuity": ["g1", "g0"], "connectors": turned})).unwrap();
    assert!(has_edge(&s, [top, 0.0, 10.0], [0.0, 10.0, 30.0]));
}

/// The strength of an end above g0 beside connectors: with g1 and the strength s at the first end
/// the walls leave at the speed s L, so z = s L u + (h - s L) u². Between the squares 20 apart the
/// solid is 400 (40/3 + s √800/15): 5710.46 for s = 1/2, 6276.13 for s = 5/4. Above s = 2h/L = √2
/// the walls come back through the cap. A surface loft's crown c is the strength 1 + c.
#[test]
fn a_strength_or_a_crown_goes_with_connectors_and_an_end_above_g0() {
    let mut s = Session::default();
    square(&mut s, "A", 0.0, [1.0, 0.0]);
    square(&mut s, "B", HEIGHT, [1.0, 0.0]);
    let sections = json!([{"sketch": "A"}, {"sketch": "B"}]);
    let l = 800.0_f64.sqrt();
    let strong = |strength: f64| json!({"continuity": ["g1", "g0"], "leave": [{"strength": strength}, null], "connectors": corners_turned("l", 2)});
    for strength in [0.5, 1.25] {
        let walls = 4.0 * wall(|u| [u * u, 2.0 * u, strength * l + 2.0 * (HEIGHT - strength * l) * u], side(0), side(1));
        let mut solid = s.scratch();
        loft(&mut solid, "solid.loft", sections.clone(), strong(strength)).unwrap();
        close(measured(&mut solid, "volume_mm3"), 400.0 * (40.0 / 3.0 + strength * l / 15.0), &format!("strength {strength}"));
        close(measured(&mut solid, "area_mm2"), 800.0 + walls, &format!("strength {strength}"));
        let mut sheet = s.scratch();
        let crowned = json!({"continuity": ["g1", "g0"], "crown": [strength - 1.0, 0.0], "connectors": corners_turned("l", 2)});
        loft(&mut sheet, "surface.loft", sections.clone(), crowned).unwrap();
        close(measured(&mut sheet, "area_mm2"), walls, &format!("crown {}", strength - 1.0));
    }
    let why = loft(&mut s, "solid.loft", sections, strong(1.5)).unwrap_err();
    assert!(why.contains("pass through a cap"), "{why}");
}

/// Kept between two of its three sections, a surface loft with connectors and g1 at the first end
/// is that part of the whole: its edges run between the joined corners of those two, and the two
/// parts have the whole's area.
#[test]
fn a_loft_with_connectors_and_an_end_above_g0_is_kept_between_two_sections() {
    let mut s = Session::default();
    for (name, z) in [("A", 0.0), ("B", 20.0), ("C", 40.0)] {
        square(&mut s, name, z, [1.0, 0.0]);
    }
    let area = |keep: Value| {
        let mut s = s.scratch();
        let sections = json!([{"sketch": "A"}, {"sketch": "B"}, {"sketch": "C"}]);
        loft(&mut s, "surface.loft", sections, json!({"continuity": ["g1", "g0"], "connectors": corners_turned("l", 3), "keep_between": keep}))
            .unwrap();
        for (k, z) in [(0, 0.0), (1, 20.0)] {
            let kept = keep == json!([k, k + 1]);
            for i in 0..4 {
                assert_eq!(has_edge(&s, corner(i + k, z), corner(i + k + 1, z + 20.0)), kept, "{keep}: corner {i} from {z}");
            }
        }
        measured(&mut s, "area_mm2")
    };
    let [low, high, whole] = [json!([0, 1]), json!([1, 2]), Value::Null].map(area);
    close(low + high, whole, "the two parts");
}

/// A 3D sketch of `points` joined by lines, `w1`, `w2`, ... in order, with the construction line
/// `c` on its plane, at the height `z`.
fn space_line_with_construction(s: &mut Session, name: &str, z: f64, points: &[[f64; 3]], c: [[f64; 2]; 2]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, "sketch.line3d", json!({"points": points}));
    run(s, "sketch.line", json!({"points": c, "ids": ["c"]}));
    run(s, "sketch.construction", json!({"curves": ["c"], "value": true}));
    run(s, "sketch.finish", json!({}));
}

/// A construction line among the curves of a section in space is no part of the section, for its
/// connectors as for its walls: apart from the other curves it does not break their chain, and
/// listed first, touching a corner, it does not count as the first piece.
#[test]
fn connectors_leave_a_construction_line_out_of_a_section_in_space() {
    let apart = [[20.0, 0.0], [30.0, 0.0]];
    let touching = [[-10.0, -10.0], [-20.0, -10.0]];
    for (c, first) in [(apart, false), (touching, true)] {
        let mut s = Session::default();
        let round = |z: f64| [0, 1, 2, 3, 4].map(|i| corner(i, z));
        for (name, z) in [("P", 0.0), ("Q", HEIGHT)] {
            space_line_with_construction(&mut s, name, z, &round(z)[..3], c);
        }
        for (name, z) in [("R", 0.0), ("T", HEIGHT)] {
            space_line_with_construction(&mut s, name, z, &round(z), c);
        }
        let of = |name: &str, lines: &[&str]| {
            let curves: Vec<&str> = if first { [&["c"][..], lines].concat() } else { [lines, &["c"][..]].concat() };
            json!({"sketch": name, "curves": curves})
        };
        // Open: the middle of the first line to the corner, as between planar sections.
        let mut open = s.scratch();
        let joined = json!([[{"curve": "w1", "at": 0.5}, {"curve": "w1", "at": 1}]]);
        loft(&mut open, "surface.loft", json!([of("P", &["w1", "w2"]), of("Q", &["w1", "w2"])]), json!({"connectors": joined})).unwrap();
        assert!(has_edge(&open, [0.0, -10.0, 0.0], corner(1, HEIGHT)), "first: {first}");
        // Closed: the middle of each line to the middle of the next, which turns the corners
        // between them too, so the walls are those of `connectors_turn_a_loft_between_closed_3d_sketch_loops`.
        let all = ["w1", "w2", "w3", "w4"];
        let middles: Value = (0..4).map(|i| json!([{"curve": all[i], "at": 0.5}, {"curve": all[(i + 1) % 4], "at": 0.5}])).collect();
        loft(&mut s, "surface.loft", json!([of("R", &all), of("T", &all)]), json!({"connectors": middles})).unwrap();
        close(measured(&mut s, "area_mm2"), 1_441.139_55, &format!("closed, first: {first}"));
    }
}

/// Connectors on sections in space are refused with an end above g0 and along guide rails, each
/// by its name and with what builds: both ends g0, no rails, or (open sections) no connectors.
#[test]
fn connectors_on_sections_in_space_are_refused_by_what_stops_them() {
    let mut s = Session::default();
    for (name, z) in [("P", 0.0), ("Q", HEIGHT)] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        let points = [0, 1, 2].map(|i| corner(i, z));
        run(&mut s, "sketch.line3d", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, z) in [("R", 0.0), ("T", HEIGHT)] {
        loop_3d(&mut s, name, &[0, 1, 2, 3].map(|i| corner(i, z)));
    }
    run(&mut s, "sketch.create3d", json!({"name": "Rail"}));
    run(&mut s, "sketch.line3d", json!({"points": [corner(0, 0.0), corner(0, HEIGHT)]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.features.len();
    let open = json!([{"sketch": "P", "curves": ["w1", "w2"]}, {"sketch": "Q", "curves": ["w1", "w2"]}]);
    let closed = json!([{"sketch": "R", "curves": ["w1", "w2", "w3", "w4"]}, {"sketch": "T", "curves": ["w1", "w2", "w3", "w4"]}]);
    let joined = json!([[{"curve": "w1", "at": 0}, {"curve": "w1", "at": 0}]]);
    let rails = json!([{"sketch": "Rail", "curves": ["w1"]}]);
    for sections in [&open, &closed] {
        for (more, names, not) in [
            (json!({"continuity": ["g1", "g0"]}), &["end above g0", "set both ends to g0"][..], "rails"),
            (json!({"continuity": ["g0", "g2"]}), &["end above g0", "set both ends to g0"][..], "rails"),
            (json!({"rails": rails}), &["along guide rails", "remove the rails"][..], "above g0"),
            (
                json!({"rails": rails, "continuity": ["g1", "g0"]}),
                &["guide rails", "end above g0", "set both ends to g0", "remove the rails"],
                "body's edges",
            ),
        ] {
            let mut both = more.clone();
            both["connectors"] = joined.clone();
            let why = loft(&mut s, "surface.loft", sections.clone(), both).unwrap_err();
            assert!(names.iter().all(|n| why.contains(n)) && !why.contains(not) && !why.contains("body's edges"), "{more}: {why}");
        }
        // The ways out it gives.
        loft(&mut s.scratch(), "surface.loft", sections.clone(), json!({"connectors": joined})).unwrap();
    }
    for more in [json!({"continuity": ["g1", "g0"]}), json!({"rails": rails})] {
        loft(&mut s.scratch(), "surface.loft", open.clone(), more).unwrap();
    }
    assert_eq!(s.doc.features.len(), before);
}
