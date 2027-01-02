//! `sketch.wrap_to_face`: flat sketches wrapped round cylinders and cones, checked against
//! closed-form values. On a cylinder of radius `r` about Z, a sketch laid at `(r, 0, h)` puts its
//! point `(x, y)` at `(r cos(x/r), r sin(x/r), h + y)`, read from outside. How a wrap finds its face and
//! its place again is in `sketch_wrap_names_tests.rs`.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{LinkSource, Sketch};

use crate::Session;

/// The kernel's target on the bodies here, 40 mm and more across: a millionth of their size.
pub(super) const NEAR: f64 = 2e-4;

pub(super) fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A cylinder of radius 10 from z = 0 to 40.
pub(super) fn bar(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar", "body_name": "B"}));
}

/// A flat sketch `Flat`, drawn by `draw`, then the sketch `Marks` left open for the wrap. It stands 60
/// from the Z axis, its origin 20 up, and faces +X with its Y up: round a body on the axis its origin
/// lies on the +X side at z = 20.
pub(super) fn flat(s: &mut Session, draw: impl FnOnce(&mut Session)) {
    flat_on(s, json!({"origin": [60, 0, 20], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}), draw);
}

pub(super) fn flat_on(s: &mut Session, plane: Value, draw: impl FnOnce(&mut Session)) {
    run(s, "sketch.create", json!({"plane": plane, "name": "Flat"}));
    draw(s);
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
}

/// The sketch `name` as the model now has it.
pub(super) fn sketch(s: &Session, name: &str) -> Sketch {
    let id = s.doc.features.iter().find(|f| f.name == name).unwrap().id;
    s.model.state().sketch(id).unwrap().sketch.clone()
}

/// The ends of each exact piece of the 3D curve `wire` of `Marks`.
pub(super) fn pieces(s: &Session, wire: &str) -> Vec<[Vec3; 2]> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let sk = sketch(s, "Marks");
    let w = &sk.wires[sk.wire_index(wire).unwrap()];
    let end = |c: &solidcraft_sketch::WireCurve, t: f64| solidcraft_kernel::record_curve(&c.curve).unwrap().point(t).unwrap();
    w.exact.iter().map(|c| [end(c, c.interval[0]), end(c, c.interval[1])]).collect()
}

