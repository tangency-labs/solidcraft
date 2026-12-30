//! Profile Offset on Extrude (#36512): one sketch makes a part and the pocket it goes into.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::f64::consts::PI;

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind};
use solidcraft_geom::{MeshGeom, Region2Geom as _, Vec3Geom};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn sketch(s: &mut Session, name: &str, draw: impl FnOnce(&mut Session)) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    draw(s);
    run(s, "sketch.finish", json!({}));
}

/// The volume of body `name`, whose solid is checked too.
fn volume(s: &Session, name: &str) -> f64 {
    let st = s.model.state();
    let body = &st.body(name).unwrap_or_else(|| panic!("no body {name}")).body;
    assert!(body.validity().is_empty(), "{name}: {:?}", body.validity());
    solidcraft_kernel::measure(body).unwrap().volume
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-7 * want.abs(), "{what}: {got} for {want}");
}

fn no_trouble(s: &Session) {
    for r in &s.model.results {
        assert!(r.error.is_none() && r.warning.is_none(), "{r:?}");
    }
}

fn warning(s: &Session, feature: &str) -> Option<String> {
    let id = s.doc.find_feature(feature)?.id;
    s.model.result(id).and_then(|r| r.warning.clone())
}

/// The names of `body`'s faces: what a later pick finds them by.
fn faces(s: &Session, body: &str) -> BTreeSet<String> {
    let st = s.model.state();
    let names = solidcraft_doc::naming::face_names(st.body(body).unwrap());
    assert!(names.iter().all(|n| !n.is_empty()), "{names:?}");
    names.iter().cloned().collect()
}

/// The least distance between the bodies `a` and `b`.
fn gap(s: &mut Session, a: &str, b: &str) -> f64 {
    let r = run(s, "inspect.clearance", json!({"bodies": [a], "against": [b], "nearest": 1}));
    r["nearest"][a][0]["distance_mm"].as_f64().unwrap_or_else(|| panic!("{r}"))
}

/// The area of the polygon `points` (counter-clockwise) and of it with every side moved out by
/// `d` and its corners mitred: a side of length L sweeps L d, and a corner that turns by t adds
/// d^2 tan(t/2), or takes it where it turns back.
fn moved_area(points: &[[f64; 2]], d: f64) -> f64 {
    let n = points.len();
    let mut area = 0.0;
    for i in 0..n {
        let ([ax, ay], [bx, by], [cx, cy]) = (points[i], points[(i + 1) % n], points[(i + 2) % n]);
        let (u, v) = ([bx - ax, by - ay], [cx - bx, cy - by]);
        let length = u[0].det_hypot(u[1]);
        let turn = (u[0] * v[1] - u[1] * v[0]).det_atan2(u[0] * v[0] + u[1] * v[1]);
        area += (ax * by - bx * ay) / 2.0 + length * d + d * d * (turn / 2.0).det_tan();
    }
    area
}

/// The issue's example with the clearance given on the diameter. A Ø10 circle makes the pin and,
/// with a Profile Offset of `fitGap / 2`, a Ø10.4 hole in a block, its depth and the sketch as
/// they were. A Ø12 circle makes the pin Ø12 and the hole Ø12.4, and another `fitGap` moves the
/// hole alone. Undo, redo and a saved copy give the same bodies.
#[test]
fn one_circle_makes_a_pin_and_the_hole_it_fits() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "size", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "fitGap", "expression": "0.4 mm"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [-15, -15, 0], "body_name": "Block"}));
    sketch(&mut s, "Circle", |s| {
        let c = run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        let id = c["created"]["curves"][0].clone();
        run(s, "sketch.dimension", json!({"entities": [id], "value": "size"}));
    });
    let drawn = s.doc.find_feature("Circle").unwrap().kind.clone();
    run(&mut s, "solid.extrude", json!({"sketch": "Circle", "distance": 12, "operation": "new", "name": "Pin", "body_name": "Pin"}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Circle", "distance": 12, "operation": "cut", "targets": ["Block"], "profile_offset": "fitGap / 2", "name": "Hole"}),
    );
    let check = |s: &mut Session, pin: f64, hole: f64| {
        close(volume(s, "Pin"), PI * pin * pin / 4.0 * 12.0, "pin");
        close(volume(s, "Block"), 18_000.0 - PI * hole * hole / 4.0 * 12.0, "block");
        no_trouble(s);
    };
    check(&mut s, 10.0, 10.4);
    assert_eq!(s.doc.find_feature("Circle").unwrap().kind, drawn, "the sketch is as it was drawn");
    run(&mut s, "parameters.change", json!({"name": "size", "expression": "12 mm"}));
    check(&mut s, 12.0, 12.4);
    run(&mut s, "parameters.change", json!({"name": "fitGap", "expression": "0.1 mm"}));
    check(&mut s, 12.0, 12.1);
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, 12.0, 12.4);
    run(&mut s, "edit.redo", json!({}));
    check(&mut s, 12.0, 12.1);
    check(&mut Session::new(Document::from_json(&s.doc.to_json()).unwrap()), 12.0, 12.1);
}

