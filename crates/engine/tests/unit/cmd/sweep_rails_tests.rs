//! Guide rails through the commands (issue #771): solid.sweep and surface.sweep with one rail
//! or two, scaling or stretching, checked against analytic values; editing, naming, saving and
//! hostile values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solidcraft_math::det::DetMath;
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
