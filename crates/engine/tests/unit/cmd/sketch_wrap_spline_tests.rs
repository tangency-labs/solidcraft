//! `sketch.wrap_to_face` on spline faces that unroll: the wall of a parabola, whose arc length is known in
//! closed form, a whole ellipse's, and the faces that are refused. The parabola is `y = x² / 40` from x = -40
//! to 40, extruded 30 along z and closed by a straight back; read from outside, X runs toward +x.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::LinkSource;

use super::tests::{along, pieces, run, sketch, wires};
use crate::Session;

const WRAP: &str = "sketch.wrap_to_face";

/// Where a wall stands, and how large it is.
#[derive(Clone, Copy)]
struct Stand {
    o: Vec3,
    x: Vec3,
    y: Vec3,
    k: f64,
}

const PLAIN: Stand = Stand { o: Vec3::ZERO, x: Vec3::X, y: Vec3::Y, k: 1.0 };

impl Stand {
    fn z(&self) -> Vec3 {
        self.x.cross(self.y)
    }

    /// The point `(x, y, z)` of the wall's own frame.
    fn at(&self, x: f64, y: f64, z: f64) -> Vec3 {
        self.o + (self.x * x + self.y * y + self.z() * z) * self.k
    }

    /// The other way round.
    fn read(&self, p: Vec3) -> [f64; 3] {
        let p = p - self.o;
        [self.x, self.y, self.z()].map(|d| p.dot(d) / self.k)
    }

    /// The plane at the height `z`, across the wall's straight lines.
    fn plane(&self, z: f64) -> Value {
        json!({"origin": list(self.at(0.0, 0.0, z)), "x_dir": list(self.x), "y_dir": list(self.y)})
    }

    fn flat(&self, points: &[[f64; 2]]) -> Value {
        json!(points.iter().map(|p| p.map(|x| x * self.k)).collect::<Vec<_>>())
    }
}

fn list(p: Vec3) -> Value {
    json!([p.x, p.y, p.z])
}

/// The parabola's length from its vertex to `x`.
fn arc(x: f64) -> f64 {
    let q = x / 20.0;
    let r = (1.0 + q * q).sqrt();
    0.5 * x * r + 10.0 * (q + r).det_ln()
}

/// The parabola's outline in the open sketch, as a cubic with the same points, `shrunk` about its vertex.
fn outline(s: &mut Session, on: &Stand, shrunk: f64) {
    let third = 40.0 / 3.0;
    let points = [[-40.0, 40.0], [-third, -third], [third, -third], [40.0, 40.0]].map(|p| p.map(|x| x * shrunk));
    run(s, "sketch.spline.control_point", json!({"points": on.flat(&points)}));
    run(s, "sketch.line", json!({"points": on.flat(&[points[3], points[0]])}));
}

/// The body `W` with the parabola's wall, and a sketch `Spot` with a point on the wall's vertex line at z = 10.
fn wall(s: &mut Session, on: &Stand) {
    run(s, "sketch.create", json!({"plane": on.plane(0.0), "name": "P"}));
    outline(s, on, 1.0);
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "P", "profiles": [0], "distance": 30.0 * on.k, "name": "Wall", "body_name": "W"}));
    spot(s, on, [0.0, 0.0]);
}

/// A sketch with one point, at the height 10.
fn spot(s: &mut Session, on: &Stand, at: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": on.plane(10.0), "name": "Spot"}));
    run(s, "sketch.point", json!({"point": [at[0] * on.k, at[1] * on.k]}));
    run(s, "sketch.finish", json!({}));
}

/// The sketch `Flat`, its origin level with z = 12, drawn by `draw`, and then the open sketch `Marks`.
fn flat(s: &mut Session, on: &Stand, draw: impl FnOnce(&mut Session)) {
    run(s, "sketch.create", json!({"plane": on.plane(12.0), "name": "Flat"}));
    draw(s);
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
}

fn drawn(s: &mut Session, on: &Stand, points: &[[f64; 2]], closed: bool) {
    let points = on.flat(points);
    flat(s, on, |s| {
        run(s, "sketch.line", json!({"points": points, "closed": closed}));
    });
}

