//! Guide rails through the commands (issue #771): solid.sweep and surface.sweep with one rail
//! or two, scaling or stretching, checked against analytic values; editing, naming, saving and
//! hostile values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A circle `C` (radius 10) on XY; a path `P` on XZ, a line 40 up the Z axis (`up`), with a rail
/// beside it (`in`) from the circle's edge at x = 10 in to x = 5 at the top; a line `L` across
/// XY from x = −10 to 10 (`l`); and in `R` on XZ two arcs from x = ±10 at the bottom to x = ±10
/// at the top, bulging out to x = ±20 halfway (radius 25 about (∓5, 0, 20)).
fn setup() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    // The XZ sketch's y runs down world Z.
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40]], "ids": ["up"]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [5, -40]], "ids": ["in"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [10, -40], "through": [20, -20], "id": "right"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-10, 0], "end": [-10, -40], "through": [-20, -20], "id": "left"}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn measure(s: &Session, body: &str) -> solidcraft_kernel::BodyMeasure {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap()
}

fn sweep(s: &mut Session, body: &str, extra: Value) -> Result<Value, String> {
    let mut p = json!({"sketch": "C", "path_sketch": "P", "path": ["up"], "operation": "new", "body_name": body});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("solid.sweep", &p).map_err(|e| e.to_string())
}

fn face_names(s: &mut Session, body: &str) -> Vec<String> {
    let f = run(s, "model.faces", json!({ "body": body }));
    let mut n: Vec<String> = f["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["name"].as_str())
        .map(|x| x.split_once(':').map_or(x, |(_, rest)| rest).to_string())
        .collect();
    n.sort();
    n
}

/// A rail closing in from radius 10 to 5 sweeps the circle into a frustum (and its curve into
/// the frustum's side); the faces keep the plain sweep's names; switching the fit to stretch is
/// an edit (the circle then widens only toward the rail: an elliptic cone, sections πr²k); the
/// rails are saved with the feature.
#[test]
fn a_rail_sweeps_a_frustum_and_stretching_is_an_edit() {
    let mut s = setup();
    let volume = PI * 40.0 / 3.0 * (100.0 + 50.0 + 25.0);
    let lateral = PI * 15.0 * (40.0f64 * 40.0 + 25.0).sqrt();
    sweep(&mut s, "Plain", json!({})).unwrap();
    sweep(&mut s, "Frustum", json!({"rails": [{"curves": ["in"]}], "name": "Railed"})).unwrap();
    let m = measure(&s, "Frustum");
    assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
    assert_eq!(face_names(&mut s, "Plain"), face_names(&mut s, "Frustum"));
    run(
        &mut s,
        "surface.sweep",
        json!({"sketch": "C", "curves": ["c"], "path_sketch": "P", "path": ["up"], "rails": [{"sketch": "P", "curves": ["in"]}], "body_name": "Side"}),
    );
    let a = measure(&s, "Side").area;
    assert!((a - lateral).abs() < 2e-3 * lateral, "side {a} vs {lateral}");

    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let reopened = crate::session_new(doc);
    assert!((measure(&reopened, "Frustum").volume - m.volume).abs() < 1e-9 * volume);

    // Stretched: k = 1 − z/80 across (x) only, so sections are π · 100 · k.
    run(&mut s, "timeline.edit", json!({"feature": "Railed", "set": {"rail_fit": "stretch"}}));
    let stretched = measure(&s, "Frustum");
    let elliptic = PI * 100.0 * 40.0 * 0.75;
    assert!((stretched.volume - elliptic).abs() < 2e-3 * elliptic, "stretched {} vs {elliptic}", stretched.volume);
    assert!((stretched.bbox.max.y - 10.0).abs() < 1e-3 && (stretched.bbox.min.y + 10.0).abs() < 1e-3, "{:?}", stretched.bbox);
}

/// Two arcs bulging apart carry a line between them: the sheet fills the region between the
/// arcs in the XZ plane, area 2(a√(R² − a²) + R² asin(a/R)) − 400 with R = 25, a = 20.
#[test]
fn two_rails_carry_a_line_between_arcs() {
    let mut s = setup();
    run(
        &mut s,
        "surface.sweep",
        json!({"sketch": "L", "curves": ["l"], "path_sketch": "P", "path": ["up"], "rails": [{"sketch": "R", "curves": ["left"]}, {"sketch": "R", "curves": ["right"]}], "body_name": "Between"}),
    );
    let m = measure(&s, "Between");
    let area = 2.0 * (20.0 * 15.0 + 625.0 * 0.8f64.det_asin()) - 400.0;
    assert!((m.area - area).abs() < 1e-3 * area, "area {} vs {area}", m.area);
    assert!((m.bbox.max.x - 20.0).abs() < 1e-2 && (m.bbox.min.x + 20.0).abs() < 1e-2, "{:?}", m.bbox);
}

/// Hostile rails are refused with an error and leave the design as it was.
#[test]
fn hostile_rails_are_refused() {
    let mut s = setup();
    let before = s.doc.features.len();
    let rail = json!([{"curves": ["in"]}]);
    for bad in [
        json!({"rails": "in"}),
        json!({"rails": []}),
        json!({"rails": [{"curves": ["in"]}, {"curves": ["in"]}, {"curves": ["in"]}]}),
        json!({"rails": [{"curves": []}]}),
        json!({"rails": [{}]}),
        json!({"rails": [{"curves": ["nope"]}]}),
        json!({"rails": [{"sketch": "Nowhere", "curves": ["in"]}]}),
        json!({"rails": rail, "rail_fit": "wobble"}),
        json!({"rails": rail, "twist": "10 deg"}),
        json!({"rails": rail, "scale": 2}),
        json!({"rails": rail, "orientation": "parallel"}),
        // A rail along the path itself: nothing to scale against.
        json!({"rails": [{"curves": ["up"]}]}),
        // Two rails starting at one point.
        json!({"rails": [{"curves": ["in"]}, {"curves": ["in"]}]}),
    ] {
        assert!(sweep(&mut s, "Bad", bad.clone()).is_err(), "{bad}");
        let mut p = json!({"sketch": "C", "curves": ["c"], "path_sketch": "P", "path": ["up"]});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("surface.sweep", &p).is_err(), "surface {bad}");
        assert_eq!(s.doc.features.len(), before, "{bad}");
    }
}