/// Points along the exact 3D curve `wire` of `Marks`, `n` steps to a piece.
pub(super) fn along(s: &Session, wire: &str, n: usize) -> Vec<Vec3> {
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

pub(super) fn wires(r: &Value) -> Vec<String> {
    r["wires"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
}

/// The point of the bar of radius `r` that `(x, y)` of a sketch laid at `(r, 0, 20)` lies at.
pub(super) fn on_bar(r: f64, x: f64, y: f64) -> Vec3 {
    let (sin, cos) = (x / r).det_sin_cos();
    Vec3::new(r * cos, r * sin, 20.0 + y)
}

pub(super) fn near(a: Vec3, b: Vec3) -> bool {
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
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Spot"}));
        run(&mut s, "sketch.point", json!({"point": [0, 10]}));
        run(&mut s, "sketch.finish", json!({}));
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

/// In a hole the outside of the material is within: the sketch reads right from the axis. Facing +X it
/// lies where the wall does too, across the axis, its X still running toward +Y.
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
    let across = std::f64::consts::PI * 10.0;
    assert!(near(ends[0][0], on_bar(10.0, across, 0.0)) && near(last, on_bar(10.0, across - 5.0, 3.0)), "{ends:?}");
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
    run(&mut s, "solid.cone", json!({"radius": 10, "height": 40, "base": [100, 0, 0], "body_name": "Tip"}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [200, 0, 0], "body_name": "Ball"}));
    // Two points on the axes, at z = 20 and z = 60.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Spots"}));
    run(&mut s, "sketch.point", json!({"point": [0, 20]}));
    run(&mut s, "sketch.point", json!({"point": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [0, 100]]}));
    });
    for (p, says) in [
        (json!({"source": "Flat", "face": [5, 0, 40]}), "the face is flat"),
        (json!({"source": "Flat", "face": [210, 0, 0]}), "cylindrical or conical face"),
        (json!({"source": "Flat", "face": [107, 0, 10]}), "reaches the cone's tip"),
        (json!({"source": "Marks", "face": [10, 0, 20]}), "can't hold its own curves"),
        (json!({"source": "None", "face": [10, 0, 20]}), "no sketch `None`"),
        (json!({"source": "Flat", "face": [10, 0, 20], "curves": ["nope"]}), "sketch curve nope"),
        (json!({"source": "Flat", "face": [10, 0, 20], "curves": []}), "curves"),
        (json!({"source": "Flat", "face": [10, 0, 20], "angle": 1e300}), "angle"),
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": [0, 10, 20]}), "no corner, edge or sketch point at (0, 10, 20)"),
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": {"face": [0, 10, 20]}}), "`anchor` must be"),
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": {"edge": [0, 10, 20]}}), "no edge at (0, 10, 20)"),
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": {"vertex": [0, 10, 40]}}), "no corner at (0, 10, 40)"),
        // The ends of the cylinder's seam are the kernel's corners, not the design's.
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": {"vertex": [10, 0, 40]}}), "corner"),
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": {"sketch": "Spots", "point": "nope"}}), "sketch point nope"),
        (
            json!({"source": "Flat", "face": [10, 0, 20], "anchor": [0, 0, 20]}),
            "the sketch point to place the sketch by is on the face's axis: pick another",
        ),
        (
            json!({"source": "Flat", "face": [107, 0, 10], "anchor": [100, 0, 60]}),
            "the sketch point to place the sketch by is on the face's axis: pick another",
        ),
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": {"edge": [107.5, 0, 10]}}), "no edge at"),
        (json!({"source": "Flat", "face": [10, 0, 20], "anchor": {"edge": [110, 0, 0]}}), "neither round the face's axis nor along the face"),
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
    // The sketch stored while the bar is wide: its place is still the one the command wrote.
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    run(&mut s, "sketch.finish", json!({}));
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

/// A curve of the sketch goes and another is drawn while a 3D line is joined to each wrapped curve: the
/// joint to the one that went goes with it and the rebuild names it, and the other still holds. Listed
/// curves changed by the command do the same, and its reply names the joint.
#[test]
fn a_joint_to_a_curve_that_went_goes_with_it() {
    let joined = || {
        let mut s = crate::session();
        bar(&mut s);
        flat(&mut s, |s| {
            run(s, "sketch.line", json!({"points": [[0, 0], [2, 0]]}));
            run(s, "sketch.line", json!({"points": [[0, 3], [2, 3]]}));
        });
        let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let mut joints = Vec::new();
        for (z, wire) in [20, 23].into_iter().zip(wires(&r)) {
            let line = run(&mut s, "sketch.line3d", json!({"points": [[15, 0, z], [30, 0, z]]}));
            let start = format!("{}.start", line["curves"][0].as_str().unwrap());
            let joint = run(&mut s, "sketch.constraint.coincident", json!({"a": start, "b": format!("{wire}.start")}));
            joints.push(joint["constraint"].as_str().unwrap().to_string());
        }
        (s, r, joints)
    };
    let held = |s: &Session| sketch(s, "Marks").wire_constraints.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let lines = |s: &Session| sketch(s, "Flat").curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>();

    let (mut s, _, joints) = joined();
    assert_eq!(held(&s), joints);
    run(&mut s, "sketch.finish", json!({}));
    let first = lines(&s)[0].clone();
    run(&mut s, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut s, "sketch.delete", json!({"entities": [first]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 6], [2, 6]]}));
    run(&mut s, "sketch.finish", json!({}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(held(&s), joints[1..]);
    assert!(said(&s).contains(&format!("removed 1 constraint on geometry that is gone ({})", joints[0])), "{}", said(&s));

    let (mut s, r, joints) = joined();
    let second = lines(&s)[1].clone();
    let p = json!({"source": "Flat", "face": [10, 0, 20], "link": r["link"], "curves": [second]});
    let now = run(&mut s, "sketch.wrap_to_face", p);
    assert_eq!(wires(&now), wires(&r)[1..]);
    assert_eq!(now["dropped_constraints"], json!([joints[0]]), "{now}");
    assert_eq!(held(&s), joints[1..]);
}

/// Joins the start of a new 3D line in the open sketch to `end` of the wrapped curve `wire`.
fn joined(s: &mut Session, wire: &str, end: &str) {
    run(s, "sketch.options", json!({"sketch_3d": true}));
    let line = run(s, "sketch.line3d", json!({"points": [[15, 0, 20], [30, 0, 20]]}));
    let start = format!("{}.start", line["curves"][0].as_str().unwrap());
    run(s, "sketch.constraint.coincident", json!({"a": start, "b": format!("{wire}.{end}")}));
}

/// Where the 3D line of [`joined`] starts.
fn joint(s: &Session) -> Vec3 {
    let sk = sketch(s, "Marks");
    assert_eq!(sk.wire_constraints.len(), 1);
    sk.wires.iter().find(|w| w.link.is_none()).unwrap().fit[0]
}

/// Edits `Flat` by deleting its curve `id`.
fn without(s: &mut Session, id: &str) {
    run(s, "sketch.edit", json!({"sketch": "Flat"}));
    run(s, "sketch.delete", json!({"entities": [id]}));
    run(s, "sketch.finish", json!({}));
}

/// Two lines drawn toward each other are one 3D curve. The one it was found from goes: the other alone
/// was drawn the other way, but what is joined to the end it leaves stays there, also after Undo, Redo
/// and opening the design again, and when the curve is drawn anew.
#[test]
fn a_joint_stays_at_the_end_that_is_left() {
    let mut s = crate::session();
    bar(&mut s);
    let mut ids = Vec::new();
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [5, 0]]}));
        run(s, "sketch.line", json!({"points": [[10, 3], [5, 0]]}));
        let id = s.active_sketch.unwrap();
        ids = s.doc.sketch(id).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let w = wires(&r);
    assert_eq!((w.len(), ids.len()), (1, 2), "{r}");
    joined(&mut s, &w[0], "end");
    run(&mut s, "sketch.finish", json!({}));
    let (left, middle, right) = (on_bar(10.0, 0.0, 0.0), on_bar(10.0, 5.0, 0.0), on_bar(10.0, 10.0, 3.0));
    let runs = |s: &Session, from: Vec3, when: &str| {
        let all = pieces(s, &w[0]);
        let (start, end) = (all[0][0], all[all.len() - 1][1]);
        assert!(near(start, from) && near(end, right), "{when}: {start:?} to {end:?}");
        assert!(near(joint(s), right), "{when}: {:?}", joint(s));
    };
    runs(&s, left, "as made");
    without(&mut s, &ids[0]);
    runs(&s, middle, "deleted");
    // Finish Sketch may be a step of its own.
    let until = |s: &mut Session, command: &str, curves: usize| {
        for _ in 0..3 {
            if sketch(s, "Flat").curves.len() != curves {
                run(s, command, json!({}));
            }
        }
        assert_eq!(sketch(s, "Flat").curves.len(), curves, "{command}");
    };
    until(&mut s, "edit.undo", 2);
    runs(&s, left, "undone");
    until(&mut s, "edit.redo", 1);
    runs(&s, middle, "redone");
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    again.refresh();
    runs(&again, middle, "opened again");
    // Stored as it is now by an edit of the wrapped sketch, and drawn on from the middle.
    run(&mut again, "sketch.edit", json!({"sketch": "Marks"}));
    run(&mut again, "sketch.finish", json!({}));
    run(&mut again, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut again, "sketch.line", json!({"points": [[0, 0], [5, 0]]}));
    run(&mut again, "sketch.finish", json!({}));
    runs(&again, left, "drawn anew");
}