/// New Body, Join, Cut and Intersect each take their own offset, outward and into the material,
/// over a plate with a hole: the outline 40 x 30 moves out by d and the Ø10 hole in by d, so the
/// area is (40 + 2d)(30 + 2d) - pi (5 - d)^2. Both ways from the sketch the depth stays the total.
/// The cut starts in the middle of the block and ends inside it, so it says that it leaves a closed
/// cavity, of the moved profile's volume; nothing else is noted.
#[test]
fn every_operation_moves_the_outline_out_and_its_hole_in() {
    for (d, direction) in [(0.5, "positive"), (-0.75, "symmetric"), (2.0, "negative")] {
        let area = (40.0 + 2.0 * d) * (30.0 + 2.0 * d) - PI * (5.0 - d) * (5.0 - d);
        for operation in ["new", "join", "cut", "intersect"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 60, "width": 50, "height": 20, "corner": [-30, -25, -10], "body_name": "Block"}));
            sketch(&mut s, "Plate", |s| {
                run(s, "sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [20, 15]}));
                run(s, "sketch.circle.center", json!({"center": [6, 3], "radius": 5}));
            });
            let distance = if operation == "join" { 24.0 } else { 8.0 };
            let mut p = json!({"sketch": "Plate", "profiles": [{"point": [-15, -10]}], "distance": distance, "direction": direction,
                "operation": operation, "profile_offset": d, "name": "Moved", "body_name": "Made"});
            if operation != "new" {
                p["targets"] = json!(["Block"]);
            }
            run(&mut s, "solid.extrude", p);
            let block = 60.0 * 50.0 * 20.0;
            let what = format!("{operation} {d} {direction}");
            match operation {
                "new" => close(volume(&s, "Made"), area * 8.0, &what),
                "cut" => close(volume(&s, "Block"), block - area * 8.0, &what),
                "intersect" => close(volume(&s, "Block"), area * 8.0, &what),
                // Symmetric, 24 in all stands 2 out of the block either side; one way, 14 on one.
                _ => close(volume(&s, "Block"), block + area * if direction == "symmetric" { 4.0 } else { 14.0 }, &what),
            }
            if operation == "cut" {
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}");
                let said = warning(&s, "Moved").unwrap_or_default();
                let sealed = said.strip_prefix("the cut leaves a closed cavity inside `Block` that opens on no face, taking ");
                let taken = sealed.and_then(|r| r.split(' ').next()).and_then(|v| v.parse::<f64>().ok());
                assert!(taken.is_some_and(|v| (v - area * 8.0).abs() < 0.006), "{what}: {said:?} for {}", area * 8.0);
            } else {
                no_trouble(&s);
            }
        }
    }
}

/// A dovetail (sharp and reflex corners) moved both ways has the mitred polygon's area to the
/// last digits, straight, drafted from the moved profile, and up to the next body.
#[test]
fn a_dovetail_keeps_its_sharp_corners() {
    let rail = [[0.0, 0.0], [60.0, 0.0], [60.0, 8.0], [42.0, 8.0], [48.0, 20.0], [12.0, 20.0], [18.0, 8.0], [0.0, 8.0]];
    for d in [0.15, 0.4, -0.15, -1.0] {
        let mut s = Session::default();
        sketch(&mut s, "Rail", |s| {
            run(s, "sketch.line", json!({"points": rail, "closed": true}));
        });
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 5, "corner": [-20, -20, 25], "body_name": "Stop"}));
        run(&mut s, "solid.extrude", json!({"sketch": "Rail", "to_next": true, "operation": "new", "profile_offset": d, "body_name": "ToNext"}));
        close(volume(&s, "ToNext"), moved_area(&rail, d) * 25.0, &format!("to next {d}"));
        run(&mut s, "solid.extrude", json!({"sketch": "Rail", "distance": 10, "operation": "new", "profile_offset": d, "body_name": "Straight"}));
        close(volume(&s, "Straight"), moved_area(&rail, d) * 10.0, &format!("straight {d}"));
        // A taper moves the sides on by h tan a, so the section at h is the drawn one moved by
        // d + h tan a, and the volume its integral: exact by Simpson's rule, a quadratic in h.
        let t = 3.0_f64.to_radians().det_tan();
        let at = |h: f64| moved_area(&rail, d + h * t);
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Rail", "distance": 10, "taper": "3 deg", "operation": "new", "profile_offset": d, "body_name": "Drafted"}),
        );
        close(volume(&s, "Drafted"), (at(0.0) + 4.0 * at(5.0) + at(10.0)) * 10.0 / 6.0, &format!("drafted {d}"));
        no_trouble(&s);
        assert_eq!(faces(&s, "Straight").len(), 10, "eight walls and two caps");
    }
}