/// A rail drawn as the path moved sideways ends level with the path's end, but off the plane
/// square to the path there, which bends away from it (#34925): the circle `C` swept up an arc of
/// radius 100 bending 20 deg toward +x, with a rail the same arc moved 10 toward −x (from the
/// circle's edge). Its end lies 10 sin 20° short of the end plane and 10 cos 20° beside the path,
/// so the sweep builds and the end circle takes the rail's end, seen square to the path: its
/// radius is 10 cos 20° and its top lies at z = 100 sin 20° + 10 cos 20° sin 20°. A rail moved
/// the same way but ending halfway (10 deg) still stops short and is refused.
#[test]
fn a_rail_ending_level_with_a_bending_path_is_followed_to_its_end() {
    let mut s = setup();
    let (sin10, cos10) = 10f64.to_radians().det_sin_cos();
    let (sin20, cos20) = 20f64.to_radians().det_sin_cos();
    let at = |sin: f64, cos: f64, dx: f64| json!([100.0 - 100.0 * cos + dx, -100.0 * sin]);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Bend"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": at(sin10, cos10, 0.0), "end": at(sin20, cos20, 0.0), "id": "bend"}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [-10, 0], "through": at(sin10, cos10, -10.0), "end": at(sin20, cos20, -10.0), "id": "beside"}),
    );
    let (sin5, cos5) = 5f64.to_radians().det_sin_cos();
    run(&mut s, "sketch.arc.three_point", json!({"start": [-10, 0], "through": at(sin5, cos5, -10.0), "end": at(sin10, cos10, -10.0), "id": "half"}));
    run(&mut s, "sketch.finish", json!({}));
    let bend = |rail: &str| json!({"path_sketch": "Bend", "path": ["bend"], "rails": [{"sketch": "Bend", "curves": [rail]}]});
    sweep(&mut s, "Bent", bend("beside")).unwrap();
    let m = measure(&s, "Bent");
    let top = 100.0 * sin20 + 10.0 * cos20 * sin20;
    assert!((m.bbox.max.z - top).abs() < 2e-3, "top {} vs {top}", m.bbox.max.z);
    assert!((m.bbox.min.x + 10.0).abs() < 2e-3, "{:?}", m.bbox);
    let e = sweep(&mut s, "Short", bend("half")).unwrap_err();
    assert!(e.contains("guide rail"), "{e}");
}

/// A moved copy of a path levels off when the path's start leans a hair toward its bend, as a
/// drawn one does (#34925 review): the arc of radius 100 bending 20 deg with its points rounded to
/// 6 digits, and a spline up (0, 0) (0.01, 30) (8, 60) (24, 90), each with its copy moved 10 toward
/// −x as the rail. The swept body starts at the circle's edge, x = −10, and reaches past the
/// path's end.
#[test]
fn a_moved_copy_of_a_path_that_starts_leaning_a_hair_is_followed_to_its_end() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Lean"}));
    for (id, dx) in [("arc", 0.0), ("arc_rail", -10.0)] {
        run(
            &mut s,
            "sketch.arc.three_point",
            json!({"start": [dx, 0], "through": [1.519225 + dx, -17.364818], "end": [6.030738 + dx, -34.202014], "id": id}),
        );
    }
    let mut spline = |dx: f64| {
        let r = run(&mut s, "sketch.spline.control_point", json!({"points": [[dx, 0], [0.01 + dx, -30], [8.0 + dx, -60], [24.0 + dx, -90]]}));
        r["curves"][0].clone()
    };
    let (path, rail) = (spline(0.0), spline(-10.0));
    run(&mut s, "sketch.finish", json!({}));
    for (body, path, rail, top) in [("Arc", json!("arc"), json!("arc_rail"), 34.202014), ("Spline", path, rail, 90.0)] {
        sweep(&mut s, body, json!({"path_sketch": "Lean", "path": [path], "rails": [{"sketch": "Lean", "curves": [rail]}]})).unwrap();
        let m = measure(&s, body);
        assert!(m.bbox.max.z > top && (m.bbox.min.x + 10.0).abs() < 2e-3, "{body}: {:?}", m.bbox);
    }
}