/// A closed outline is opened by deleting the line it starts with: what is joined to its start stays at
/// that corner, though the lines left are found from another one.
#[test]
fn a_joint_to_a_closed_outline_stays_at_its_corner() {
    let mut s = crate::session();
    bar(&mut s);
    let mut ids = Vec::new();
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [5, 0], [5, 5], [0, 5]], "closed": true}));
        let id = s.active_sketch.unwrap();
        ids = s.doc.sketch(id).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let w = wires(&r);
    joined(&mut s, &w[0], "start");
    run(&mut s, "sketch.finish", json!({}));
    let corner = on_bar(10.0, 0.0, 0.0);
    assert!(near(joint(&s), corner), "{:?}", joint(&s));
    without(&mut s, &ids[0]);
    assert!(near(joint(&s), corner), "{:?}", joint(&s));
    assert!(near(pieces(&s, &w[0])[0][0], corner));
}

/// `doc` without how its wraps run, as a build before that was saved wrote it.
fn without_runs(doc: &solidcraft_doc::Document) -> solidcraft_doc::Document {
    fn strip(v: &mut Value) {
        match v {
            Value::Object(fields) => {
                if fields.get("made").is_some_and(Value::is_array) {
                    fields.remove("runs");
                }
                fields.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut json: Value = serde_json::from_str(&doc.to_json()).unwrap();
    strip(&mut json);
    let doc = solidcraft_doc::Document::from_json(&json.to_string()).unwrap();
    let marks = doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    let link = doc.sketch(marks).unwrap().links[0].source.clone();
    assert!(matches!(link, LinkSource::WrappedOnFace { runs, .. } if runs.is_empty()));
    doc
}

/// A closed outline of a spline and three lines keeps the point it starts at and the way it runs, and what
/// is joined there, when the spline is reversed, when the outline is found from another of its curves, and
/// when the spline is drawn anew. As it was, one saved without how it runs is the same curve too.
#[test]
fn a_joint_to_a_closed_outline_stays_wherever_it_is_found_from() {
    let mut s = crate::session();
    bar(&mut s);
    let spline = json!({"points": [[0, 0], [2, 1], [5, 0]]});
    let mut ids = Vec::new();
    flat(&mut s, |s| {
        run(s, "sketch.spline.fit_point", spline.clone());
        run(s, "sketch.line", json!({"points": [[5, 0], [5, 5], [0, 5], [0, 0]]}));
        let id = s.active_sketch.unwrap();
        ids = s.doc.sketch(id).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    });
    assert_eq!(ids.len(), 4);
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20], "curves": ids}));
    let w = wires(&r);
    assert_eq!(w.len(), 1, "{r}");
    joined(&mut s, &w[0], "start");
    let corners = [(0.0, 0.0), (5.0, 0.0), (5.0, 5.0), (0.0, 5.0)].map(|(x, y)| on_bar(10.0, x, y));
    let same = |s: &Session, when: &str| {
        let all = pieces(s, &w[0]);
        assert!(near(all[0][0], corners[0]) && near(all[all.len() - 1][1], corners[0]), "{when}: {all:?}");
        // The corners in turn: the spline may be several pieces, the lines are one each.
        let last: Vec<Vec3> = all[all.len() - 3..].iter().map(|piece| piece[0]).collect();
        assert!(last.iter().zip(&corners[1..]).all(|(a, b)| near(*a, *b)), "{when}: {all:?}");
        assert!(near(joint(s), corners[0]), "{when}: {:?}", joint(s));
    };
    same(&s, "as made");
    // Found from each of the others.
    for k in 1..4 {
        let mut listed = ids.clone();
        listed.rotate_left(k);
        let p = json!({"source": "Flat", "face": [10, 0, 20], "curves": listed, "link": r["link"]});
        assert_eq!(wires(&run(&mut s, "sketch.wrap_to_face", p)), w);
        same(&s, &format!("found from curve {k}"));
    }
    let p = json!({"source": "Flat", "face": [10, 0, 20], "link": r["link"]});
    run(&mut s, "sketch.wrap_to_face", p);
    run(&mut s, "sketch.finish", json!({}));
    same(&s, "finished");
    let mut old = crate::session_new(without_runs(&s.doc));
    old.refresh();
    same(&old, "saved without how it runs");
    for when in ["reversed", "reversed back", "reversed again"] {
        run(&mut s, "sketch.spline.reverse", json!({"sketch": "Flat", "curve": ids[0]}));
        same(&s, when);
    }
    run(&mut s, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut s, "sketch.delete", json!({"entities": [ids[0]]}));
    run(&mut s, "sketch.spline.fit_point", spline);
    run(&mut s, "sketch.finish", json!({}));
    same(&s, "the spline drawn anew");
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    again.refresh();
    same(&again, "opened again");
}