/// What people print: a shaft with a flat and a key slot, a free-form cam and a hexagon with a
/// slot in it, each extruded from its sketch and from the same sketch moved out by 0.2 as a hub.
/// The two stand exactly 0.2 apart at their nearest, and never touch.
#[test]
fn a_moved_profile_stands_the_offset_away_all_round() {
    let shapes: [(&str, &dyn Fn(&mut Session), [f64; 2]); 3] = [
        (
            "keyed shaft",
            &|s| {
                run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 8}));
                run(s, "sketch.rectangle.two_point", json!({"p0": [-2, 5], "p1": [2, 12]}));
                run(s, "sketch.line", json!({"points": [[-12, -6], [12, -6]]}));
            },
            [0.0, 0.0],
        ),
        (
            "cam",
            &|s| {
                run(
                    s,
                    "sketch.spline.fit_point",
                    json!({"points": [[-9, 0], [-4, 7], [3, 5], [10, 6], [9, -3], [0, -4], [-6, -7]], "periodic": true}),
                );
            },
            [0.0, 0.0],
        ),
        (
            "slotted hexagon",
            &|s| {
                run(s, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 12, "sides": 6}));
                run(s, "sketch.slot.center_to_center", json!({"p0": [-3, 0], "p1": [3, 0], "width": 4}));
            },
            [0.0, 7.0],
        ),
    ];
    for (name, draw, inside) in shapes {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 10, "corner": [-30, -30, 0], "body_name": "Hub"}));
        sketch(&mut s, "Shape", draw);
        let pick = json!([{"point": inside}]);
        let part = json!({"sketch": "Shape", "profiles": pick, "from": [0, 0, -5], "distance": 20, "operation": "new", "body_name": "Part"});
        run(&mut s, "solid.extrude", part);
        let cut = json!({"sketch": "Shape", "profiles": pick, "from": [0, 0, -5], "distance": 20, "operation": "cut", "targets": ["Hub"], "profile_offset": 0.2});
        run(&mut s, "solid.extrude", cut);
        no_trouble(&s);
        assert!(volume(&s, "Part") > 0.0);
        // The free-form walls follow the offset within the thin wall's 0.0001 mm.
        let gap = gap(&mut s, "Part", "Hub");
        assert!((gap - 0.2).abs() < 2e-4, "{name}: {gap} mm apart");
    }
}