/// A rail lost partway along a bending path is refused, not stretched over the rest of it
/// (#34925 review): the circle `C` swept up 30, round a bend of radius 5 and 30 across, with a
/// rail 10 beside it, (10, 0) up to (10, 25) and across to (35, 25), which ends level with the
/// path's end but leaves the path about a third of the way along. And a rail beside a straight
/// path that stops 5 short of its end is refused too.
#[test]
fn a_rail_lost_partway_or_short_beside_a_straight_path_is_refused() {
    let mut s = setup();
    let (sin45, cos45) = 45f64.to_radians().det_sin_cos();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Turn"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -30]], "ids": ["rise"]}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [0, -30], "through": [5.0 - 5.0 * cos45, -30.0 - 5.0 * sin45], "end": [5, -35], "id": "turn"}),
    );
    run(&mut s, "sketch.line", json!({"points": [[5, -35], [35, -35]], "ids": ["run"]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, -25]], "ids": ["r1"]}));
    run(&mut s, "sketch.line", json!({"points": [[10, -25], [35, -25]], "ids": ["r2"]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, -35]], "ids": ["short"]}));
    run(&mut s, "sketch.finish", json!({}));
    let turn = json!({"path_sketch": "Turn", "path": ["rise", "turn", "run"], "rails": [{"sketch": "Turn", "curves": ["r1", "r2"]}]});
    let e = sweep(&mut s, "Lost", turn).unwrap_err();
    assert!(e.contains("guide rail"), "{e}");
    let e = sweep(&mut s, "Short", json!({"rails": [{"sketch": "Turn", "curves": ["short"]}]})).unwrap_err();
    assert!(e.contains("guide rail"), "{e}");
}

/// Draws a straight path 40 long on XZ, leaning `deg` off Z toward +x, with its copies moved 10
/// to either side (`left`, at the circle's edge x = -10, and `right`) as rails.
fn slanted(s: &mut Session, name: &str, deg: f64) {
    let (sin, cos) = deg.to_radians().det_sin_cos();
    run(s, "sketch.create", json!({"plane": "XZ", "name": name}));
    for (id, dx) in [("mid", 0.0), ("left", -10.0), ("right", 10.0)] {
        run(s, "sketch.line", json!({"points": [[dx, 0], [dx + 40.0 * sin, -40.0 * cos]], "ids": [id]}));
    }
    run(s, "sketch.finish", json!({}));
}

/// A rail that is a moved copy of the path runs beside all of it, whichever way the path leans
/// where it leaves the profile (#38330). The circle `C` swept along a straight path that leans
/// from a hair to 15 deg off its axis, toward the rail (whose start then lies past the plane
/// square to the path's start) or away from it (whose end then lies short of the last plane), is
/// carried unchanged: a slanted cylinder, V = pi 10^2 * 40 cos(lean), over z from 0 to
/// 40 cos(lean). With a copy on each side as two rails, in either order, it is the same body.
#[test]
fn a_moved_copy_of_a_leaning_path_is_followed_both_ways() {
    for lean in [0.0, 0.001, 0.01, 0.1, 1.0, 5.0, 15.0] {
        for deg in [lean, -lean] {
            let mut s = setup();
            slanted(&mut s, "Slant", deg);
            let height = 40.0 * deg.to_radians().det_cos();
            let volume = PI * 100.0 * height;
            for (k, rails) in [&["left"][..], &["right"], &["left", "right"], &["right", "left"]].iter().enumerate() {
                let rails: Vec<Value> = rails.iter().map(|r| json!({"sketch": "Slant", "curves": [r]})).collect();
                let body = format!("Slanted{k}");
                sweep(&mut s, &body, json!({"path_sketch": "Slant", "path": ["mid"], "rails": rails}))
                    .unwrap_or_else(|e| panic!("{deg} deg, {k}: {e}"));
                let m = measure(&s, &body);
                assert!((m.volume - volume).abs() < 2e-3 * volume, "{deg} deg, {k}: volume {} vs {volume}", m.volume);
                assert!(m.bbox.min.z.abs() < 2e-3 && (m.bbox.max.z - height).abs() < 2e-3, "{deg} deg, {k}: {:?}", m.bbox);
            }
        }
    }
}

