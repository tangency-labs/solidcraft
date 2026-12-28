//! `sketch.wrap_to_face`: flat sketches wrapped round cylinders and cones, checked against
//! closed-form values. On a cylinder of radius `r` about Z, a sketch laid at `(r, 0, h)` puts its
//! point `(x, y)` at `(r cos(x/r), r sin(x/r), h + y)`, read from outside.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{LinkSource, Sketch};

use crate::Session;

/// The kernel's target on the bodies here, 40 mm and more across: a millionth of their size.
const NEAR: f64 = 2e-4;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A cylinder of radius 10 from z = 0 to 40.
fn bar(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar", "body_name": "B"}));
}

/// A flat sketch `Flat`, drawn by `draw`, then the sketch `Marks` left open for the wrap.
fn flat(s: &mut Session, draw: impl FnOnce(&mut Session)) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    draw(s);
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
}

/// The sketch `name` as the model now has it.
fn sketch(s: &Session, name: &str) -> Sketch {
    let id = s.doc.features.iter().find(|f| f.name == name).unwrap().id;
    s.model.state().sketch(id).unwrap().sketch.clone()
}

/// The ends of each exact piece of the 3D curve `wire` of `Marks`.
fn pieces(s: &Session, wire: &str) -> Vec<[Vec3; 2]> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let sk = sketch(s, "Marks");
    let w = &sk.wires[sk.wire_index(wire).unwrap()];
    let end = |c: &solidcraft_sketch::WireCurve, t: f64| solidcraft_kernel::record_curve(&c.curve).unwrap().point(t).unwrap();
    w.exact.iter().map(|c| [end(c, c.interval[0]), end(c, c.interval[1])]).collect()
}

/// Points along the exact 3D curve `wire` of `Marks`, `n` steps to a piece.
fn along(s: &Session, wire: &str, n: usize) -> Vec<Vec3> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let sk = sketch(s, "Marks");
    let w = &sk.wires[sk.wire_index(wire).unwrap()];
    let mut out = Vec::new();
    for c in &w.exact {
        let e = solidcraft_kernel::record_curve(&c.curve).unwrap();
        let [a, b] = c.interval;
        out.extend((0..=n).map(|k| e.point(a + (b - a) * k as f64 / n as f64).unwrap()));
    }
    out
}

fn length(points: &[Vec3]) -> f64 {
    points.windows(2).map(|w| w[0].dist(w[1])).sum()
}

fn wires(r: &Value) -> Vec<String> {
    r["wires"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
}

/// The point of the bar of radius `r` that `(x, y)` of a sketch laid at `(r, 0, 20)` lies at.
fn on_bar(r: f64, x: f64, y: f64) -> Vec3 {
    let (sin, cos) = (x / r).det_sin_cos();
    Vec3::new(r * cos, r * sin, 20.0 + y)
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < NEAR
}

/// A slanted line wraps to a helix: every point of it is on the cylinder, and rises evenly with its
/// angle.
#[test]
fn a_slanted_line_wraps_to_a_helix() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [20, 10]]}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let w = wires(&r);
    assert_eq!(w.len(), 1, "{r}");
    assert!((r["turns"].as_f64().unwrap() - 20.0 / (std::f64::consts::TAU * 10.0)).abs() < 1e-6, "{r}");
    assert!(r["bound"].as_f64().unwrap() < NEAR && r["past_face"] == json!(false), "{r}");
    let ends = pieces(&s, &w[0]);
    let (first, last) = (ends[0][0], ends[ends.len() - 1][1]);
    assert!(near(first, on_bar(10.0, 0.0, 0.0)) && near(last, on_bar(10.0, 20.0, 10.0)), "{first:?} {last:?}");
    for p in along(&s, &w[0], 50) {
        assert!(near(p, on_bar(10.0, 2.0 * (p.z - 20.0), p.z - 20.0)), "{p:?}");
    }
}

/// A rectangle and the other three ways to lay it: turned a quarter, moved, and turned over.
#[test]
fn the_place_turns_moves_and_flips_the_sketch() {
    for (extra, corner) in [
        (json!({}), on_bar(10.0, 12.0, 10.0)),
        (json!({"angle": 90}), on_bar(10.0, -10.0, 12.0)),
        (json!({"from": [2, 3]}), on_bar(10.0, 10.0, 7.0)),
        (json!({"flip": true}), on_bar(10.0, -12.0, 10.0)),
        (json!({"anchor": [0, 10, 15]}), on_bar(10.0, 12.0 + 5.0 * std::f64::consts::PI, 5.0)),
    ] {
        let mut s = crate::session();
        bar(&mut s);
        flat(&mut s, |s| {
            run(s, "sketch.line", json!({"points": [[0, 0], [12, 0], [12, 10], [0, 10]], "closed": true}));
        });
        let mut p = json!({"source": "Flat", "face": [10, 0, 20]});
        for (k, v) in extra.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        let r = run(&mut s, "sketch.wrap_to_face", p);
        let w = wires(&r);
        assert_eq!(w.len(), 1, "a closed outline is one 3D curve: {r}");
        let ends = pieces(&s, &w[0]);
        assert!(ends.iter().flatten().any(|e| near(*e, corner)), "{extra}: {ends:?}, not {corner:?}");
        assert!(near(ends[0][0], ends[ends.len() - 1][1]), "{extra}: it closes");
        assert!((length(&along(&s, &w[0], 200)) - 44.0).abs() < 1e-2, "{extra}: 44 mm round, as drawn");
    }
}