/// The sides of a moved profile are named by the curves they were drawn as: with an offset added,
/// changed or taken away the body's faces keep their names, whether a line, an arc or a spline
/// made them, extruded one way, both ways with a taper, or up to the next body. So a round, a
/// hole and a sketch made on the body stay on it through the edit.
///
/// Growing opens the corner where the arc meets the spline, at (20, 22). A spline can't run on past
/// its end, so two short straight pieces close it, as a thin wall outside this outline has them.
/// They are nobody's side and have a number for a name, as there: with a side's name they would be
/// a second face of it, and a pick on that side would find two. A taper closes each corner of the
/// drawn profile so too, and cuts the spline's side in pieces (`#...`). Only at a corner may a face
/// be without a side's name.
#[test]
fn what_is_built_on_the_walls_follows_a_changed_offset() {
    let outline = |s: &mut Session| {
        run(s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 12]]}));
        run(s, "sketch.arc.three_point", json!({"start": [30, 12], "through": [27, 19], "end": [20, 22]}));
        run(s, "sketch.spline.fit_point", json!({"points": [[20, 22], [12, 19], [6, 23], [0, 18]]}));
        run(s, "sketch.line", json!({"points": [[0, 18], [0, 0]]}));
        run(s, "sketch.circle.center", json!({"center": [10, 9], "radius": 3}));
    };
    // The names of the sides and caps, whole whatever pieces they are in, and how many faces close
    // the corners: those named by a number, each at one of the outline's.
    let sides = |s: &mut Session, d: f64| -> (BTreeSet<String>, usize) {
        let faces = run(s, "model.faces", json!({"body": "Made"}));
        let (mut named, mut closing) = (BTreeSet::new(), 0);
        for f in faces["faces"].as_array().unwrap() {
            let name = f["name"].as_str().unwrap();
            if name.contains(":face:") {
                let (x, y) = (f["centroid"][0].as_f64().unwrap(), f["centroid"][1].as_f64().unwrap());
                let corners = [[0.0, 0.0], [30.0, 0.0], [30.0, 12.0], [20.0, 22.0], [0.0, 18.0]];
                let off = corners.iter().map(|[cx, cy]| (x - cx).det_hypot(y - cy)).fold(f64::INFINITY, f64::min);
                assert!(off < 0.7 + d.abs(), "{name} at ({x}, {y}) is {off} mm from any corner");
                closing += 1;
            } else {
                named.insert(name.split('#').next().unwrap().to_string());
            }
        }
        (named, closing)
    };
    // Each with the height of its top and how far its sides lean out up there.
    let lean = |top: f64, deg: f64| top * deg.to_radians().det_tan();
    for (extent, top, out) in [
        (json!({"distance": 10}), 10.0, 0.0),
        (json!({"distance": 10, "distance2": 6, "taper": "2 deg", "taper2": "1 deg"}), 10.0, lean(10.0, 2.0)),
        (json!({"distance": 10, "direction": "symmetric", "taper": "1 deg"}), 5.0, lean(5.0, 1.0)),
        (json!({"to_next": true}), 14.0, 0.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 5, "corner": [-20, -20, 14], "body_name": "Stop"}));
        sketch(&mut s, "Outline", outline);
        let mut p = json!({"sketch": "Outline", "profiles": [{"point": [25, 5]}], "operation": "new", "name": "Body", "body_name": "Made"});
        p.as_object_mut().unwrap().extend(extent.as_object().unwrap().clone());
        run(&mut s, "solid.extrude", p.clone());
        let (drawn, _) = sides(&mut s, 0.0);
        assert!(["a1", "c1", "l1", "l2", "l3", "s1"].iter().all(|c| drawn.contains(&format!("F3:side:{c}"))), "{drawn:?}");
        run(&mut s, "solid.fillet", json!({"edges": [[15, -out, top]], "radius": 1, "name": "Round"}));
        let hole = json!({"position": [30.0 + out / 2.0, 6, top / 2.0], "diameter": 2, "depth": 4, "targets": ["Made"], "name": "Drilled"});
        run(&mut s, "solid.hole", hole);
        // A taper over a spline notes that its corners are not mitred: nothing else is noted.
        let built = |s: &Session| {
            for r in &s.model.results {
                assert!(r.error.is_none() && r.warning.as_ref().is_none_or(|w| w.contains("use the tangent rule")), "{extent}: {r:?}");
            }
        };
        built(&s);
        let plain = volume(&s, "Made");
        for d in [json!(0.3), json!(-0.4), json!("0 mm")] {
            p["profile_offset"] = d.clone();
            run(&mut s, "timeline.redefine", json!({"feature": "Body", "command": "solid.extrude", "params": p}));
            built(&s);
            let v = volume(&s, "Made");
            match d.as_f64() {
                Some(d) => assert!((v - plain) * d > 0.0, "{extent} {d}: {v} for {plain} as drawn"),
                None => close(v, plain, "an offset of 0"),
            }
            let mut bare = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
            run(&mut bare, "timeline.delete", json!({"features": ["Drilled", "Round"]}));
            let (sides, closing) = sides(&mut bare, d.as_f64().unwrap_or(0.0));
            assert_eq!(sides, drawn, "{extent} {d}");
            if extent.get("taper").is_none() {
                assert_eq!(closing, if d.as_f64().is_some_and(|d| d > 0.0) { 2 } else { 0 }, "{extent} {d}: faces that close a corner");
            }
        }
    }
}

