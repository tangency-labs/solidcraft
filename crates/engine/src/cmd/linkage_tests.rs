//! #44939: a linkage laid out from sketch points, driven, and fitted with a real part. The layout
//! is a parallelogram: ground pins at (0, 0) and (60, 0), both arms 20, the link between their
//! free pins 60, all mm. Its coupler only shifts, so with the arms at θ from the vertical every
//! point of it moves by (−20 sin θ, 20 cos θ − 20) and the midpoint, (30, 20) at first, is at
//! (30 − 20 sin θ, 20 cos θ).

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refused(s: &mut Session, id: &str, p: &Value) -> String {
    let before = s.doc.clone();
    let steps = s.undo.len();
    let e = match s.execute(id, p) {
        Ok(v) => panic!("{id} {p} was not refused: {v}"),
        Err(e) => e.to_string(),
    };
    assert!(s.doc == before && s.undo.len() == steps, "{id} left a change behind: {e}");
    e
}

/// The sketch of the parallelogram: `l1` and `l3` the arms, `l2` the coupler, `p` its midpoint.
fn sketched() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Scheme"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20], [60, 20], [60, 0]], "infer": false}));
    let p = run(&mut s, "sketch.point", json!({"point": [30, 20]}));
    assert_eq!(p["point"], "p1", "{p}");
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn layout_params() -> Value {
    json!({
        "sketch": "Scheme", "ground": ["l1.start", "l3.end"],
        "links": [
            {"name": "Arm A", "points": ["l1.start", "l1.end"]},
            {"name": "Coupler", "points": ["l2.start", "l2.end", "p1"]},
            {"name": "Arm B", "points": ["l3.start", "l3.end"]},
        ],
        "pins": [{"point": "l1.start", "name": "O1"}, {"point": "l1.end", "name": "J1"}, {"point": "l2.end", "name": "J2"}, {"point": "l3.end", "name": "O2"}],
    })
}

fn laid_out() -> Session {
    let mut s = sketched();
    run(&mut s, "linkage.layout", layout_params());
    s
}

fn midpoint(degrees: f64) -> Vec3 {
    let t = degrees.to_radians();
    Vec3::new(30.0 - 20.0 * t.det_sin(), 20.0 * t.det_cos(), 0.0)
}

fn points(v: &Value) -> Vec<Vec3> {
    let xyz = |p: &Value| [0, 1, 2].map(|k| p[k].as_f64().unwrap_or(f64::NAN));
    v.as_array().into_iter().flatten().map(xyz).map(|[x, y, z]| Vec3::new(x, y, z)).collect()
}

#[track_caller]
fn assert_path(got: &Value, want: &[Vec3], within: f64) {
    let got = points(got);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.dist(*w) <= within, "{g:?} is not {w:?}");
    }
}

/// The coupler's midpoint at 0, 30 and 60 degrees of the first arm.
fn trace(s: &mut Session, on: &str) -> Value {
    let p = json!({"joint": "O1", "from": 0, "to": 60, "samples": 3, "occurrence": on, "point": [30, 20, 0]});
    run(s, "motion.trace", p)["points"].clone()
}