/// A curve may have the name a text's outline goes by: drawn after the wrap, they are two 3D curves, the
/// design opens again, and with the text gone the curve is still its own.
#[test]
fn a_curve_named_as_a_text_outline_is_a_3d_curve_of_its_own() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 10], [5, 10]]}));
    });
    run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": "Flat"}));
    let text = run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 5}));
    let named = format!("{}_1", text["link"].as_str().unwrap());
    run(&mut s, "sketch.line", json!({"points": [[0, 14], [5, 14]], "ids": [named]}));
    run(&mut s, "sketch.finish", json!({}));
    // An edit of the wrapped sketch stores its 3D curves.
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.point3d", json!({"point": [30, 0, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    let wrapped = |s: &Session| -> Vec<String> {
        let sk = sketch(s, "Marks");
        sk.validate_wires().unwrap();
        sk.wires.iter().filter(|w| w.link.is_some()).map(|w| w.id.clone()).collect()
    };
    let ids = wrapped(&s);
    assert_eq!(ids.len(), 3, "{ids:?}");
    let high = |s: &Session| -> String {
        let at = on_bar(10.0, 0.0, 14.0);
        wrapped(s).into_iter().find(|id| near(pieces(s, id)[0][0], at)).unwrap()
    };
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    again.refresh();
    assert_eq!(wrapped(&again), ids);
    let line = high(&again);
    run(&mut again, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut again, "sketch.delete", json!({"entities": [text["link"]]}));
    run(&mut again, "sketch.finish", json!({}));
    assert_eq!((wrapped(&again).len(), high(&again)), (2, line));
}