/// A wedge whose tip is too sharp for a mitre (9.5 degrees): moved out, the tip is cut off by a line that
/// was never drawn. The caps are the same caps: a sketch on the top one and the pin made from it stay
/// where they are when the offset is added, changed and taken away.
#[test]
fn a_sketch_on_the_cap_of_a_wedge_stays_when_its_tip_is_cut_off() {
    let mut s = Session::default();
    sketch(&mut s, "Wedge", |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 10]], "closed": true}));
    });
    let mut p = json!({"sketch": "Wedge", "distance": 5, "operation": "new", "name": "Body", "body_name": "Made"});
    run(&mut s, "solid.extrude", p.clone());
    let plain = volume(&s, "Made");
    run(&mut s, "sketch.create", json!({"plane": {"face": [50, 3, 5]}, "name": "OnTop"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnTop", "distance": 4, "operation": "new", "body_name": "Pin"}));
    let pin = |s: &Session| s.model.state().body("Pin").unwrap().mesh().bounds();
    let before = pin(&s);
    assert!((before.min.z - 5.0).abs() < 1e-9 && (before.max.z - 9.0).abs() < 1e-9, "{before:?}");
    for (d, sides) in [(0.3, 4), (1.0, 4), (-0.5, 3), (0.0, 3)] {
        p["profile_offset"] = json!(d);
        run(&mut s, "timeline.redefine", json!({"feature": "Body", "command": "solid.extrude", "params": p}));
        no_trouble(&s);
        assert_eq!(faces(&s, "Made").len(), sides + 2, "{d}: its sides and two caps");
        let now = pin(&s);
        assert!(now.min.dist(before.min) < 1e-9 && now.max.dist(before.max) < 1e-9, "{d}: {now:?} for {before:?}");
        let made = volume(&s, "Made");
        assert!(if d == 0.0 { (made - plain).abs() < 1e-7 * plain } else { (made - plain) * d > 0.0 }, "{d}: {made} for {plain}");
    }
}

/// Lettering cut 0.15 mm wider all round, the letters with islands included: every letter still
/// cuts, and the pocket grows by about the outline's length times the offset.
#[test]
fn lettering_is_cut_with_clearance() {
    let cut = |d: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 120, "width": 40, "height": 5, "corner": [-10, -10, -5], "body_name": "Plate"}));
        sketch(&mut s, "Words", |s| {
            run(s, "sketch.text", json!({"text": "B8 & a", "at": [0, 0], "height": 14}));
        });
        run(&mut s, "solid.extrude", json!({"sketch": "Words", "distance": -2, "operation": "cut", "targets": ["Plate"], "profile_offset": d}));
        no_trouble(&s);
        120.0 * 40.0 * 5.0 - volume(&s, "Plate")
    };
    let (thin, drawn, wide) = (cut(-0.15), cut(0.0), cut(0.15));
    let (less, more) = (drawn - thin, wide - drawn);
    assert!(less > 0.0 && more > 0.0, "{thin} < {drawn} < {wide}");
    // Straight and curved sides alike sweep their own length, but for the corners.
    assert!((less - more).abs() < 0.1 * more, "{less} in, {more} out");
}

/// Two profiles that grow into each other are one body, and a hole that closes is filled with a
/// note; an offset of 0, given or not, builds and saves what the extrude did before.
#[test]
fn profiles_that_meet_join_and_a_closed_hole_is_noted() {
    let mut s = Session::default();
    sketch(&mut s, "Pads", |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [11, 0], "p1": [21, 10]}));
        run(s, "sketch.circle.center", json!({"center": [5, 5], "radius": 0.5}));
    });
    let p = json!({"sketch": "Pads", "profiles": [{"point": [1, 1]}, {"point": [12, 1]}], "distance": 4, "operation": "new", "name": "Pads1", "body_name": "Pad"});
    let with = |d: Value| {
        let mut p = p.clone();
        p["profile_offset"] = d;
        p
    };
    let mut plain = s.scratch();
    run(&mut plain, "solid.extrude", p.clone());
    assert!(!plain.doc.to_json().contains("profile_offset"), "an extrude without one saves none");
    let bodies = plain.model.state().bodies.len();
    assert_eq!(bodies, 2, "two pads");
    run(&mut s, "solid.extrude", with(json!(1.0)));
    assert_eq!(s.model.state().bodies.len(), 1, "one pad");
    close(volume(&s, "Pad"), 23.0 * 12.0 * 4.0, "one pad");
    let note = warning(&s, "Pads1").unwrap_or_default();
    assert!(note.contains("the profile offset of 1 mm closes a hole of the profile"), "{note}");
    let mut zero = plain.scratch();
    run(&mut zero, "timeline.redefine", json!({"feature": "Pads1", "command": "solid.extrude", "params": with(json!("0 mm"))}));
    let sizes = |s: &Session| s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect::<Vec<_>>();
    assert_eq!(sizes(&zero), sizes(&plain));
    assert!(!zero.doc.to_json().contains("profile_offset"), "a plain 0 saves none either");
    // A formula that comes to 0 is kept: its parameter can change.
    run(&mut zero, "parameters.add", json!({"name": "play", "expression": "0 mm"}));
    run(&mut zero, "timeline.redefine", json!({"feature": "Pads1", "command": "solid.extrude", "params": with(json!("play / 2"))}));
    assert_eq!(sizes(&zero), sizes(&plain));
    run(&mut zero, "parameters.change", json!({"name": "play", "expression": "2 mm"}));
    assert_eq!(sizes(&zero), sizes(&s));
}