/// The call for the wall, at the vertex line's point.
fn at_vertex(on: &Stand) -> Value {
    json!({"source": "Flat", "face": list(on.at(0.0, 0.0, 15.0)), "anchor": list(on.at(0.0, 0.0, 10.0))})
}

fn ends(s: &Session, wire: &str) -> [Vec3; 2] {
    let all = pieces(s, wire);
    [all[0][0], all[all.len() - 1][1]]
}

#[track_caller]
fn close(p: Vec3, q: Vec3, by: f64) {
    assert!(p.dist(q) < by, "{p:?}, not {q:?}");
}

fn length(points: &[Vec3]) -> f64 {
    points.windows(2).map(|w| w[0].dist(w[1])).sum()
}

/// Why the sketch `Marks` fails.
fn why(s: &Session) -> Option<String> {
    let id = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    s.model.results.iter().find(|r| r.id == id).unwrap().error.clone()
}

/// A slanted line as long as the parabola from its vertex to x = 20, on walls that stand upright, turned and far
/// off, a hundredth of the size and a hundred times it: it rises evenly with the arc.
#[test]
fn a_line_goes_by_the_parabolas_length() {
    let turned = Stand { o: Vec3::new(2000.0, -1000.0, 500.0), x: Vec3::new(0.8, 0.0, -0.6), y: Vec3::new(0.0, 1.0, 0.0), k: 1.0 };
    for on in [PLAIN, turned, Stand { k: 0.01, ..PLAIN }, Stand { k: 100.0, ..PLAIN }, Stand { k: 100.0, ..turned }] {
        let mut s = crate::session();
        wall(&mut s, &on);
        drawn(&mut s, &on, &[[0.0, 0.0], [arc(20.0), 5.0]], false);
        let r = run(&mut s, WRAP, at_vertex(&on));
        let near = 4e-4_f64.max(3e-6 / on.k);
        assert!(r["bound"].as_f64().unwrap() <= near * on.k, "{r}");
        assert_eq!((&r["turns"], &r["notes"], &r["past_face"]), (&Value::Null, &Value::Null, &json!(false)), "{r}");
        let w = wires(&r)[0].clone();
        let [start, end] = ends(&s, &w);
        close(start, on.at(0.0, 0.0, 10.0), near * on.k);
        close(end, on.at(20.0, 10.0, 15.0), near * on.k);
        for p in along(&s, &w, 40) {
            let [x, y, z] = on.read(p);
            assert!((y - x * x / 40.0).abs() < near, "{:?} off the wall", [x, y, z]);
            assert!((arc(x) / arc(20.0) - (z - 10.0) / 5.0).abs() < near, "{:?} off the line", [x, y, z]);
        }
    }
}

/// Turned over, the sketch reads from behind: the same line goes to x = -20. Turned a quarter, it goes up.
#[test]
fn a_wrap_on_a_wall_turns_and_flips() {
    for (key, value, end) in [("flip", json!(true), [-20.0, 10.0, 10.0]), ("angle", json!(90), [0.0, 0.0, 10.0 + arc(20.0)])] {
        let mut s = crate::session();
        wall(&mut s, &PLAIN);
        drawn(&mut s, &PLAIN, &[[0.0, 0.0], [arc(20.0), 0.0]], false);
        let mut p = at_vertex(&PLAIN);
        p[key] = value;
        let r = run(&mut s, WRAP, p);
        close(ends(&s, &wires(&r)[0])[1], end.into(), 4e-4);
        // The quarter turn takes it over the top of the wall, along the same straight line.
        assert_eq!(r["past_face"], json!(key == "angle"), "{r}");
    }
}