/// Two rails that are copies of a bending path moved to either side carry the circle between them,
/// whichever is picked first (#38330). The path bends toward +x and starts leaning a hair toward
/// the left rail, or 0.8 deg toward the right one, so one rail starts past the first plane while
/// the left one ends short of the last. Both rails' points stay on the section either way, so the
/// two orders make one body.
#[test]
fn two_moved_copies_of_a_leaning_spline_give_one_body_in_either_order() {
    for a in [-0.01, 0.5] {
        let mut s = setup();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Bend"}));
        let mut spline = |dx: f64| {
            let points = json!([[dx, 0], [a + dx, -36.476], [3.879 + dx, -72.952], [18.685 + dx, -109.428]]);
            run(&mut s, "sketch.spline.control_point", json!({ "points": points }))["curves"][0].clone()
        };
        let (path, left, right) = (spline(0.0), spline(-10.0), spline(10.0));
        run(&mut s, "sketch.finish", json!({}));
        let mut swept = |body: &str, first: &Value, second: &Value| {
            let rails = json!([{"sketch": "Bend", "curves": [first]}, {"sketch": "Bend", "curves": [second]}]);
            sweep(&mut s, body, json!({"path_sketch": "Bend", "path": [path], "rails": rails})).unwrap_or_else(|e| panic!("{a} {body}: {e}"));
            measure(&s, body)
        };
        let (l, r) = (swept("LeftFirst", &left, &right), swept("RightFirst", &right, &left));
        assert!((l.volume - r.volume).abs() < 1e-4 * r.volume, "{a}: {} vs {}", l.volume, r.volume);
        assert!((l.bbox.max.z - r.bbox.max.z).abs() < 2e-3, "{a}: {:?} vs {:?}", l.bbox, r.bbox);
    }
}

/// The issue's shape (#38330): a circle of radius 8.26 swept up a control-point spline that bends
/// away from its rail or toward it, the rail its copy moved 8.26 to the circle's edge, with the
/// path's start or its end leaning from a hair to a few degrees either way. By Pappus the volume
/// is the integral along the path of pi 8.26^2 cos(a) (w / w0)^2: `a` the path's lean at the
/// start (the circle seen along the path), `w` the rail's distance from the path square to it and
/// `w0` that at the start. `volume` is that integral over the exact curves, by Simpson's rule, the
/// rail's first (last) point standing in where the rail starts past (ends short of) the plane
/// square to the path; the sweep reads its rail as a polyline, which moves it by about 0.1%.
#[test]
fn a_moved_copy_of_a_spline_is_followed_from_a_leaning_start_and_to_a_leaning_end() {
    let start = |a: f64, side: f64| [[0.0, 0.0], [a, 36.476], [side * 3.879, 72.952], [side * 18.685, 109.428]];
    let end = |b: f64, side: f64| [[0.0, 0.0], [side * 14.8, 36.476], [side * 18.7, 72.952], [side * 18.7 + b, 109.428]];
    for (what, path, volume) in [
        ("start -3.0 bending away", start(-3.0, 1.0), 22966.6),
        ("start -0.3 bending away", start(-0.3, 1.0), 22948.0),
        ("start -0.01 bending away", start(-0.01, 1.0), 22952.5),
        ("start 0.01 bending away", start(0.01, 1.0), 22952.8),
        ("start 1.0 bending away", start(1.0, 1.0), 22978.1),
        ("start -3.0 bending toward", start(-3.0, -1.0), 23133.9),
        ("start -0.3 bending toward", start(-0.3, -1.0), 23019.4),
        ("start -0.01 bending toward", start(-0.01, -1.0), 23013.6),
        ("start 0.01 bending toward", start(0.01, -1.0), 23013.3),
        ("start 1.0 bending toward", start(1.0, -1.0), 23003.0),
        ("end -0.01", end(-0.01, 1.0), 24700.0),
        ("end 0.01", end(0.01, 1.0), 24699.6),
        ("end 0.3", end(0.3, 1.0), 24694.8),
        ("end 3.0", end(3.0, 1.0), 24634.6),
        ("start toward, end -0.01", end(-0.01, -1.0), 24769.5),
        ("start toward, end 0.01", end(0.01, -1.0), 24769.8),
    ] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 8.26, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
        let mut spline = |dx: f64| {
            let points: Vec<[f64; 2]> = path.iter().map(|[x, z]| [x + dx, -z]).collect();
            run(&mut s, "sketch.spline.control_point", json!({ "points": points }))["curves"][0].clone()
        };
        let (path, rail) = (spline(0.0), spline(-8.26));
        run(&mut s, "sketch.finish", json!({}));
        sweep(&mut s, "Swept", json!({"path": [path], "rails": [{"curves": [rail]}]})).unwrap_or_else(|e| panic!("{what}: {e}"));
        let m = measure(&s, "Swept");
        assert!((m.volume - volume).abs() < 3e-3 * volume, "{what}: volume {} vs {volume}", m.volume);
    }
}