/// A wrapped spline reversed in its sketch: the 3D curve runs on the way it did, and what is joined to it stays.
#[test]
fn a_reversed_spline_does_not_turn_its_wrap() {
    let mut s = crate::session();
    bar(&mut s);
    let mut spline = String::new();
    flat(&mut s, |s| {
        run(s, "sketch.spline.fit_point", json!({"points": [[0, 0], [4, 3], [8, 1]]}));
        let id = s.active_sketch.unwrap();
        spline = s.doc.sketch(id).unwrap().curves[0].id.clone();
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    let w = wires(&r);
    joined(&mut s, &w[0], "end");
    run(&mut s, "sketch.finish", json!({}));
    let end = on_bar(10.0, 8.0, 1.0);
    for when in ["as made", "reversed", "reversed back"] {
        if when != "as made" {
            run(&mut s, "sketch.spline.reverse", json!({"sketch": "Flat", "curve": spline}));
        }
        let all = pieces(&s, &w[0]);
        assert!(near(all[0][0], on_bar(10.0, 0.0, 0.0)) && near(all[all.len() - 1][1], end), "{when}");
        assert!(near(joint(&s), end), "{when}: {:?}", joint(&s));
    }
}

/// A rebuild that would give the sketch more 3D curves than it can hold keeps the wrap as it was, and the
/// link says that it is lost.
#[test]
fn a_wrap_that_does_not_fit_the_sketch_is_lost() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [5, 0]]}));
    });
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut doc = (*s.doc).clone();
    let marks = doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    let sk = doc.sketch_mut(marks).unwrap();
    let id = sk.add_drawn_wire_in(&[Vec3::ZERO], solidcraft_sketch::WireSpace::Component).unwrap();
    let point = sk.wires[sk.wire_index(&id).unwrap()].clone();
    for i in sk.wires.len()..solidcraft_sketch::MAX_LINK_ENTITIES {
        sk.wires.push(solidcraft_sketch::Wire { id: format!("fill{i}"), ..point.clone() });
    }
    let mut s = crate::session_new(doc);
    s.refresh();
    let wrap = |s: &Session| {
        let sk = sketch(s, "Marks");
        let link = sk.link(r["link"].as_str().unwrap()).unwrap().clone();
        (link.lost, sk.link_wires(&link.id).len())
    };
    assert_eq!(wrap(&s), (false, 1), "{}", said(&s));
    run(&mut s, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 6], [5, 6]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(wrap(&s), (true, 1), "{}", said(&s));
    assert!(said(&s).contains("wrapped sketch"), "{}", said(&s));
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