/// A cut through folded sheet metal with a Profile Offset: the slot's four walls are named by the
/// lines they were drawn as, so what is built on them stays, and the letters are still text in the
/// flat pattern, whether the offset is a number or a formula that comes to 0, cut through all or to
/// a depth. The names are compared without the letters, whose walls have none of their own.
#[test]
fn a_cut_through_sheet_keeps_its_names_and_its_letters() {
    let cut = |offset: Option<&Value>, reach: &Value, text: bool| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "none", "expression": "0 mm"}));
        sketch(&mut s, "Base", |s| {
            run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        });
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        let top = s.model.state().bodies[0].mesh().bounds().max.z;
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, top]], "height": 20}));
        sketch(&mut s, "Marks", |s| {
            run(s, "sketch.rectangle.two_point", json!({"p0": [70, 40], "p1": [90, 45]}));
            if text {
                run(s, "sketch.text", json!({"text": "AB", "at": [20, 28], "height": 10}));
            }
        });
        let mut p = json!({"sketch": "Marks", "operation": "cut", "name": "Marked"});
        p.as_object_mut().unwrap().extend(reach.as_object().unwrap().clone());
        if let Some(offset) = offset {
            p["profile_offset"] = offset.clone();
        }
        run(&mut s, "solid.extrude", p);
        no_trouble(&s);
        let flat = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
        let file = solidcraft_io::read_dxf_file(&flat).unwrap();
        let on = |layer: &str| file.entities().iter().filter(|e| file.layer(e.layer()).unwrap().name() == layer).count();
        let body = s.model.state().bodies[0].name.clone();
        ((on("TEXT"), on("CUT")), faces(&s, &body), volume(&s, &body))
    };
    for reach in [json!({"through_all": true, "direction": "symmetric"}), json!({"distance": 30, "direction": "symmetric"})] {
        let ((_, slot), names, drawn) = cut(None, &reach, false);
        assert_eq!(slot, 4, "the slot is on CUT");
        for (offset, less) in [(json!("none"), 0.0), (json!(0.1), 1.0), (json!(-0.1), -1.0)] {
            let what = format!("{reach} {offset}");
            let (_, named, volume) = cut(Some(&offset), &reach, false);
            assert_eq!(named, names, "{what}");
            assert!(if less == 0.0 { (volume - drawn).abs() < 1e-6 } else { (drawn - volume) * less > 1.0 }, "{what}: {volume} for {drawn}");
            let ((letters, slot), ..) = cut(Some(&offset), &reach, true);
            assert!(letters > 10 && slot == 4, "{what}: {letters} on TEXT, {slot} on CUT");
        }
    }
}