/// In a hole the outside of the material is within: the sketch reads right from the axis, so its X
/// runs the other way round.
#[test]
fn in_a_hole_the_sketch_reads_right_from_within() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 40, "body_name": "B"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "operation": "cut", "targets": ["B"]}));
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [5, 3]]}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let ends = pieces(&s, &wires(&r)[0]);
    let last = ends[ends.len() - 1][1];
    assert!(near(last, on_bar(10.0, -5.0, 3.0)), "{last:?}");
}

/// A 10 mm square on a cone keeps its sides' lengths, measured along the curves.
#[test]
fn a_square_on_a_cone_keeps_its_size() {
    let mut s = crate::session();
    run(&mut s, "solid.cone", json!({"radius": 30, "top_radius": 10, "height": 40, "body_name": "B"}));
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[-5, -5], [5, -5], [5, 5], [-5, 5]], "closed": true}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [20, 0, 20]}));
    let w = wires(&r);
    assert_eq!((w.len(), &r["past_face"]), (1, &json!(false)), "{r}");
    let points = along(&s, &w[0], 200);
    assert!((length(&points) - 40.0).abs() < 1e-2, "{}", length(&points));
    for p in &points {
        // The cone's radius falls 1 mm for each 2 mm up.
        assert!((p.x.det_hypot(p.y) - (30.0 - p.z / 2.0)).abs() < NEAR, "{p:?}");
    }
}

/// What can't be wrapped is refused with its reason, and the design stays as it was.
#[test]
fn what_cannot_be_wrapped_is_refused_and_changes_nothing() {
    let mut s = crate::session();
    bar(&mut s);
    run(&mut s, "solid.cone", json!({"radius": 10, "height": 20, "base": [100, 0, 0], "body_name": "Tip"}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [200, 0, 0], "body_name": "Ball"}));
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [0, 100]]}));
    });
    for (p, says) in [
        (json!({"source": "Flat", "face": [5, 0, 40]}), "the face is flat"),
        (json!({"source": "Flat", "face": [210, 0, 0]}), "cylindrical or conical face"),
        (json!({"source": "Flat", "face": [105, 0, 10]}), "reaches the cone's tip"),
        (json!({"source": "Marks", "face": [10, 0, 20]}), "can't hold its own curves"),
        (json!({"source": "None", "face": [10, 0, 20]}), "no sketch `None`"),
        (json!({"source": "Flat", "face": [10, 0, 20], "curves": ["nope"]}), "sketch curve nope"),
        (json!({"source": "Flat", "face": [10, 0, 20], "curves": []}), "curves"),
        (json!({"source": "Flat", "face": [10, 0, 20], "angle": 1e300}), "angle"),
        (json!({"source": "Flat", "face": [10, 0, 20], "link": "nope"}), "no link `nope`"),
        (json!({"source": "Flat"}), "face"),
    ] {
        let saved = s.doc.to_json();
        let e = s.execute("sketch.wrap_to_face", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{p}: a refused wrap changed the design");
    }
}

/// The bar made wider: the sketch keeps its lengths, on the new radius, and made as it was the
/// curves are the first ones again.
#[test]
fn a_wrap_follows_its_face_and_comes_back() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [12, 0], [12, 10], [0, 10]], "closed": true}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let w = wires(&r)[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let first = along(&s, &w, 20);
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"radius": "12"}}));
    let ends = pieces(&s, &w);
    assert!(ends.iter().flatten().any(|e| near(*e, on_bar(12.0, 12.0, 10.0))), "{ends:?}");
    assert!((length(&along(&s, &w, 200)) - 44.0).abs() < 1e-2);
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"radius": "10"}}));
    let back = along(&s, &w, 20);
    assert_eq!(back.len(), first.len());
    assert!(back.iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-9), "the sketch wandered");
}

/// With no curves listed the wrap takes what is drawn later, and an outline deleted takes only its
/// own 3D curve away: the others keep their ids.
#[test]
fn a_wrap_of_every_curve_follows_the_sketch() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [2, 0]]}));
        run(s, "sketch.line", json!({"points": [[0, 3], [2, 3]]}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let w = wires(&r);
    assert_eq!(w.len(), 2, "{r}");
    run(&mut s, "sketch.finish", json!({}));
    let first = sketch(&s, "Flat").curves[0].id.clone();
    run(&mut s, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut s, "sketch.delete", json!({"entities": [first]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 6], [2, 6]]}));
    run(&mut s, "sketch.finish", json!({}));
    let now: Vec<String> = sketch(&s, "Marks").wires.iter().map(|w| w.id.clone()).collect();
    assert_eq!(now.len(), 2, "{now:?}");
    assert!(!now.contains(&w[0]) && now.contains(&w[1]), "{now:?} from {w:?}");
    assert!(near(pieces(&s, &w[1])[0][0], on_bar(10.0, 0.0, 3.0)), "the second line's curve is still its own");
    let new = now.iter().find(|id| **id != w[1]).unwrap().clone();
    assert!(near(pieces(&s, &new)[0][0], on_bar(10.0, 0.0, 6.0)));
    // Another rebuild gives the new curve the same id.
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"height": "50"}}));
    assert_eq!(sketch(&s, "Marks").wires.iter().map(|w| w.id.clone()).collect::<Vec<_>>(), now);
}