/// What the last rebuild says of the sketch `Marks`.
pub(super) fn said(s: &Session) -> String {
    let id = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.warning.clone()).unwrap_or_default()
}

/// What the command says when what `draw` draws is wrapped round the bar, and what it reaches.
fn notes_of(draw: impl FnOnce(&mut Session)) -> (String, f64) {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, draw);
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    (r["notes"].to_string(), r["turns"].as_f64().unwrap())
}

/// Curves that together reach a whole turn or more can lie over each other, and the reply says so:
/// an outline a turn wide, two outlines, and a text. One open line that winds on never does, and
/// nothing is said of it, nor of curves that stay under a turn.
#[test]
fn curves_that_reach_a_whole_turn_are_said_to() {
    let round = std::f64::consts::TAU * 10.0;
    let outline = |s: &mut Session, x: f64, wide: f64| {
        run(s, "sketch.line", json!({"points": [[x, 0], [x + wide, 0], [x + wide, 5], [x, 5]], "closed": true}));
    };
    let (note, turns) = notes_of(|s| outline(s, 0.0, round));
    assert!((turns - 1.0).abs() < 1e-6 && note.contains("reach 1.00 turns"), "{note}");
    let (note, _) = notes_of(|s| {
        outline(s, 0.0, 5.0);
        outline(s, 70.0, 5.0);
    });
    assert!(note.contains("can lie over each other"), "{note}");
    let (note, turns) = notes_of(|s| {
        run(s, "sketch.text", json!({"text": "ROUND AND ROUND", "at": [0, 0], "height": 10}));
    });
    assert!(turns > 1.0 && note.contains("can lie over each other"), "{turns}: {note}");
    let (note, _) = notes_of(|s| {
        outline(s, 0.0, 5.0);
        outline(s, 20.0, 5.0);
    });
    assert_eq!(note, "null");
    let (note, turns) = notes_of(|s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [3.0 * round, 15]]}));
    });
    assert!((turns - 3.0).abs() < 1e-6 && note == "null", "{note}");
}

/// A closed strip that winds up the bar, 3 turns rising 10 a turn and 2 high, never meets itself: it
/// is said to reach 3 turns, not to lie on itself.
#[test]
fn a_strip_that_winds_up_is_not_said_to_overlap() {
    let long = 3.0 * std::f64::consts::TAU * 10.0;
    let (note, turns) = notes_of(|s| {
        run(s, "sketch.line", json!({"points": [[0, -15], [long, 15], [long, 17], [0, -13]], "closed": true}));
    });
    assert!((turns - 3.0).abs() < 1e-6, "{turns}");
    assert!(note.contains("3.00 turns") && note.contains("can lie") && !note.contains("lies on itself"), "{note}");
}

/// The bar made thinner after the wrap: the sketch says that its curves now reach past a turn, and
/// stops when it is thick again.
#[test]
fn a_rebuild_says_when_the_curves_come_to_reach_a_turn() {
    let mut s = crate::session();
    bar(&mut s);
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [5, 0], [5, 5], [0, 5]], "closed": true}));
        run(s, "sketch.line", json!({"points": [[45, 0], [50, 0], [50, 5], [45, 5]], "closed": true}));
    });
    run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(!said(&s).contains("turns round the face"), "{}", said(&s));
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"radius": "6"}}));
    assert!(said(&s).contains("turns round the face"), "{}", said(&s));
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"radius": "10"}}));
    assert!(!said(&s).contains("turns round the face"), "{}", said(&s));
}