/// A slot cut across a bend in the unfolded sheet with a Profile Offset: refolded, its walls keep
/// the names of the lines they were drawn as, whatever the offset, and a pad drawn on the wall that
/// ends the slot in the flange stands on it as the offset changes.
///
/// Both ends of the slot move by the offset d, so per mm of its width it takes 2 d more of the
/// 2.5 mm sheet than the slot as drawn, whose 20 mm become 20 + 2 d; the wall in the flange, which
/// stands up, rises by d.
#[test]
fn a_slot_across_a_bend_keeps_its_names_and_what_stands_on_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "0 mm"}));
    sketch(&mut s, "Base", |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    });
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    let sheet = s.model.state().bodies[0].name.clone();
    let whole = volume(&s, &sheet);
    run(&mut s, "sheet.unfold", json!({}));
    sketch(&mut s, "Slot", |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [40, -8], "p1": [60, 10]}));
    });
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Slot", "through_all": true, "direction": "symmetric", "operation": "cut", "profile_offset": "gap", "name": "Cut"}),
    );
    run(&mut s, "sheet.refold", json!({}));
    let cut = s.doc.find_feature("Cut").unwrap().id;
    let names = faces(&s, &sheet);
    for line in ["l1", "l2", "l3", "l4"] {
        assert!(names.iter().any(|n| n.starts_with(&format!("F{cut}:side:{line}"))), "{line}: {names:?}");
    }
    let taken = (whole - volume(&s, &sheet)) / 20.0;
    // The wall the line at y = -8 leaves in the flange, 12.345 mm up, looking down.
    let wall = Vec3::new(50.0, 1.25, 12.345_133);
    run(&mut s, "sketch.create", json!({"plane": {"face": [wall.x, wall.y, wall.z]}, "name": "On the wall"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [45, 0.5], "p1": [55, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "On the wall", "distance": 3, "operation": "new", "body_name": "Pad"}));
    let top = |s: &Session| s.model.state().body("Pad").unwrap().mesh().bounds().max.z;
    assert!((top(&s) - wall.z).abs() < 1e-5, "{}", top(&s));
    let start = top(&s);
    for d in [0.5, 1.5, -0.75, 0.0] {
        run(&mut s, "parameters.change", json!({"name": "gap", "expression": format!("{d} mm")}));
        no_trouble(&s);
        assert_eq!(faces(&s, &sheet), names, "{d}");
        close(whole - volume(&s, &sheet), (20.0 + 2.0 * d) * (taken + 2.0 * d * 2.5), "the slot");
        assert!((top(&s) - start - d).abs() < 1e-6, "{d}: {} for {start}", top(&s));
        close(volume(&s, "Pad"), 10.0 * 1.5 * 3.0, "the pad");
    }
}

/// `operation: "auto"` looks from the moved profile. A pad with a thin tail has its middle over the
/// tail; moved in by 0.6 the tail is gone and the middle is over the block, as it is for a pad drawn
/// that size. A point picked in the pad stays the point, one picked in the tail that is gone does not.
#[test]
fn auto_looks_from_the_moved_profile() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 8, "width": 10, "height": 5, "corner": [0, 0, -5]}));
    sketch(&mut s, "Pad", |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 4.5], [40, 4.5], [40, 5.5], [10, 5.5], [10, 10], [0, 10]], "closed": true}));
    });
    sketch(&mut s, "Small", |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [0.6, 0.6], "p1": [9.4, 9.4]}));
    });
    let auto = |p: Value| {
        let mut all = json!({"sketch": "Pad", "distance": -3});
        all.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
        crate::auto_operation(&s, &all).unwrap()
    };
    assert_eq!(auto(json!({"sketch": "Small"})), Some("cut"));
    assert_eq!(auto(json!({})), Some("join"), "the middle of the drawn pad is beside the block");
    assert_eq!(auto(json!({"profile_offset": -0.6})), Some("cut"));
    assert_eq!(auto(json!({"profile_offset": 0.1})), Some("join"));
    for (at, drawn, moved) in [([2.0, 2.0], "cut", "cut"), ([9.0, 9.0], "join", "join"), ([30.0, 5.0], "join", "cut")] {
        assert_eq!(auto(json!({"profiles": [{"point": at}]})), Some(drawn), "{at:?}");
        assert_eq!(auto(json!({"profiles": [{"point": at}], "profile_offset": -0.6})), Some(moved), "{at:?}");
    }
}

/// #36952 review: `operation: "auto"` moves the profiles picked as the feature does, joined where
/// they touch. A strip 1 mm wide beside a plate 20 mm wide is one 21 mm profile: moved in by 0.6 it
/// is 19.8 mm wide with its middle over the block. Moved alone the strip was gone, and the look was
/// taken where it had been, beside the block.
#[test]
fn auto_moves_profiles_that_touch_as_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 19, "width": 10, "height": 5, "corner": [2, 0, -5]}));
    sketch(&mut s, "Pad", |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1, 10]}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [1, 0], "p1": [21, 10]}));
    });
    let strip = s.model.state().sketch(s.doc.features.last().unwrap().id).unwrap().profiles.iter().position(|p| p.region.area() < 11.0).unwrap();
    let auto = |profiles: Value, offset: f64| {
        crate::auto_operation(&s, &json!({"sketch": "Pad", "distance": -3, "profiles": profiles, "profile_offset": offset})).unwrap()
    };
    assert_eq!(auto(json!([strip]), 0.0), Some("join"), "the strip alone is beside the block");
    assert_eq!(auto(json!([strip, 1 - strip]), 0.0), Some("join"), "the first profile's middle, as before");
    assert_eq!(auto(json!([strip, 1 - strip]), -0.6), Some("cut"));
}