/// A rod: a bar 10 wide and 4 thick with two 6 mm holes `span` apart, away from the linkage and
/// turned a quarter. The first hole is at (200, 50), the second `span` further along y.
fn rod(s: &mut Session, name: &str, span: f64) {
    run(s, "component.create", json!({"name": name, "activate": true, "grounded": false}));
    run(s, "solid.box", json!({"length": span + 10.0, "width": 10, "height": 4, "corner": [-5, -5, 0]}));
    for x in [0.0, span] {
        run(s, "solid.hole", json!({"position": [x, 0, 4], "diameter": 6}));
    }
    run(s, "component.activate", json!({"component": 0}));
    run(s, "occurrence.move", json!({"occurrence": name, "axis_origin": [0, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "translate": [200, 50, 0]}));
}

/// The rod's hole rims at height `z` over its underside, each by a point on it.
fn holes(name: &str, span: f64, z: f64) -> Value {
    json!([{"occurrence": name, "circle": [203, 50, z]}, {"occurrence": name, "circle": [203, 50.0 + span, z]}])
}

fn joint_names(s: &Session) -> Vec<&str> {
    s.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect()
}

#[test]
fn layout_joins_the_chosen_pins_and_drives_as_the_sketch_says() {
    let mut s = sketched();
    let undo = s.undo.len();
    let r = run(&mut s, "linkage.layout", layout_params());
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(joint_names(&s), ["O1", "J1", "J2", "O2"]);
    // Four pins on three moving links leave 3·3 − 4·2 = 1 input: the first pin on the ground.
    assert_eq!((&r["inputs"], &r["drive"][0]["name"], &r["drive"][0]["index"]), (&json!(1), &json!("O1"), &json!(0)), "{r}");
    assert_eq!(r["not_joined"], json!([]));
    assert_eq!(r["links"][1]["length_mm"].as_f64().map(f64::round), Some(60.0));
    assert!(s.doc.assembly.joints.iter().all(|j| j.values == [0.0]), "{:?}", s.doc.assembly.joints);
    assert_path(&trace(&mut s, "Coupler"), &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
    // (20, 17.320508) at 30°, as the issue gives it.
    assert!(points(&trace(&mut s, "Coupler"))[1].dist(Vec3::new(20.0, 17.320_508, 0.0)) < 1e-6);
    // The same after a save, and one undo takes it all back.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_path(&trace(&mut again, "Coupler"), &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.assembly.joints.is_empty() && s.doc.occurrences.is_empty());
}

/// Links of a layout are not bought and hold no material: no bill of materials row, and an
/// interference check says that it compared nothing.
#[test]
fn layout_is_not_in_the_bill_of_materials_and_proves_no_clearance() {
    let mut s = sketched();
    let r = run(&mut s, "linkage.layout", layout_params());
    assert!(r["note"].as_str().unwrap_or_default().contains("nothing about clearance"), "{r}");
    let bom = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(bom["rows"], json!([]), "{bom}");
    let clash = run(&mut s, "inspect.interference", json!({}));
    assert_eq!((&clash["checked"], &clash["count"]), (&json!(0), &json!(0)), "{clash}");
}

/// Two bars that cross at (10, 10) with no point there, and two that touch at a point nobody
/// named: neither is a joint.
#[test]
fn links_that_only_cross_or_touch_are_not_joined() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Scheme"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 20]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [20, 0]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[20, 20], [40, 20]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let links = json!([{"points": ["l1.start", "l1.end"]}, {"points": ["l2.start", "l2.end"]}, {"points": ["l3.start", "l3.end"]}]);
    let r = run(&mut s, "linkage.layout", json!({"sketch": "Scheme", "ground": ["l1.start"], "links": links, "pins": ["l1.start"]}));
    assert_eq!(joint_names(&s), ["Pin 1"]);
    assert_eq!(r["not_joined"], json!([{"point": "l1.end", "links": ["Link 1", "Link 3"]}]));
    // One bar turns on the ground, two lie loose in the plane: 1 + 3 + 3.
    assert_eq!(r["inputs"], json!(7));
    run(&mut s, "edit.undo", json!({}));
    let at_a_crossing = json!({"sketch": "Scheme", "links": links, "pins": ["l2.end"]});
    let e = refused(&mut s, "linkage.layout", &at_a_crossing);
    assert!(e.contains("a pin joins two links") && e.contains("only `Link 2`"), "{e}");
}

/// A slider-crank: a 20 mm crank and a 50 mm rod, the far end on a guide along x. With the crank
/// at θ from x, the end is at 20 cos θ + √(50² − (20 sin θ)²): 70 at 0° and √2100 = 45.825757 at 90°.
#[test]
fn guide_carries_a_slider() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Scheme"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [70, 0]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [90, 0]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({
        "sketch": "Scheme", "ground": ["l1.start"],
        "links": [{"name": "Crank", "points": ["l1.start", "l1.end"]}, {"name": "Rod", "points": ["l2.start", "l2.end"]}],
        "pins": [{"point": "l1.start", "name": "Drive"}, "l1.end"],
        "guides": [{"line": "l3", "point": "l2.end"}],
    });
    let r = run(&mut s, "linkage.layout", p);
    assert_eq!((&r["inputs"], &r["joints"][2]["kind"], &r["joints"][2]["links"]), (&json!(1), &json!("guide"), &json!(["ground", "Rod"])), "{r}");
    let trace = json!({"joint": "Drive", "from": 0, "to": 90, "samples": 10, "occurrence": "Rod", "point": [70, 0, 0]});
    let path = points(&run(&mut s, "motion.trace", trace)["points"]);
    assert!(path[0].dist(Vec3::new(70.0, 0.0, 0.0)) < 1e-6 && path[9].dist(Vec3::new(2100.0_f64.sqrt(), 0.0, 0.0)) < 1e-6, "{path:?}");
}