/// Placed by a corner or an edge of the wall, the sketch follows it when the wall gets higher and when its
/// curve changes, keeping its size; made as it was, the wall gives the first curves again.
#[test]
fn a_wrap_follows_a_wall_that_changes() {
    for (anchor, height) in [(json!({"vertex": [40, 40, 30]}), [30.0, 50.0]), (json!({"edge": [40, 40, 17]}), [12.0, 12.0])] {
        let mut s = crate::session();
        // With a short side at each end of the back, so that the wall's two ends differ by name.
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        let third = 40.0 / 3.0;
        run(&mut s, "sketch.spline.control_point", json!({"points": [[-40, 40], [-third, -third], [third, -third], [40, 40]]}));
        run(&mut s, "sketch.line", json!({"points": [[40, 40], [40, 45], [-40, 45], [-40, 40]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "profiles": [0], "distance": 30, "name": "Wall", "body_name": "W"}));
        drawn(&mut s, &PLAIN, &[[0.0, 0.0], [-5.0, -3.0]], false);
        let r = run(&mut s, WRAP, json!({"source": "Flat", "face": [0, 0, 15], "anchor": anchor}));
        let w = wires(&r)[0].clone();
        run(&mut s, "sketch.finish", json!({}));
        let first = along(&s, &w, 20);
        close(ends(&s, &w)[0], Vec3::new(40.0, 40.0, height[0]), 4e-4);
        run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"extent.distance": "50"}}));
        assert_eq!(why(&s), None);
        close(ends(&s, &w)[0], Vec3::new(40.0, 40.0, height[1]), 4e-4);

        // The wall's corner pulled in: another curve, no parabola.
        let pull = |s: &mut Session, from: [f64; 2], to: [f64; 2]| {
            run(s, "sketch.edit", json!({"sketch": "P"}));
            run(s, "sketch.move_points", json!({"moves": [{"near": from, "to": to}]}));
            run(s, "sketch.finish", json!({}));
        };
        pull(&mut s, [40.0, 40.0], [36.0, 30.0]);
        assert_eq!(why(&s), None);
        let now = along(&s, &w, 200);
        close(now[0], Vec3::new(36.0, 30.0, height[1]), 4e-4);
        assert!((length(&now) - 34_f64.sqrt()).abs() < 1e-3, "{}", length(&now));
        pull(&mut s, [36.0, 30.0], [40.0, 40.0]);
        run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"extent.distance": "30"}}));
        let back = along(&s, &w, 20);
        assert_eq!(back.len(), first.len());
        assert!(back.iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-6), "the sketch wandered");
    }
}

/// A wrap on a wall edits in place, undoes, and is the same when it is saved and opened again.
#[test]
fn a_wrap_on_a_wall_edits_undoes_and_is_saved() {
    let mut s = crate::session();
    wall(&mut s, &PLAIN);
    drawn(&mut s, &PLAIN, &[[0.0, 0.0], [arc(20.0), 0.0]], false);
    let r = run(&mut s, WRAP, at_vertex(&PLAIN));
    let w = wires(&r)[0].clone();
    let mut p = at_vertex(&PLAIN);
    p["flip"] = json!(true);
    p["link"] = r["link"].clone();
    let e = run(&mut s, WRAP, p);
    assert_eq!((&e["link"], &e["wires"]), (&r["link"], &r["wires"]), "{e}");
    close(ends(&s, &w)[1], Vec3::new(-20.0, 10.0, 10.0), 4e-4);
    run(&mut s, "edit.undo", json!({}));
    close(ends(&s, &w)[1], Vec3::new(20.0, 10.0, 10.0), 4e-4);
    run(&mut s, "sketch.finish", json!({}));

    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    again.refresh();
    assert!(again.model.results.iter().all(|r| r.error.is_none()), "{:?}", again.model.results);
    assert_eq!(sketch(&again, "Marks").links[0].source, sketch(&s, "Marks").links[0].source);
    let (now, before) = (along(&again, &w, 10), along(&s, &w, 10));
    assert!(now.iter().zip(&before).all(|(a, b)| a.dist(*b) < 1e-9));
}