/// What cannot be built is refused in words that say what to do, and leaves the design alone:
/// an offset that takes the whole profile (with the most it can shrink by), one for a thin wall
/// or a surface, and one that is no length.
#[test]
fn an_offset_that_cannot_be_built_is_refused() {
    let mut s = Session::default();
    sketch(&mut s, "Slot", |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 6]}));
    });
    let before = s.doc.to_json();
    let mut refused = |cmd: &str, p: Value, want: &str| {
        let e = s.execute(cmd, &p).expect_err(want).to_string();
        assert!(e.contains(want), "{cmd} {p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{cmd} {p}");
    };
    let p = |d: Value| json!({"sketch": "Slot", "distance": 5, "operation": "new", "profile_offset": d});
    refused("solid.extrude", p(json!(-3.5)), "leaves nothing of the profile");
    refused("solid.extrude", p(json!(-3.5)), "it can shrink by up to 2.99");
    refused("solid.extrude", p(json!("30 deg")), "profile_offset");
    refused("solid.extrude", p(json!(true)), "`profile_offset` must be a number or an expression");
    refused(
        "solid.extrude",
        json!({"sketch": "Slot", "distance": 5, "thin": true, "thickness": 1, "profile_offset": 0.2}),
        "a thin wall takes `thickness`",
    );
    refused("surface.extrude", json!({"sketch": "Slot", "distance": 5, "profile_offset": 0.2}), "not supported yet: `profile_offset`");
    run(&mut s, "solid.extrude", p(json!(-2.9)));
    let slim = s.model.state().bodies.last().unwrap().mesh().bounds();
    assert!((slim.max - slim.min - Vec3::new(24.2, 0.2, 5.0)).len() < 1e-6, "{slim:?}");
}

/// #36952 review: an edit holds a Profile Offset to the rules of the commands that make one. A
/// plain 0 is not saved, on a thin wall least of all, whose saved input names are kept by their
/// order; a formula that comes to 0 is. A thin wall and a surface extrude refuse an offset, and an
/// extrude that has one refuses to become thin, each leaving the design as it was.
#[test]
fn an_edit_keeps_the_rules_of_a_profile_offset() {
    let mut s = Session::default();
    sketch(&mut s, "Slot", |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 6]}));
    });
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 5, "operation": "new", "thin": true, "thickness": 1, "name": "Wall"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 5, "operation": "new", "profile_offset": 0.2, "name": "Block"}));
    run(&mut s, "surface.extrude", json!({"sketch": "Slot", "distance": 5, "name": "Skin"}));
    let saved = |s: &Session, name: &str| match &s.doc.features.iter().find(|f| f.name == name).unwrap().kind {
        FeatureKind::Extrude { extent, .. } | FeatureKind::SurfaceExtrude { extent, .. } => extent.profile_offset.as_ref().map(ToString::to_string),
        kind => panic!("{name} is no extrude: {kind:?}"),
    };
    let before = s.doc.to_json();
    for (name, want) in [("Wall", "a thin wall takes `thickness`"), ("Skin", "not supported yet: `profile_offset`")] {
        run(&mut s, "timeline.edit", json!({"feature": name, "set": {"extent.profile_offset": "0 mm"}}));
        assert_eq!(saved(&s, name), None, "{name}");
        assert_eq!(s.doc.to_json(), before, "{name}: nothing changed");
        let p = json!({"feature": name, "set": {"extent.profile_offset": "0.2 mm"}});
        let e = s.execute("timeline.edit", &p).expect_err(want).to_string();
        assert!(e.contains(want), "{name}: {e}");
        assert_eq!(s.doc.to_json(), before, "{name}: refused");
    }
    let wall = s.doc.features.iter().find(|f| f.name == "Wall").unwrap();
    let FeatureKind::Extrude { thin, .. } = &wall.kind else { panic!("{:?}", wall.kind) };
    let thin = json!({"feature": "Block", "set": {"thin": thin}});
    let e = s.execute("timeline.edit", &thin).expect_err("a thin wall with an offset").to_string();
    assert!(e.contains("a thin wall takes `thickness`"), "{e}");
    assert_eq!(s.doc.to_json(), before);

    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"extent.profile_offset": "1 mm - 1 mm"}}));
    assert_eq!(saved(&s, "Block").as_deref(), Some("1 mm - 1 mm"), "a formula stays");
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"extent.profile_offset": "0 mm"}}));
    assert_eq!(saved(&s, "Block"), None);
}