/// A half-round handle whose path starts leaning a hair toward its rail, and so meets the plane
/// square to its start again at its far end (#38330): the circle `C` swept round an arc of radius
/// 30, the rail 10 outside it running on a little past the path's end. Half a torus,
/// V = pi 10^2 * 30 pi.
#[test]
fn a_half_round_path_leaning_a_hair_toward_its_rail_is_followed_round() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Handle"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [30, -30.01], "end": [60, 0], "id": "grip"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-10, 0], "through": [30, -40], "end": [70, 0.02], "id": "outer"}));
    run(&mut s, "sketch.finish", json!({}));
    sweep(&mut s, "Handle", json!({"path_sketch": "Handle", "path": ["grip"], "rails": [{"sketch": "Handle", "curves": ["outer"]}]})).unwrap();
    let volume = 3000.0 * PI * PI;
    let m = measure(&s, "Handle");
    assert!((m.volume - volume).abs() < 3e-3 * volume, "volume {} vs {volume}", m.volume);
}

/// A rail that starts or stops partway along the path is still refused where a moved copy is
/// followed (#38330): beside a path leaning 5 deg toward the rail, or a hair, one whose start is
/// moved on along the path by 0.01, 0.5 or 5 mm (off the circle's plane) stays refused at 0.0% of
/// the way, and one whose end stops short by as much, beside a path leaning away, says how far.
/// So does one that starts with the path that leans toward it and stops 5 mm early.
#[test]
fn a_rail_starting_or_stopping_partway_beside_a_leaning_path_is_refused() {
    for lean in [0.01f64, 5.0] {
        let (sin, cos) = lean.to_radians().det_sin_cos();
        for gap in [0.01, 0.5, 5.0] {
            let mut s = setup();
            slanted(&mut s, "Toward", -lean);
            slanted(&mut s, "Away", lean);
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Part"}));
            let from = |d: f64, sin: f64| json!([-10.0 + d * sin, -d * cos]);
            run(&mut s, "sketch.line", json!({"points": [from(gap, -sin), from(40.0, -sin)], "ids": ["late"]}));
            run(&mut s, "sketch.line", json!({"points": [from(0.0, sin), from(40.0 - gap, sin)], "ids": ["short"]}));
            run(&mut s, "sketch.line", json!({"points": [from(0.0, -sin), from(35.0, -sin)], "ids": ["early"]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut refusal = |path: &str, rail: &str| {
                let rails = json!([{"sketch": "Part", "curves": [rail]}]);
                sweep(&mut s, "Partway", json!({"path_sketch": path, "path": ["mid"], "rails": rails})).unwrap_err()
            };
            let e = refusal("Toward", "late");
            assert!(e.contains("only 0.0% of the way along it: the rail has to run the whole length"), "{lean} {gap}: {e}");
            for (path, rail) in [("Away", "short"), ("Toward", "early")] {
                let e = refusal(path, rail);
                assert!(e.contains("mm short of the path's end"), "{path} {lean} {gap}: {e}");
            }
        }
    }
}

/// A sweep along a moved copy of a path leaning toward it (#38330), drawn in a part of its own:
/// it opens again from the saved design as it was, is as large with the part turned and moved,
/// and mirrors.
#[test]
fn a_sweep_along_a_moved_copy_is_saved_moved_and_mirrored() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    slanted(&mut s, "Slant", -5.0);
    sweep(&mut s, "Slanted", json!({"path_sketch": "Slant", "path": ["mid"], "rails": [{"sketch": "Slant", "curves": ["left"]}], "name": "Railed"}))
        .unwrap();
    let volume = PI * 100.0 * 40.0 * 5f64.to_radians().det_cos();
    let close = |s: &Session, what: &str| {
        let v = measure(s, "Slanted").volume;
        assert!((v - volume).abs() < 2e-3 * volume, "{what}: {v} vs {volume}");
    };
    close(&s, "drawn");
    let reopen = |s: &Session| crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    close(&reopen(&s), "reopened");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 20, 0]}));
    close(&s, "moved");
    // The sweep made again where the part now stands; on a straight path a stretch is the same.
    run(&mut s, "timeline.edit", json!({"feature": "Railed", "set": {"rail_fit": "stretch"}}));
    close(&s, "edited where it stands");
    let mirrored = run(&mut s, "solid.mirror", json!({"bodies": ["Slanted"], "plane": "YZ"}));
    assert!(mirrored.is_object(), "{mirrored}");
    let reopened = reopen(&s);
    close(&reopened, "moved and reopened");
    let volumes: Vec<f64> = reopened.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    assert!(volumes.len() == 2 && volumes.iter().all(|v| (v - volume).abs() < 2e-3 * volume), "{volumes:?} vs {volume}");
}

/// The two rails of [`sweep_between_rails`]: arcs of the path's radius beside it, the outer one
/// starting at x = -10 and bending `outer` degrees, the inner one from x = `beside`, `inner` degrees.
#[derive(Clone, Copy, Debug)]
struct Rails {
    outer: f64,
    beside: f64,
    inner: f64,
}