/// An ellipse's whole wall is one face that closes at its seam: an outline over the seam stays one curve
/// of its own length, and a line twice as long as the ellipse goes round twice.
#[test]
fn a_closed_wall_goes_round_over_its_seam() {
    let around = |t: f64| {
        let (sin, cos) = t.det_sin_cos();
        Vec3::new(30.0 * cos, 18.0 * sin, 0.0)
    };
    let steps = 40_000;
    let round = length(&(0..=steps).map(|i| around(std::f64::consts::TAU * f64::from(i) / f64::from(steps))).collect::<Vec<_>>());
    let body = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(s, "sketch.ellipse", json!({"center": [0, 0], "major": [30, 0], "minor_radius": 18}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "P", "profiles": [0], "distance": 40, "body_name": "W"}));
        spot(s, &PLAIN, [30.0, 0.0]);
    };
    let place = json!({"source": "Flat", "face": [0, 18, 20], "anchor": [30, 0, 10]});
    let on_wall = |p: &Vec3| assert!((p.x * p.x / 900.0 + p.y * p.y / 324.0 - 1.0).abs() < 1e-4, "{p:?}");

    let mut s = crate::session();
    body(&mut s);
    drawn(&mut s, &PLAIN, &[[-4.0, 0.0], [4.0, 0.0], [4.0, 5.0], [-4.0, 5.0]], true);
    let r = run(&mut s, WRAP, place.clone());
    assert_eq!(wires(&r).len(), 1, "{r}");
    let points = along(&s, &wires(&r)[0], 100);
    points.iter().for_each(on_wall);
    assert!((length(&points) - 26.0).abs() < 1e-2, "{}", length(&points));
    close(points[0], points[points.len() - 1], 1e-9);
    assert_eq!(r["notes"], Value::Null, "{r}");

    let mut s = crate::session();
    body(&mut s);
    drawn(&mut s, &PLAIN, &[[0.0, 0.0], [2.0 * round, 10.0]], false);
    let r = run(&mut s, WRAP, place.clone());
    assert!((r["turns"].as_f64().unwrap() - 2.0).abs() < 1e-5 && r["notes"] == Value::Null, "{r}");
    close(ends(&s, &wires(&r)[0])[1], Vec3::new(30.0, 0.0, 20.0), 1e-3);
    along(&s, &wires(&r)[0], 20).iter().for_each(on_wall);

    let mut s = crate::session();
    body(&mut s);
    drawn(&mut s, &PLAIN, &[[0.0, 0.0], [1.1 * round, 0.0], [1.1 * round, 5.0], [0.0, 5.0]], true);
    let r = run(&mut s, WRAP, place);
    assert!(r["notes"].to_string().contains("can lie over each other"), "{r}");
}

/// Text on a wall: each outline a 3D curve that closes, on the wall.
#[test]
fn text_wraps_on_a_wall() {
    let mut s = crate::session();
    wall(&mut s, &PLAIN);
    flat(&mut s, &PLAIN, |s| {
        run(s, "sketch.text", json!({"text": "LO", "at": [0, 0], "height": 8}));
    });
    let r = run(&mut s, WRAP, at_vertex(&PLAIN));
    let w = wires(&r);
    assert_eq!(w.len(), 3, "an L, and an O with its counter: {r}");
    for id in &w {
        let ends = pieces(&s, id);
        for (k, end) in ends.iter().enumerate() {
            assert!(end[1].dist(ends[(k + 1) % ends.len()][0]) < 1e-12, "{id}, piece {k}");
        }
        assert!(along(&s, id, 10).iter().all(|p| (p.y - p.x * p.x / 40.0).abs() < 4e-4), "{id}");
    }
}

/// A 12 x 10 mm rectangle wrapped on the wall splits it: its patch has 120 mm².
#[test]
fn a_wrapped_rectangle_splits_a_wall() {
    let mut s = crate::session();
    wall(&mut s, &PLAIN);
    drawn(&mut s, &PLAIN, &[[3.0, 0.0], [15.0, 0.0], [15.0, 10.0], [3.0, 10.0]], true);
    run(&mut s, WRAP, at_vertex(&PLAIN));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[0, 0, 15]], "body": "W", "sketch": "Marks"}));
    let faces = run(&mut s, "model.faces", json!({"body": "W"}));
    let areas: Vec<f64> = faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect();
    let side = 60.0 * arc(40.0);
    assert_eq!(areas.len(), 5, "the wall, its patch, the back and the two ends: {areas:?}");
    for want in [120.0, side - 120.0] {
        assert!(areas.iter().any(|a| (a - want).abs() < 5e-5 * want), "{areas:?} without {want}");
    }
}