/// The issue's rod, 60 mm between its holes: it takes the coupler's place with its study and its
/// trace, moves the midpoint on the same path, also after a save, and one undo brings the layout
/// back.
#[test]
fn rod_of_the_same_length_runs_the_layouts_study() {
    let mut s = laid_out();
    run(&mut s, "motion.study", json!({"name": "Stroke", "steps": 60, "keys": [{"joint": "O1", "points": [[0, 0], [60, 60]]}]}));
    run(&mut s, "motion.trace.keep", json!({"study": "Stroke", "occurrence": "Coupler", "point": [30, 20, 0], "samples": 3, "name": "Midpoint"}));
    rod(&mut s, "Rod", 60.0);
    let layout = s.doc.clone();
    let undo = s.undo.len();

    let r = run(&mut s, "linkage.compare", json!({"link": "Coupler", "frames": holes("Rod", 60.0, 4.0), "trace": "Midpoint"}));
    assert!(s.doc == layout && s.undo.len() == undo);
    for path in ["before", "after"] {
        assert_path(&r[path]["points"], &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
        assert_eq!(r[path]["stop"], Value::Null);
    }
    assert!(r["max_displacement_mm"].as_f64().is_some_and(|d| d < 1e-6) && r["fits"] == json!(true), "{r}");
    assert_eq!((&r["input"]["name"], &r["input"]["unit"]), (&json!("O1"), &json!("deg")));

    let r = run(&mut s, "linkage.fit_part", json!({"link": "Coupler", "frames": holes("Rod", 60.0, 4.0)}));
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!((&r["part"], &r["removed_link"], &r["pins"][0]["follows"]), (&json!("Rod:1"), &json!(true), &json!(true)), "{r}");
    assert!(s.doc.occurrences.iter().all(|o| o.name != "Coupler:1"));
    assert_eq!(joint_names(&s), ["O1", "J1", "J2", "O2"]);
    assert_eq!(s.doc.assembly.studies, layout.assembly.studies);
    // The rod's upper rims meet the pins of the layout's plane, so the rod is under it.
    assert_eq!(run(&mut s, "joint.solve", json!({}))["conflicts"], json!([]));
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut again] {
        assert_path(&trace(s, "Rod"), &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
        let kept = run(s, "motion.trace", json!({"study": "Stroke", "occurrence": "Rod", "point": [30, 20, 0], "samples": 3}));
        assert_path(&kept["points"], &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
    }
    let rod = s.doc.occurrences.iter().find(|o| o.name == "Rod:1").map(|o| o.id);
    assert_eq!(s.doc.assembly.traces[0].occurrence.last().copied(), rod);
    // The rod is bought, the two arms of the layout still are not.
    let bom = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(bom["rows"].as_array().map(Vec::len), Some(1), "{bom}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc == layout);
}

/// A rod 1 mm short is refused before anything changes; asked for all the same it runs, and the
/// comparison says how far the midpoint is off. With the first arm at θ its pin is at
/// A = (−20 sin θ, 20 cos θ), the other is where the circles of 59 about A and of 20 about (60, 0)
/// meet above, and the point is 30 from A toward it.
#[test]
fn rod_of_another_length_is_refused_and_measured() {
    let mut s = laid_out();
    run(&mut s, "motion.study", json!({"name": "Stroke", "steps": 60, "keys": [{"joint": "O1", "points": [[0, 0], [60, 60]]}]}));
    rod(&mut s, "Rod", 59.0);
    let mut p = json!({"link": "Coupler", "frames": holes("Rod", 59.0, 4.0)});
    let e = refused(&mut s, "linkage.fit_part", &p);
    assert!(e.contains("59.0000 mm") && e.contains("60.0000 mm") && e.contains("1.0000 mm too short") && e.contains("accept_length"), "{e}");

    let mut q =
        json!({"link": "Coupler", "frames": holes("Rod", 59.0, 4.0), "study": "Stroke", "samples": 3, "occurrence": "Coupler", "point": [30, 20, 0]});
    let r = run(&mut s, "linkage.compare", q.clone());
    assert!(r["fits"] == json!(false) && r["difference_mm"].as_f64().is_some_and(|d| (d + 1.0).abs() < 1e-9), "{r}");
    let want = [0.0_f64, 30.0, 60.0].map(|t| {
        let (sin, cos) = t.to_radians().det_sin_cos();
        let (a, o) = (Vec3::new(-20.0 * sin, 20.0 * cos, 0.0), Vec3::new(60.0, 0.0, 0.0));
        let (d, u) = (a.dist(o), (o - a) * (1.0 / a.dist(o)));
        let along = (d * d + 59.0 * 59.0 - 400.0) / (2.0 * d);
        let up = (59.0 * 59.0 - along * along).sqrt();
        a + (u * along + Vec3::new(-u.y, u.x, 0.0) * up) * (30.0 / 59.0)
    });
    assert_path(&r["before"]["points"], &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
    assert_path(&r["after"]["points"], &want, 1e-6);
    let off: Vec<f64> = want.iter().zip([0.0, 30.0, 60.0].map(midpoint)).map(|(w, m)| w.dist(m)).collect();
    let most = off.iter().copied().fold(0.0, f64::max);
    assert!(r["max_displacement_mm"].as_f64().is_some_and(|d| (d - most).abs() < 1e-6), "{r} {off:?}");
    assert_eq!(r["max_at"].as_u64().map(|k| off[k as usize]), Some(most));

    // Turning on, the short rod is stretched where the arm's pin is 59 + 20 from the second ground
    // pin: 20² + 60² + 2·20·60·sin θ = 79², θ = 69.03°. At 70° the loop is open.
    for (key, v) in [("joint", json!("O1")), ("from", json!(0)), ("to", json!(80)), ("samples", json!(9)), ("study", Value::Null)] {
        q[key] = v;
    }
    q.as_object_mut().unwrap().remove("study");
    let r = run(&mut s, "linkage.compare", q);
    assert_eq!((&r["before"]["stop"], r["before"]["points"].as_array().map(Vec::len)), (&Value::Null, Some(9)), "{r}");
    let stop = &r["after"]["stop"];
    assert_eq!((&stop["sample"], &stop["why"], r["after"]["points"].as_array().map(Vec::len)), (&json!(7), &json!("loop"), Some(7)), "{stop}");
    assert!(stop["input"].as_f64().is_some_and(|v| (v - 70.0).abs() < 1e-9) && stop["pose"].as_array().is_some_and(|p| p.len() == 4), "{stop}");

    p["accept_length"] = json!(true);
    run(&mut s, "linkage.fit_part", p);
    assert_eq!(run(&mut s, "joint.solve", json!({}))["conflicts"], json!([]));
}

/// The far arm may turn 45° at most: the motion ends at the first sample over it, by that joint's
/// limit, with the link and with the rod.
#[test]
fn compare_names_the_joint_limit_that_ends_the_motion() {
    let mut s = laid_out();
    rod(&mut s, "Rod", 60.0);
    run(&mut s, "joint.limits", json!({"joint": "O2", "index": 0, "min": -10, "max": 45}));
    let motion = json!({"joint": "O1", "from": 0, "to": 60, "samples": 7, "occurrence": "Coupler", "point": [30, 20, 0]});
    let mut q = json!({"link": "Coupler", "frames": holes("Rod", 60.0, 4.0)});
    q.as_object_mut().unwrap().extend(motion.as_object().unwrap().clone());
    let r = run(&mut s, "linkage.compare", q.clone());
    for path in ["before", "after"] {
        let stop = &r[path]["stop"];
        assert_eq!((&stop["sample"], &stop["why"], &stop["joint"]), (&json!(5), &json!("limit"), &json!("O2")), "{stop}");
        assert_eq!(r[path]["points"].as_array().map(Vec::len), Some(5));
    }
    // The driven joint's own limit: it stands still there, and the comparison says so.
    run(&mut s, "joint.limits", json!({"joint": "O2", "index": 0, "min": -180, "max": 180}));
    run(&mut s, "joint.limits", json!({"joint": "O1", "index": 0, "min": 0, "max": 25}));
    let stop = run(&mut s, "linkage.compare", q)["after"]["stop"].clone();
    assert_eq!((&stop["sample"], &stop["why"], &stop["joint"]), (&json!(3), &json!("limit"), &json!("O1")), "{stop}");
}

/// At 90° the parallelogram's four pins are in line and it can go on as a parallelogram or
/// crossed: the comparison names the place for both paths, with a sample on it (10° apart) and
/// between two (87.5° and 105°), and nothing on the way to 60°.
#[test]
fn compare_names_the_dead_point_on_the_way() {
    let mut s = laid_out();
    rod(&mut s, "Rod", 60.0);
    let mut q = json!({
        "link": "Coupler", "frames": holes("Rod", 60.0, 4.0), "joint": "O1", "from": 0, "occurrence": "Coupler", "point": [30, 20, 0],
    });
    for (to, samples, sample) in [(120, 13, Some(9)), (140, 9, Some(6)), (60, 7, None)] {
        (q["to"], q["samples"]) = (json!(to), json!(samples));
        let r = run(&mut s, "linkage.compare", q.clone());
        for path in ["before", "after"] {
            let r = &r[path];
            assert_eq!((&r["dead_points_checked"], r["dead_point"]["sample"].as_u64()), (&json!(true), sample), "{to}: {r}");
            assert!(sample.is_none() || r["dead_point"]["input"].as_f64().is_some_and(|v| (v - 90.0).abs() < 1.0), "{to}: {r}");
        }
    }
    // With a ball joint in the loop it is not in one plane any more: said, not guessed.
    run(&mut s, "joint.edit", json!({"joint": "J2", "type": "ball"}));
    let r = run(&mut s, "linkage.compare", q);
    assert_eq!((&r["before"]["dead_points_checked"], &r["before"]["dead_point"]), (&json!(false), &Value::Null), "{r}");
}

/// Which way the rod's own z points in the world.
fn up(s: &Session, part: &str) -> f64 {
    let id = s.doc.occurrences.iter().find(|o| o.name == part).map(|o| o.id).unwrap();
    solidcraft_doc::joints::occurrence_world(&s.doc, id)[2][2]
}

/// The holes' axes point out of the rod, so the rod lies under the layout's plane whichever side
/// both are picked on, turned over for the under side, and over the plane with both reversed. One
/// picked on the other side points the other way: refused with the way out.
#[test]
fn turned_axes_are_refused_or_reversed() {
    for (z, reverse, stands) in [(4.0, false, 1.0), (0.0, false, -1.0), (4.0, true, -1.0), (0.0, true, 1.0)] {
        let mut s = laid_out();
        rod(&mut s, "Rod", 60.0);
        let r = run(&mut s, "linkage.fit_part", json!({"link": "Coupler", "frames": holes("Rod", 60.0, z), "reverse": [reverse, reverse]}));
        assert_eq!(r["pins"][1]["reversed"], json!(reverse), "{r}");
        assert!((up(&s, "Rod:1") - stands).abs() < 1e-9, "{z} {reverse}: {}", up(&s, "Rod:1"));
        assert_eq!(run(&mut s, "joint.solve", json!({}))["conflicts"], json!([]));
        assert_path(&trace(&mut s, "Rod"), &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
    }
    let mut s = laid_out();
    rod(&mut s, "Rod", 60.0);
    let one = json!({"link": "Coupler", "frames": [holes("Rod", 60.0, 4.0)[0], holes("Rod", 60.0, 0.0)[1]]});
    let e = refused(&mut s, "linkage.fit_part", &one);
    assert!(e.contains("frame 2") && e.contains("the other way") && e.contains("reverse"), "{e}");
}

/// The first arm is on the B side of its ground pin and on the A side of the coupler's: reversed
/// frames on it keep the drive's sense, 30° stays 30° counterclockwise.
#[test]
fn a_turned_arm_keeps_the_sense_of_the_drive() {
    let mut s = laid_out();
    rod(&mut s, "Lever", 20.0);
    let r = run(&mut s, "linkage.fit_part", json!({"link": "Arm A", "frames": holes("Lever", 20.0, 0.0), "reverse": [true, true]}));
    assert_eq!(r["removed_link"], json!(true));
    assert_path(&trace(&mut s, "Coupler"), &[0.0, 30.0, 60.0].map(midpoint), 1e-6);
}

/// Every way to name the wrong thing says which.
#[test]
fn unclear_parts_and_frames_are_refused() {
    let mut s = laid_out();
    rod(&mut s, "Rod", 60.0);
    run(&mut s, "occurrence.copy", json!({"occurrence": "Rod", "translate": [40, 0, 0]}));
    let frames = holes("Rod:1", 60.0, 4.0);
    let second = json!([{"circle": [243, 50, 4]}, {"circle": [243, 110, 4]}]);
    let on_arm = json!({"occurrence": "Arm A", "sketch": "Arm A layout", "point": "l1.end"});
    let cases = [
        (json!({"link": "Coupler", "part": "Rod", "frames": second}), "`Rod` is placed 2 times: name one of Rod:1, Rod:2"),
        (json!({"link": "Coupler", "frames": holes("Rod", 60.0, 4.0)}), "`Rod` is placed 2 times"),
        (json!({"link": "Coupler", "frames": [frames[0]]}), "2 joints (J1, J2)"),
        (json!({"link": "Coupler", "frames": frames, "joints": ["J1", "O2"]}), "`O2` is not a joint of `Coupler:1`"),
        (json!({"link": "Coupler", "frames": [frames[0], on_arm]}), "different parts"),
        (json!({"link": "Coupler", "frames": [frames[0], frames[0]]}), "an axis of their own"),
        (json!({"link": "Coupler", "frames": [frames[0], holes("Rod:1", 60.0, 0.0)[1]], "reverse": [false, true]}), "4.0000 mm along the axis"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, "linkage.fit_part", &p);
        assert!(e.contains(why), "{p}: {e}");
    }
    // Fitted once, the same instance cannot take the other links' place; a copy of it can.
    run(&mut s, "linkage.fit_part", json!({"link": "Coupler", "frames": frames}));
    let on_rod = json!([{"occurrence": "Rod:1", "circle": [0, 20, 0]}, {"occurrence": "Rod:1", "circle": [60, 20, 0]}]);
    let e = refused(&mut s, "linkage.fit_part", &json!({"link": "Arm B", "frames": on_rod, "accept_length": true}));
    assert!(e.contains("is held by"), "{e}");
}

/// Swapped, the first frame goes on the last joint: the rod lies the other way round, its
/// first hole at the second arm.
#[test]
fn swapped_frames_turn_the_part_end_for_end() {
    for swap in [false, true] {
        let mut s = laid_out();
        rod(&mut s, "Rod", 60.0);
        run(&mut s, "linkage.fit_part", json!({"link": "Coupler", "frames": holes("Rod", 60.0, 4.0), "swap": swap}));
        let rod = s.doc.occurrences.iter().find(|o| o.name == "Rod:1").map(|o| o.id).unwrap();
        let first = solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, rod), Vec3::new(0.0, 0.0, 4.0));
        assert!(first.dist(Vec3::new(if swap { 60.0 } else { 0.0 }, 20.0, 0.0)) < 1e-6, "{swap} {first:?}");
    }
}

/// `copy` fits another instance and leaves the one picked where it is.
#[test]
fn copy_places_another_instance() {
    let mut s = laid_out();
    rod(&mut s, "Rod", 60.0);
    let at = |s: &Session, id: u64| solidcraft_doc::joints::occurrence_world(&s.doc, id);
    let picked = s.doc.occurrences.iter().find(|o| o.name == "Rod:1").map(|o| o.id).unwrap();
    let before = at(&s, picked);
    let r = run(&mut s, "linkage.fit_part", json!({"link": "Coupler", "frames": holes("Rod", 60.0, 4.0), "copy": true}));
    assert_eq!(at(&s, picked), before);
    assert_ne!(r["part_occurrence"].as_u64(), Some(picked), "{r}");
    assert!(s.doc.assembly.joints.iter().all(|j| j.a.occurrence != picked && j.b.occurrence != picked));
}