/// Sweeps the circle `C` up an arc of radius `r` bending `deg` degrees toward +x between two rails,
/// as a solid and, for its wall alone, as a surface, with either rail first: `[outer first, inner
/// first]`, each the solid's measure and the wall's area.
fn sweep_between_rails(r: f64, deg: f64, rails: Rails, fit: &str) -> [(solidcraft_kernel::BodyMeasure, f64); 2] {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Bend"}));
    for (id, dx, deg) in [("bend", 0.0, deg), ("outer", -10.0, rails.outer), ("inner", rails.beside, rails.inner)] {
        let at = |d: f64| {
            let (sin, cos) = d.to_radians().det_sin_cos();
            json!([dx + r * (1.0 - cos), -r * sin])
        };
        run(&mut s, "sketch.arc.three_point", json!({"start": [dx, 0], "through": at(0.5 * deg), "end": at(deg), "id": id}));
    }
    run(&mut s, "sketch.finish", json!({}));
    [["outer", "inner"], ["inner", "outer"]].map(|order| {
        let (solid, wall) = (format!("Solid {}", order[0]), format!("Wall {}", order[0]));
        let rails: Vec<Value> = order.iter().map(|id| json!({"sketch": "Bend", "curves": [id]})).collect();
        let p = json!({"path_sketch": "Bend", "path": ["bend"], "rails": rails, "rail_fit": fit});
        sweep(&mut s, &solid, p.clone()).unwrap_or_else(|e| panic!("{solid}: {e}"));
        let mut surface = json!({"sketch": "C", "curves": ["c"], "body_name": wall});
        surface.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
        run(&mut s, "surface.sweep", surface);
        (measure(&s, &solid), measure(&s, &wall).area)
    })
}

/// The volume of [`sweep_between_rails`] worked out by Pappus. On the plane square to the path at
/// the angle f round its bend, a rail that starts at x stands `-x cos f + sqrt(r^2 - x^2 sin^2 f)`
/// from the bend's axis, so the section there is the circle's image between two known points: `k`
/// times as wide as at the start and, scaled, as deep. V is the integral of its area times its
/// middle's distance from the axis, by Simpson's rule. Past the outer rail's end its arc is taken
/// as running on, which the sweep's own last piece leaves by less than 3e-4 of the volume here.
fn volume_between_rails(r: f64, deg: f64, rails: Rails, fit: &str) -> f64 {
    let n = 400;
    let section = |i: i32| {
        let (sin, cos) = (deg.to_radians() * f64::from(i) / f64::from(n)).det_sin_cos();
        let from_axis = |x: f64| (r * r - x * x * sin * sin).sqrt() - x * cos;
        let (outer, inner) = (from_axis(-10.0), from_axis(rails.beside));
        let k = (outer - inner) / (rails.beside + 10.0);
        let depth = if fit == "scale" { k } else { 1.0 };
        PI * 100.0 * k * depth * (outer - 10.0 * k)
    };
    let sum: f64 = (0..=n)
        .map(|i| {
            let weight = match i {
                0 => 1.0,
                i if i == n => 1.0,
                i if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            weight * section(i)
        })
        .sum();
    sum * deg.to_radians() / f64::from(3 * n)
}

/// Two guide rails give one body whichever is picked first (#40480). The outer rail of a bend ends
/// short of the plane square to the path's end; picked first, it carried the profile, and the body
/// ended as far short (2.42 mm and 9.6 % of the volume at radius 100 and 14 deg) or was refused.
/// Bends of several radii and angles, then rails of unequal lengths (the inner one running on, the
/// outer one ending 0.3 deg early or running on past the path's end), unequally far from the path,
/// and stretching: the volume is [`volume_between_rails`]', the top is the outer rail's place on the last
/// plane, and the wall alone comes out alike too.
#[test]
fn two_guide_rails_give_one_body_whichever_is_first() {
    let copies = |deg: f64| Rails { outer: deg, beside: 10.0, inner: deg };
    let bend = copies(14.0);
    for (r, deg, rails, fit) in [
        (100.0, 5.0, copies(5.0), "scale"),
        (100.0, 14.0, bend, "scale"),
        (100.0, 20.0, copies(20.0), "scale"),
        (400.0, 20.0, copies(20.0), "scale"),
        (100.0, 14.0, Rails { inner: 17.0, ..bend }, "scale"),
        (100.0, 14.0, Rails { outer: 13.7, ..bend }, "scale"),
        (100.0, 14.0, Rails { outer: 13.7, inner: 17.0, ..bend }, "scale"),
        (100.0, 14.0, Rails { outer: 17.0, ..bend }, "scale"),
        (100.0, 14.0, Rails { beside: 5.0, ..bend }, "scale"),
        (100.0, 14.0, bend, "stretch"),
    ] {
        let what = format!("radius {r}, {deg} deg, {rails:?}, {fit}");
        let want = volume_between_rails(r, deg, rails, fit);
        let (sin, cos) = deg.to_radians().det_sin_cos();
        let top = (10.0 * cos + (r * r - 100.0 * sin * sin).sqrt()) * sin;
        let [(outer, outer_wall), (inner, inner_wall)] = sweep_between_rails(r, deg, rails, fit);
        for (first, m) in [("outer", &outer), ("inner", &inner)] {
            assert!((m.volume - want).abs() < 1e-3 * want, "{what}, {first} first: volume {} vs {want}", m.volume);
            assert!((m.bbox.max.z - top).abs() < 0.03, "{what}, {first} first: top {} vs {top}", m.bbox.max.z);
        }
        assert!((outer.volume - inner.volume).abs() < 1e-6 * want, "{what}: {} vs {}", outer.volume, inner.volume);
        assert!((outer_wall - inner_wall).abs() < 1e-6 * inner_wall, "{what}: walls {outer_wall} vs {inner_wall}");
    }
}

/// Designs saved by 0.72.0 with a sweep whose outer rail comes first (#40480: radius 100, 14 deg,
/// 6803.76 mm^3), alone and with a 1 mm fillet round its end (6792.15 mm^3). Opening says that the
/// body came out differently and keeps it as it was saved; Use Rebuilt Body gives the whole sweep.
#[test]
fn a_sweep_saved_ending_short_of_its_path_is_kept_until_the_rebuilt_one_is_asked_for() {
    let whole = volume_between_rails(100.0, 14.0, Rails { outer: 14.0, beside: 10.0, inner: 14.0 }, "scale");
    for (file, saved, fillet) in
        [("sweep-two-rails-0.72.0.sc", 6803.757770887992, 0.0), ("sweep-two-rails-fillet-0.72.0.sc", 6792.152851763885, 11.6)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = crate::session();
        let opened = run(&mut s, "doc.open", json!({ "path": path }));
        println!("{file}: {opened}");
        let total =
            |s: &Session| -> f64 { s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
        let kept = total(&s);
        println!("{file}: opened {kept}, features {:?}", s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
        assert!((kept - saved).abs() < 1e-3, "{file}: {kept} vs {saved}");
        assert!(opened.to_string().contains("came out differently"), "{file}: {opened}");
        let used = run(&mut s, "timeline.use_rebuilt", json!({}));
        let rebuilt = total(&s);
        println!("{file}: rebuilt {rebuilt}, {used}");
        // The fillet takes about what it took from the shorter body, whose end is the same circle.
        assert!((rebuilt - (whole - fillet)).abs() < 2e-3 * whole, "{file}: {rebuilt} vs {whole} less {fillet}");
    }
}

/// A rail that ends just short of the path's end (#33928): a square on YZ swept 100 along X
/// with a cubic rail from its edge at y = 5 ending at x = `end`. The refusal names how far short
/// the rail stops, along the path, and never rounds its share of the path up to 100%.
#[test]
fn a_rail_stopping_short_of_the_path_end_says_how_far() {
    let refusal = |end: f64| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Sq"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]], "ids": ["line"]}));
        let r = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 5], [30, 8], [70, 8], [end, 5]]}));
        let rail = r["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"sketch": "Sq", "path_sketch": "Path", "path": ["line"], "rails": [{"sketch": "Path", "curves": [rail]}], "operation": "new"});
        s.execute("solid.sweep", &p).map(|_| ()).map_err(|e| e.to_string())
    };
    let e = refusal(99.9).unwrap_err();
    assert!(e.contains("stops 0.1 mm short of the path's end"), "{e}");
    assert!(e.contains("99.9%") && !e.contains("100%"), "{e}");
    let e = refusal(95.0).unwrap_err();
    assert!(e.contains("stops 5 mm short of the path's end") && e.contains("95.0%"), "{e}");
    refusal(100.0).unwrap();
}