/// What gives no place on a wall, or runs off its end, is refused with what to do, and nothing changes.
#[test]
fn places_off_a_wall_are_refused() {
    let past = [[0.0, 0.0], [arc(40.0) + 1.0, 0.0]];
    for (at, points, anchor, says) in [
        (
            [0.0, 0.0],
            &past[..],
            Value::Null,
            "a spline face has no axis to lay the sketch by: pick a corner, a sketch point or an edge along the face",
        ),
        ([0.0, 0.0], &past, json!({"edge": [0, 0, 30]}), "this edge isn't one of the straight lines along the face"),
        ([0.0, 0.0], &past, json!([0, 0, 10]), "runs past the end of the face"),
        // On the wall's inner side, beyond the centre of its bend.
        ([0.0, 30.0], &past, json!([0, 30, 10]), "the sketch point to place the sketch by is as near to two places of the face: pick another"),
        ([40.5, 41.0], &past, json!([40.5, 41, 10]), "the sketch point to place the sketch by lies past the end of the face: pick another"),
    ] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        outline(&mut s, &PLAIN, 1.0);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "profiles": [0], "distance": 30, "body_name": "W"}));
        spot(&mut s, &PLAIN, at);
        drawn(&mut s, &PLAIN, points, false);
        let mut p = json!({"source": "Flat", "face": [0, 0, 15]});
        if !anchor.is_null() {
            p["anchor"] = anchor;
        }
        let saved = s.doc.to_json();
        let e = s.execute(WRAP, &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{p}: a refused wrap changed the design");
    }
}

/// A face that bulges both ways is refused for how much it stretches, also before a place is picked.
#[test]
fn faces_that_dont_unroll_are_refused() {
    let mut s = crate::session();
    for (i, wide) in [1.0, 1.4, 1.0].into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": PLAIN.plane(15.0 * i as f64), "name": format!("S{i}")}));
        outline(&mut s, &PLAIN, wide);
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "body_name": "W"}));
    drawn(&mut s, &PLAIN, &[[0.0, 0.0], [5.0, 3.0]], false);
    let saved = s.doc.to_json();
    let e = s.execute(WRAP, &json!({"source": "Flat", "face": [0, 0, 15]})).unwrap_err().to_string();
    assert!(e.contains("the face stretches by up to about ") && e.contains(" % when it is laid flat"), "{e}");
    assert_eq!(s.doc.to_json(), saved);
}