/// Construction curves are left out and named; a listed curve is wrapped alone.
#[test]
fn construction_is_left_out_and_listed_curves_are_taken_alone() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [2, 0]]}));
        run(s, "sketch.line", json!({"points": [[0, 3], [2, 3]]}));
        run(s, "sketch.line", json!({"points": [[0, 6], [2, 6]], "construction": true}));
    });
    let ids: Vec<String> = sketch(&s, "Flat").curves.iter().map(|c| c.id.clone()).collect();
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    assert_eq!((wires(&r).len(), &r["left_out"]), (2, &json!([ids[2]])), "{r}");
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20], "curves": [ids[1]]}));
    let w = wires(&r);
    assert_eq!(w.len(), 1, "{r}");
    assert!(near(pieces(&s, &w[0])[0][0], on_bar(10.0, 0.0, 3.0)));
}

/// `link` changes a wrap in one undo step, its link and its 3D curves keeping their ids.
#[test]
fn a_wrap_edits_in_place() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [5, 0]]}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let e = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20], "angle": 90, "link": r["link"]}));
    assert_eq!((&e["link"], &e["wires"]), (&r["link"], &r["wires"]), "{e}");
    let w = wires(&e)[0].clone();
    let end = |s: &Session| pieces(s, &w).last().unwrap()[1];
    assert!(near(end(&s), on_bar(10.0, 0.0, 5.0)), "{:?}", end(&s));
    run(&mut s, "edit.undo", json!({}));
    assert!(near(end(&s), on_bar(10.0, 5.0, 0.0)), "{:?}", end(&s));
}

/// Saved and opened again, the link and its curves are the same.
#[test]
fn a_wrap_is_saved_with_its_place() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [12, 0], [12, 10], [0, 10]], "closed": true}));
    });
    let p = json!({"source": "Flat", "face": [10, 0, 20], "angle": 30, "from": [1, 2], "flip": true});
    let r = run(&mut s, "sketch.wrap_to_face", p);
    run(&mut s, "sketch.finish", json!({}));
    let w = wires(&r)[0].clone();
    let (before, points) = (sketch(&s, "Marks"), along(&s, &w, 10));
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    again.refresh();
    assert!(again.model.results.iter().all(|r| r.error.is_none()), "{:?}", again.model.results);
    let after = sketch(&again, "Marks");
    assert_eq!(after.links[0].source, before.links[0].source);
    let LinkSource::WrappedOnFace { place, made, .. } = &after.links[0].source else { panic!("a wrapped sketch") };
    assert_eq!((place.angle, place.from.x, place.from.y, place.flip), (30.0, 1.0, 2.0, true));
    assert_eq!((made.len(), made[0].len()), (1, 4));
    assert!(along(&again, &w, 10).iter().zip(&points).all(|(a, b)| a.dist(*b) < 1e-9));
}

/// An outline as wide as the face is round has two of its sides on each other: it is wrapped, and
/// the reply says so.
#[test]
fn an_outline_a_whole_turn_wide_is_said_to_lie_on_itself() {
    let mut s = crate::session();
    bar(&mut s);
    let round = std::f64::consts::TAU * 10.0;
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [round, 0], [round, 5], [0, 5]], "closed": true}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    assert!((r["turns"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{r}");
    assert!(r["notes"][0].as_str().unwrap().contains("lies on itself"), "{r}");
}

/// Text wraps with its letters' outlines, each a 3D curve that closes.
#[test]
fn text_wraps_as_closed_outlines() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.text", json!({"text": "LO", "at": [0, 0], "height": 5}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let w = wires(&r);
    assert_eq!(w.len(), 3, "an L, and an O with its counter: {r}");
    for id in &w {
        let ends = pieces(&s, id);
        assert!(near(ends[0][0], ends[ends.len() - 1][1]), "{id}");
    }
}

/// The wrapped outline splits its face: a 12 x 10 mm rectangle cuts out 120 mm² of the bar's side.
#[test]
fn a_wrapped_rectangle_splits_its_face() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [12, 0], [12, 10], [0, 10]], "closed": true}));
    });
    run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[-10, 0, 20]], "body": "B", "sketch": "Marks"}));
    let faces = run(&mut s, "model.faces", json!({"body": "B"}));
    let areas: Vec<f64> = faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect();
    let side = std::f64::consts::TAU * 10.0 * 40.0;
    assert_eq!(areas.len(), 4, "the side, its patch and the two ends: {areas:?}");
    for want in [120.0, side - 120.0] {
        assert!(areas.iter().any(|a| (a - want).abs() < 2e-3 * want), "{areas:?} without {want}");
    }
}