/// A sweep's rail takes its pieces from two sketches too (#15267), as a loft's does: the rail
/// `in` drawn as a lower half in `InLow` (to x = 7.5 halfway up) and an upper half in `InHigh`
/// sweeps the same frustum, π · 40 / 3 · (10² + 10 · 5 + 5²).
#[test]
fn a_rail_of_curves_from_two_sketches_sweeps_the_same_frustum() {
    let mut s = setup();
    for (name, id, from, to) in [("InLow", "low", [10.0, 0.0], [7.5, -20.0]), ("InHigh", "high", [7.5, -20.0], [5.0, -40.0])] {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": name}));
        run(&mut s, "sketch.line", json!({"points": [from, to], "ids": [id]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let rail = json!([{"sketch": "InLow", "curves": ["low", {"sketch": "InHigh", "curve": "high"}]}]);
    sweep(&mut s, "Frustum", json!({ "rails": rail })).unwrap();
    let volume = PI * 40.0 / 3.0 * (100.0 + 50.0 + 25.0);
    let m = measure(&s, "Frustum");
    assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
}

/// Parallel rails must preserve the exact sweep: area 60 times path length
/// 20 + 40*pi/6 + 20. Joining identical solids preserves that volume too.
#[test]
fn parallel_rails_on_a_curved_path_preserve_sweep_and_union_volume() {
    for fit in ["stretch", "scale"] {
        let mut s = crate::session();
        for (name, offset) in [("Path", 0), ("RailR", 10), ("RailL", -10)] {
            run(&mut s, "sketch.create", json!({"plane": "YZ", "name": name, "offset": offset}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]]}));
            run(
                &mut s,
                "sketch.arc.center_point",
                json!({
                    "center": [-40, 20], "start": "l1.end",
                    "end": ["-40 mm + 40 mm * cos(30 deg)", "40 mm"]
                }),
            );
            run(
                &mut s,
                "sketch.line",
                json!({"points": ["a1.end", [
                    "-40 mm + 40 mm * cos(30 deg) - 20 mm * sin(30 deg)",
                    "40 mm + 20 mm * cos(30 deg)"
                ]]}),
            );
            run(&mut s, "sketch.solve", json!({}));
            run(&mut s, "sketch.finish", json!({}));
        }
        for name in ["ProfA", "ProfB"] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(
                &mut s,
                "sketch.line",
                json!({"points": [
                    [-10, -1.5], [10, -1.5], [10, 1.5], [-10, 1.5], [-10, -1.5]
                ]}),
            );
            run(&mut s, "sketch.solve", json!({}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let expected = 60.0 * (40.0 + 40.0 * PI / 6.0);
        for (profile, body) in [("ProfA", "SweepA"), ("ProfB", "SweepB")] {
            let mut params = json!({"sketch": profile, "path_sketch": "Path",
                "path": ["l1", "a1", "l2"], "operation": "new_body", "body_name": body});
            if body == "SweepB" {
                params["rails"] = json!([
                    {"sketch": "RailR", "curves": ["l1", "a1", "l2"]},
                    {"sketch": "RailL", "curves": ["l1", "a1", "l2"]}
                ]);
                params["rail_fit"] = json!(fit);
            }
            run(&mut s, "solid.sweep", params);
            let m = measure(&s, body);
            assert!((m.volume - expected).abs() < 1e-3, "{fit} {body}: {} vs {expected}", m.volume);
        }
        run(&mut s, "solid.combine", json!({"target": "SweepA", "tools": ["SweepB"]}));
        let m = measure(&s, "SweepA");
        assert!((m.volume - expected).abs() < 1e-3, "{fit} union: {} vs {expected}", m.volume);
    }
}

/// `sweep-rails-later-steps-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: four
/// sweeps of a 20 x 3 profile along lines and R40 arcs of 30°, each with rails 10 to both sides,
/// and a later step picking a wall or an edge of each. 0.69.0 fitted one wall along the whole
/// path, and opened now the sweeps are marked `rails_sampled` and keep it.
///
/// Offset is 1 out on the outer curved wall (radius 41.5) of the path line 20, arc, line 20. By
/// hand: the sweep's 60 (40 + 40 pi/6), 20 x 40 more over the straight runs, and
/// 20 (pi/12) (42.5² - 41.5²) over the arc, 4896.46; 0.69.0's sampled wall gives 4896.16. Shell
/// opens that wall 0.5 thick, Fillet rounds one of its long edges 1 without its tangent chain,
/// and Flat offsets a flat side 1 on a path of three lines of 10 and two arcs.
#[test]
fn later_steps_on_a_railed_sweep_saved_by_0_69_0_keep_their_walls() {
    let saved =
        [("Offset", 4896.163926738103, 6), ("Shell", 803.0361911283097, 11), ("Fillet", 3643.1919242724857, 7), ("Flat", 4528.519223352009, 6)];
    let by_hand = 60.0 * (40.0 + 40.0 * PI / 6.0) + 800.0 + 20.0 * PI / 12.0 * (42.5 * 42.5 - 41.5 * 41.5);
    assert!((saved[0].1 - by_hand).abs() < 0.5, "{by_hand}");
    let check = |s: &mut Session| {
        for (body, volume, faces) in saved {
            let m = measure(s, body);
            assert!((m.volume - volume).abs() < 1e-6 * volume, "{body}: {} vs {volume}", m.volume);
            assert_eq!(face_names(s, body).len(), faces, "{body}");
        }
    };
    let marks = |s: &Session| {
        s.doc
            .features
            .iter()
            .filter_map(|f| match f.kind {
                solidcraft_doc::FeatureKind::Sweep { rails_sampled, .. } => Some(rails_sampled),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-rails-later-steps-0.69.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(marks(&s), [true; 4]);
    check(&mut s);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    // Rebuilt from the design alone, as this build saves it.
    let mut s2 = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(marks(&s2), [true; 4], "the mark is saved");
    check(&mut s2);
    // Rails set as they were keep the mark; another rail fit makes the sweep anew, and says so.
    let id = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sweep { .. })).unwrap().id;
    let rails = run(&mut s, "timeline.inspect", json!({"feature": id}))["definition"]["rails"].clone();
    let same = run(&mut s, "timeline.edit", json!({"feature": id, "set": {"rails": rails}}));
    assert!(marks(&s)[0] && same.get("note").is_none(), "{same}");
    check(&mut s);
    let moved = run(&mut s, "timeline.edit", json!({"feature": id, "set": {"rail_fit": "stretch"}}));
    assert_eq!(marks(&s), [false, true, true, true]);
    assert!(moved["note"].as_str().is_some_and(|n| n.contains("guide rails")), "{moved}");
}