/// A block whose side is the cone from `y = z² / 40` at x = 0, z from -40 to 40, to itself at half the size at
/// x = 100: its straight lines all run to (200, 0, 0). A short side at either end of the flat back, at y = 50,
/// tells its corners apart by name.
fn half_size(s: &mut Session) {
    let third = 40.0 / 3.0;
    for (x, k) in [(0.0, 1.0), (100.0, 0.5)] {
        let at = |points: &[[f64; 2]]| json!(points.iter().map(|p| p.map(|x| x * k)).collect::<Vec<_>>());
        run(s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": format!("S{x}")}));
        run(s, "sketch.spline.control_point", json!({"points": at(&[[40.0, 40.0], [-third, third], [-third, -third], [40.0, -40.0]])}));
        run(s, "sketch.line", json!({"points": at(&[[40.0, -40.0], [50.0, -40.0], [50.0, 40.0], [40.0, 40.0]])}));
        run(s, "sketch.finish", json!({}));
    }
    run(s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S100"}], "body_name": "W"}));
}

/// On a wall whose straight lines lean to either side of level, up is one way for the whole wall: a line drawn
/// up 10 runs along the edge it is placed on, away from the far end at either corner. An edited wrap moved from
/// one corner to the other lies as a new one there.
#[test]
fn up_is_one_way_over_a_wall() {
    // The line of the corner (100, 20, ±20) comes from (0, 40, ±40): 10 back along it.
    let want = |side: f64| {
        let along = Vec3::new(-100.0, 20.0, 20.0 * side);
        Vec3::new(100.0, 20.0, 20.0 * side) + along * (10.0 / along.len())
    };
    let mut ends_at = Vec::new();
    for (first, then) in [(1.0, -1.0), (-1.0, 1.0)] {
        let mut s = crate::session();
        half_size(&mut s);
        drawn(&mut s, &PLAIN, &[[0.0, 0.0], [0.0, 10.0]], false);
        let call = |side: f64| json!({"source": "Flat", "face": [50, 0, 0], "anchor": {"vertex": [100.0, 20.0, 20.0 * side]}});
        let r = run(&mut s, WRAP, call(first));
        let w = wires(&r)[0].clone();
        let new = ends(&s, &w)[1];
        let mut p = call(then);
        p["link"] = r["link"].clone();
        run(&mut s, WRAP, p);
        ends_at.push([(first, new), (then, ends(&s, &w)[1])]);
    }
    for (side, end) in ends_at.into_iter().flatten() {
        close(end, want(side), 1e-3);
    }
}

/// A wrapped line that fits the wall, and then no more as it is drawn longer: the sketch fails with the
/// reason, and it is back with the shorter line. The same where the wall comes to bulge both ways: placed by a
/// corner or by an edge, it is the wall that is named and not the pick.
#[test]
fn a_wrap_that_no_longer_fits_a_wall_fails_its_sketch() {
    let mut s = crate::session();
    wall(&mut s, &PLAIN);
    drawn(&mut s, &PLAIN, &[[0.0, 0.0], [30.0, 0.0]], false);
    let w = wires(&run(&mut s, WRAP, at_vertex(&PLAIN)))[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let first = along(&s, &w, 20);
    let pull = |s: &mut Session, from: f64, to: f64| {
        run(s, "sketch.edit", json!({"sketch": "Flat"}));
        run(s, "sketch.move_points", json!({"moves": [{"near": [from, 0], "to": [to, 0]}]}));
        run(s, "sketch.finish", json!({}));
    };
    // The wall ends at x = 40.
    pull(&mut s, 30.0, arc(40.0) + 1.0);
    let reason = why(&s).expect("the sketch fails");
    assert!(reason.contains("runs past the end of the face"), "{reason}");
    pull(&mut s, arc(40.0) + 1.0, 30.0);
    assert_eq!(why(&s), None);
    assert!(along(&s, &w, 20).iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-6));

    for anchor in [json!({"vertex": [100, 20, 20]}), json!({"edge": [50, 30, 30]})] {
        let mut s = crate::session();
        half_size(&mut s);
        drawn(&mut s, &PLAIN, &[[0.0, 0.0], [0.0, 5.0]], false);
        let made = run(&mut s, WRAP, json!({"source": "Flat", "face": [50, 0, 0], "anchor": anchor}));
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(why(&s), None);
        // The far section's middle pulled out by its control points: no cone any more.
        run(&mut s, "sketch.edit", json!({"sketch": "S100"}));
        let pulled = [20.0 / 3.0, -20.0 / 3.0].map(|z| json!({"near": [-20.0 / 3.0, z], "to": [-20.0, z]}));
        run(&mut s, "sketch.move_points", json!({"moves": pulled}));
        run(&mut s, "sketch.finish", json!({}));
        let reason = why(&s).expect("the sketch fails");
        assert!(reason.contains("the face stretches by up to about"), "{anchor}: {reason}");
        // The window still has both picks: the pulled points leave the corner and its edge where they were.
        run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
        let shown = s.wrap_shown(made["link"].as_str().unwrap()).unwrap();
        assert!(shown.face.is_some() && !shown.anchor_lost, "{shown:?}");
        let (at, want) = match shown.anchor {
            Some(LinkSource::Vertex { at, .. }) => (at, Vec3::new(100.0, 20.0, 20.0)),
            Some(LinkSource::Edge { at, .. }) => (at, Vec3::new(50.0, 30.0, 30.0)),
            other => panic!("{anchor}: {other:?}"),
        };
        close(at, want, 1e-4);
    }
}

/// A quarter of a cylinder and of a cone, held as splines: a line up the side lies as on the exact ones.
#[test]
fn round_faces_held_as_splines_take_a_wrap() {
    use solidcraft_kernel::api::eval::CurveEval as _;
    // A quarter of a turn of a rational quadratic is exact, and its loft is straight between the sections.
    let weight = 0.5_f64.sqrt();
    let row = |r: f64, z: f64| [[r, 0.0, z, 1.0], [r * weight, r * weight, z * weight, weight], [0.0, r, z, 1.0]];
    for (top, place) in [(10.0, [10.0, 0.0, 20.0]), (5.0, [7.5, 0.0, 20.0])] {
        let surface = solidcraft_kernel::api::record::brep::Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: row(10.0, 0.0).into_iter().zip(row(top, 40.0)).map(|(a, b)| vec![a, b]).collect(),
        };
        let wall = solidcraft_kernel::developables::unroll(&surface).unwrap();
        let line = wall.line_at(place).unwrap();
        let flat = solidcraft_kernel::developables::FlatPlace {
            at: place,
            outward: (place, [1.0, 0.0, (10.0 - top) / 40.0]),
            up: [0.0, 0.0, 1.0],
            from: [0.0, 0.0],
            angle: 0.0,
            flip: false,
        };
        assert!(line.up(wall.lean(), flat.up).unwrap()[2] > 0.9);
        // Up along the side by 8: on the cone 8 · 40 / √(40² + 5²) higher, and as much nearer the axis.
        let up = solidcraft_kernel::api::record::brep::Curve::Line { start: [0.0; 3], end: [0.0, 8.0, 0.0] };
        let made = wall.wrap(&flat, &[(vec![(up, [0.0, 1.0])], false)], 1e-5).unwrap();
        let (curve, span) = &made[0].curves[0];
        let end = solidcraft_kernel::record_curve(curve).unwrap().point(span[1]).unwrap();
        let slope = (10.0 - top) / 40.0;
        let rise = 8.0 / (1.0 + slope * slope).sqrt();
        close(end, Vec3::new(place[0] - rise * slope, 0.0, 20.0 + rise), 2e-5);
    }
}

/// The time of a text of 200 letters on a wall, printed: the command, and the rebuild after it.
#[test]
#[ignore = "prints a time"]
fn two_hundred_letters_on_a_wall_timed() {
    let mut s = crate::session();
    let on = Stand { k: 10.0, ..PLAIN };
    wall(&mut s, &on);
    flat(&mut s, &on, |s| {
        for line in 0..4 {
            let text = "Round the wall it goes and on to its far end, Bo".repeat(2);
            let words: String = text.chars().filter(|c| *c != ' ').take(50).collect();
            run(s, "sketch.text", json!({"text": words, "at": [-380.0, 12.0 * f64::from(line)], "height": 8}));
        }
    });
    let from = std::time::Instant::now();
    let r = run(&mut s, WRAP, at_vertex(&on));
    println!("200 letters, {} outlines: the command {:?}", wires(&r).len(), from.elapsed());
    let from = std::time::Instant::now();
    run(&mut s, "sketch.finish", json!({}));
    println!("the sketch finished {:?}", from.elapsed());
    s.refresh();
    println!("curves: {}", wires(&r).iter().map(|w| pieces(&s, w).len()).sum::<usize>());
}

/// The areas of a body's faces.
fn areas(s: &mut Session, body: &str) -> Vec<f64> {
    let faces = run(s, "model.faces", json!({"body": body}));
    faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect()
}

/// Has a face of the area `want`, to a share of `by`.
#[track_caller]
fn has_area(all: &[f64], want: f64, by: f64) {
    assert!(all.iter().any(|a| (a - want).abs() < by * want), "{all:?} without {want}");
}

/// Splits the wall through `at` by the finished sketch `Marks`.
fn split(s: &mut Session, body: &str, at: [f64; 3]) {
    run(s, "sketch.finish", json!({}));
    run(s, "solid.split_face", json!({"faces": [at], "body": body, "sketch": "Marks"}));
}

const RECTANGLE: [[f64; 2]; 4] = [[3.0, 0.0], [15.0, 0.0], [15.0, 10.0], [3.0, 10.0]];

/// A loft from the parabola to itself at half the size is a cone's wall: the rectangle keeps its 120 mm² there.
#[test]
fn a_lofted_wall_that_unrolls_takes_a_wrap() {
    let mut s = crate::session();
    for (i, wide) in [1.0, 0.5].into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": PLAIN.plane(30.0 * i as f64), "name": format!("S{i}")}));
        outline(&mut s, &PLAIN, wide);
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}], "body_name": "W"}));
    spot(&mut s, &PLAIN, [0.0, 0.0]);
    drawn(&mut s, &PLAIN, &RECTANGLE, true);
    let r = run(&mut s, WRAP, at_vertex(&PLAIN));
    let points = along(&s, &wires(&r)[0], 100);
    assert!((length(&points) - 44.0).abs() < 1e-2, "{}", length(&points));
    for p in &points {
        // The section at the height z is the parabola at the scale 1 - z / 60.
        let k = 1.0 - p.z / 60.0;
        assert!((p.y - p.x * p.x / (40.0 * k)).abs() < 1e-3, "{p:?} off the wall");
    }
    split(&mut s, "W", [-5.0, 25.0 / 30.0, 15.0]);
    has_area(&areas(&mut s, "W"), 120.0, 5e-5);
}