/// A curve listed twice is wrapped once, and a refusal names the curve that failed, not the first of
/// its outline.
#[test]
fn a_curve_is_taken_once_and_named_when_it_fails() {
    let mut s = crate::session();
    bar(&mut s);
    run(&mut s, "solid.cone", json!({"radius": 10, "height": 40, "base": [100, 0, 0], "body_name": "Tip"}));
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [4, 0], [4, 5], [0, 100]]}));
    });
    let ids: Vec<String> = sketch(&s, "Flat").curves.iter().map(|c| c.id.clone()).collect();
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20], "curves": [ids[0], ids[0]]}));
    assert_eq!(wires(&r).len(), 1, "{r}");
    assert_eq!(pieces(&s, &wires(&r)[0]).len(), 1, "{r}");
    let e = s.execute("sketch.wrap_to_face", &json!({"source": "Flat", "face": [107, 0, 10]})).unwrap_err().to_string();
    assert!(e.contains(&format!("curve `{}`", ids[2])), "{e}");
}

/// Where a text's words change, every curve of it is a new one: each outline's 3D curve keeps its id
/// by the outline's place in the text.
#[test]
fn a_changed_text_keeps_the_ids_of_its_outlines() {
    let mut s = crate::session();
    bar(&mut s);
    let mut text = Value::Null;
    flat(&mut s, |s| text = run(s, "sketch.text", json!({"text": "LI", "at": [0, 0], "height": 5})));
    let r = run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut s, "sketch.edit_text", json!({"link": text["link"], "text": "TI"}));
    run(&mut s, "sketch.finish", json!({}));
    let now: Vec<String> = sketch(&s, "Marks").wires.iter().map(|w| w.id.clone()).collect();
    assert_eq!(now, wires(&r));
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
        assert!(!ends.is_empty(), "{id} has no exact curve");
        // Each piece starts where the one before ends, at one point.
        for (k, end) in ends.iter().enumerate() {
            let next = ends[(k + 1) % ends.len()];
            assert!(end[1].dist(next[0]) < 1e-12, "{id}, piece {k}");
        }
    }
}

/// The areas of the bar's faces when a 12 x 10 mm rectangle wrapped with its corner on the side `side` (1
/// or -1) of X, at z = 20, has split the bar's side at `pick`.
fn split_areas(side: i32, pick: Value) -> Vec<f64> {
    let mut s = crate::session();
    bar(&mut s);
    flat_on(&mut s, json!({"origin": [0, 0, 20], "x_dir": [0, side, 0], "y_dir": [0, 0, 1]}), |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [12, 0], [12, 10], [0, 10]], "closed": true}));
    });
    run(&mut s, "sketch.wrap_to_face", json!({"source": "Flat", "face": [10, 0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [pick], "body": "B", "sketch": "Marks"}));
    let faces = run(&mut s, "model.faces", json!({"body": "B"}));
    faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect()
}

/// The wrapped outline splits its face: a 12 x 10 mm rectangle, clear of the seam of the bar's side,
/// cuts out 120 mm².
#[test]
fn a_wrapped_rectangle_splits_its_face() {
    let areas = split_areas(-1, json!([0, 10, 20]));
    let side = std::f64::consts::TAU * 10.0 * 40.0;
    assert_eq!(areas.len(), 4, "the side, its patch and the two ends: {areas:?}");
    for want in [120.0, side - 120.0] {
        assert!(areas.iter().any(|a| (a - want).abs() < 2e-3 * want), "{areas:?} without {want}");
    }
}

/// Over the seam, at 0.613 rad round the bar, the patch comes out as two faces: 120 mm² together.
#[test]
fn a_rectangle_over_the_seam_is_split_there_too() {
    let areas = split_areas(1, json!([-10, 0, 20]));
    assert_eq!(areas.len(), 5, "the side, the patch in two and the two ends: {areas:?}");
    let patch: f64 = areas.iter().filter(|a| **a < 100.0).sum();
    assert!((patch - 120.0).abs() < 2e-3 * 120.0, "{areas:?}");
}