/// The wall written to a STEP file and read again takes the wrap the first one does.
#[test]
fn an_imported_wall_takes_a_wrap() {
    let mut s = crate::session();
    wall(&mut s, &PLAIN);
    let path = std::env::temp_dir().join(format!("solidcraft-wrap-wall-{}.step", std::process::id()));
    run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    std::fs::remove_file(path).unwrap();
    let body = s.model.state().bodies[0].name.clone();
    spot(&mut s, &PLAIN, [0.0, 0.0]);
    drawn(&mut s, &PLAIN, &RECTANGLE, true);
    let r = run(&mut s, WRAP, at_vertex(&PLAIN));
    let points = along(&s, &wires(&r)[0], 100);
    assert!((length(&points) - 44.0).abs() < 1e-2, "{}", length(&points));
    assert!(points.iter().all(|p| (p.y - p.x * p.x / 40.0).abs() < 4e-4));
    split(&mut s, &body, [0.0, 0.0, 15.0]);
    has_area(&areas(&mut s, &body), 120.0, 5e-5);
}

/// A letter with a hole in it keeps its area, its ring and its counter each as on a flat face.
#[test]
fn text_with_a_hole_keeps_its_area_on_a_wall() {
    let letter = |s: &mut Session| {
        run(s, "sketch.text", json!({"text": "O", "at": [3, 0], "height": 10}));
    };
    // The ring and the counter as flat areas: each extruded by 1.
    let want = [0, 1].map(|profile| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
        letter(&mut s);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Flat", "profiles": [profile], "distance": 1}));
        s.model.state().bodies[0].volume().unwrap()
    });

    let mut s = crate::session();
    wall(&mut s, &PLAIN);
    flat(&mut s, &PLAIN, letter);
    run(&mut s, WRAP, at_vertex(&PLAIN));
    split(&mut s, "W", [-10.0, 2.5, 15.0]);
    let all = areas(&mut s, "W");
    assert_eq!(all.len(), 6, "the wall, the ring, the counter, the back and the two ends: {all:?}");
    for a in want {
        has_area(&all, a, 1e-5);
    }
}

/// A wall with a hole drilled through it and its corner cut off is still the one wall: beside them the sketch
/// lies as on the whole one, and over the hole it says that it leaves the face.
#[test]
fn a_trimmed_wall_takes_a_wrap() {
    for (points, past) in [(&RECTANGLE[..], false), (&[[-15.0, 2.0], [-3.0, 2.0]], true)] {
        let mut ends_at = Vec::new();
        for trimmed in [false, true] {
            let mut s = crate::session();
            wall(&mut s, &PLAIN);
            if trimmed {
                run(&mut s, "solid.cylinder", json!({"base": [-10, -5, 14], "axis": [0, 1, 0], "radius": 3, "height": 60, "operation": "cut"}));
                run(&mut s, "solid.box", json!({"length": 20, "width": 60, "height": 10, "corner": [25, -5, 22], "operation": "cut"}));
            }
            drawn(&mut s, &PLAIN, points, points.len() > 2);
            let r = run(&mut s, WRAP, at_vertex(&PLAIN));
            assert_eq!(r["past_face"], json!(trimmed && past), "{r}");
            ends_at.push(along(&s, &wires(&r)[0], 20));
        }
        assert!(ends_at[0].iter().zip(&ends_at[1]).all(|(a, b)| a.dist(*b) < 1e-9));
    }
}
