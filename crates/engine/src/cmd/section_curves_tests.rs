//! `inspect.section.curves`: the exact cut of bodies by planes, checked against closed forms. The
//! cut is the kernel's, so those that cut need solidcore (the stub kernel refuses every cut); the
//! refusals of bad input come before the kernel and run in both builds.

#[cfg(feature = "solidcore")]
use std::f64::consts::{PI, TAU};

use serde_json::Value;
use solidcraft_derive::json;

#[cfg(feature = "solidcore")]
use cad_geom::det::DetMath;

use crate::Session;

#[cfg_attr(not(feature = "solidcore"), allow(dead_code))]
fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn err(s: &mut Session, p: Value) -> String {
    s.execute("inspect.section.curves", &p).unwrap_err().to_string()
}

#[cfg_attr(not(feature = "solidcore"), allow(dead_code))]
fn close(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= rel * want.abs(), "{got} is not {want} to {rel}");
}

#[cfg_attr(not(feature = "solidcore"), allow(dead_code))]
/// The public repro of #10587: its first ten commands (a 150 x 150 square on XZ with four conic
/// rounds, extruded 55 mm). The sketch cut that follows is not needed.
fn conic_rounds() -> Session {
    let mut s = Session::default();
    let script = json!([
        {"command": "sketch.create", "params": {"plane": "XZ"}},
        {"command": "sketch.conic", "params": {"start": [-75, 65], "apex": [-75, 75], "end": [-65, 75], "rho": 0.19}},
        {"command": "sketch.line", "params": {"points": [[-65, 75], [65, 75]]}},
        {"command": "sketch.conic", "params": {"start": [65, 75], "apex": [75, 75], "end": [75, 65], "rho": 0.4}},
        {"command": "sketch.line", "params": {"points": [[75, 65], [75, -65]]}},
        {"command": "sketch.conic", "params": {"start": [75, -65], "apex": [75, -75], "end": [65, -75], "rho": 0.5}},
        {"command": "sketch.line", "params": {"points": [[65, -75], [-65, -75]]}},
        {"command": "sketch.conic", "params": {"start": [-65, -75], "apex": [-75, -75], "end": [-75, -65], "rho": 0.7}},
        {"command": "sketch.line", "params": {"points": [[-75, -65], [-75, 65]]}},
        {"command": "solid.extrude", "params": {"distance": 55, "body_name": "Part"}}
    ]);
    for c in script.as_array().unwrap() {
        run(&mut s, c["command"].as_str().unwrap(), c["params"].clone());
    }
    s
}

#[cfg_attr(not(feature = "solidcore"), allow(dead_code))]
fn plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 5, "base": [0, 0, 0], "operation": "cut", "targets": ["Plate"]}));
    s
}

/// A session with no body: bad input is refused before any body is looked up, in both builds
/// (the stub kernel cannot even make a box).
fn blank() -> Session {
    Session::default()
}

#[cfg(feature = "solidcore")]
fn v3(v: &Value) -> [f64; 3] {
    [v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap()]
}

#[cfg(feature = "solidcore")]
fn near(got: [f64; 3], want: [f64; 3]) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1e-9), "{got:?} is not {want:?}");
}

#[cfg(feature = "solidcore")]
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(feature = "solidcore")]
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The regions of the first body's first plane.
#[cfg_attr(not(feature = "solidcore"), allow(dead_code))]
fn regions(r: &Value) -> &Vec<Value> {
    r["bodies"][0]["planes"][0]["regions"].as_array().unwrap()
}

#[cfg(feature = "solidcore")]
#[test]
fn a_plate_with_a_through_hole_gives_one_region_and_one_hole() {
    let mut s = plate();
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "at": 2.5}]}));
    let regions = regions(&r);
    assert_eq!(regions.len(), 1, "{r}");
    let region = &regions[0];
    let holes = region["holes"].as_array().unwrap();
    assert_eq!(holes.len(), 1, "{r}");
    close(region["area"].as_f64().unwrap(), 800.0 - 9.0 * PI, 1e-9);
    let sweep: f64 = holes[0]["segments"].as_array().unwrap().iter().filter(|g| g["type"] == "arc").map(|g| g["sweep"].as_f64().unwrap().abs()).sum();
    close(sweep, TAU, 1e-9);
    // Each arc's end angle is its start plus its sweep, and a hole runs clockwise.
    for (loop_, dir) in [(&region["outer"], "ccw"), (&holes[0], "cw")] {
        for g in loop_["segments"].as_array().unwrap().iter().filter(|g| g["type"] == "arc") {
            let (a0, a1, sw) = (g["start_angle"].as_f64().unwrap(), g["end_angle"].as_f64().unwrap(), g["sweep"].as_f64().unwrap());
            assert!((a1 - a0 - sw).abs() <= 1e-12, "{g}");
            assert_eq!(g["direction"], dir, "{g}");
        }
    }
    assert!(holes[0]["segments"].as_array().unwrap().iter().any(|g| g["type"] == "arc" && g["direction"] == "cw"), "{r}");
    // Outer loop counter-clockwise, hole clockwise.
    assert!(region["outer"]["signed_area"].as_f64().unwrap() > 0.0 && holes[0]["signed_area"].as_f64().unwrap() < 0.0, "{r}");
    close(region["outer"]["signed_area"].as_f64().unwrap(), 800.0, 1e-9);
    // The frame of the plane, in the world.
    let frame = &r["bodies"][0]["planes"][0]["frame"];
    assert_eq!((frame["origin"].clone(), frame["normal"].clone()), (json!([0.0, 0.0, 2.5]), json!([0.0, 0.0, 1.0])), "{r}");
}

#[cfg(feature = "solidcore")]
#[test]
fn a_tilted_cylinder_gives_one_closed_region() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 40, "base": [0, 0, -20], "body_name": "Rod"}));
    let tilt = 30f64.to_radians();
    let r = run(
        &mut s,
        "inspect.section.curves",
        json!({"bodies": ["Rod"], "planes": [{"plane": {"origin": [0, 0, 0], "normal": [tilt.det_sin(), 0, tilt.det_cos()]}}]}),
    );
    let regions = regions(&r);
    assert_eq!(regions.len(), 1, "{r}");
    assert!(regions[0]["holes"].as_array().unwrap().is_empty(), "{r}");
    close(regions[0]["area"].as_f64().unwrap(), 25.0 * PI / tilt.det_cos(), 1e-6);
}

#[cfg(feature = "solidcore")]
#[test]
fn conic_rounds_give_their_exact_area() {
    let mut s = conic_rounds();
    // The part runs 55 mm from XZ along its normal, +Y (the sketch normal is x × y = X × -Z):
    // y = 20 is inside the part.
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Part"], "planes": [{"plane": "XZ", "at": 20}]}));
    assert_eq!(regions(&r).len(), 1, "{r}");
    close(regions(&r)[0]["area"].as_f64().unwrap(), 22417.8438, 1e-6);
    assert!(regions(&r)[0]["holes"].as_array().unwrap().is_empty());
    // The rounds come out exact, not as chords. Observed from the kernel: the 0.5 round (a parabola,
    // w = 1) as a conic, the others as cubics.
    let segs = regions(&r)[0]["outer"]["segments"].as_array().unwrap();
    assert!(segs.iter().all(|g| ["line", "cubic", "conic"].contains(&g["type"].as_str().unwrap())), "{segs:?}");
    let conics: Vec<f64> = segs.iter().filter(|g| g["type"] == "conic").map(|g| g["w"].as_f64().unwrap()).collect();
    assert!(!conics.is_empty() && conics.iter().all(|w| (w - 1.0).abs() <= 1e-9), "{conics:?}");
    assert!(segs.iter().any(|g| g["type"] == "cubic"), "{segs:?}");
}

#[cfg(feature = "solidcore")]
#[test]
fn a_finer_sample_tolerance_gives_more_points_and_a_polyline_within_it() {
    let mut s = plate();
    let cut = |s: &mut Session, tol: f64| {
        run(s, "inspect.section.curves", json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "at": 2.5}], "sample_tolerance": tol}))
    };
    let (fine, coarse) = (cut(&mut s, 0.001), cut(&mut s, 0.1));
    let count = |r: &Value| -> usize {
        regions(r)[0]["holes"][0]["segments"].as_array().unwrap().iter().map(|g| g["polyline"].as_array().unwrap().len()).sum()
    };
    assert!(count(&fine) > count(&coarse), "{} {}", count(&fine), count(&coarse));
    assert_eq!(fine["sample_tolerance"], 0.001);
    // The contract of `Seg2Geom::polyline(tol)`: the polyline runs from the segment's start to its
    // end, every point is on the segment, and every chord is within `tol` of its arc. The hole is a
    // circle about the origin of radius 3.
    for (r, tol) in [(&fine, 0.001), (&coarse, 0.1)] {
        let mut arcs = 0;
        for g in regions(r)[0]["holes"][0]["segments"].as_array().unwrap().iter().filter(|g| g["type"] == "arc") {
            arcs += 1;
            let (c, rad) = ([g["center"][0].as_f64().unwrap(), g["center"][1].as_f64().unwrap()], g["radius"].as_f64().unwrap());
            close(rad, 3.0, 1e-9);
            let line: Vec<[f64; 2]> = g["polyline"].as_array().unwrap().iter().map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]).collect();
            let at = |angle: f64| [c[0] + rad * angle.det_cos(), c[1] + rad * angle.det_sin()];
            let (first, last) = (at(g["start_angle"].as_f64().unwrap()), at(g["end_angle"].as_f64().unwrap()));
            assert!(line.len() >= 3, "{g}");
            for (got, want) in [(line[0], first), (line[line.len() - 1], last)] {
                assert!((got[0] - want[0]).abs() <= 1e-9 && (got[1] - want[1]).abs() <= 1e-9, "tol {tol}: end {got:?} is not {want:?}");
            }
            let dist = |p: [f64; 2]| (p[0] - c[0]).det_hypot(p[1] - c[1]);
            for p in &line {
                assert!((dist(*p) - rad).abs() <= tol, "tol {tol}: point {p:?} is off the circle");
            }
            for w in line.windows(2) {
                let mid = [(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0];
                assert!(rad - dist(mid) <= tol * (1.0 + 1e-6), "tol {tol}: chord {w:?} strays {} from its arc", rad - dist(mid));
            }
        }
        assert!(arcs > 0, "{r}");
    }
}

#[test]
fn a_sample_tolerance_out_of_range_is_refused_by_name() {
    let mut s = blank();
    for bad in [json!(0.0), json!(1e-7), json!(10.5), json!("fine"), json!(-1)] {
        let e = err(&mut s, json!({"bodies": ["Plate"], "planes": [{"plane": "XY"}], "sample_tolerance": bad}));
        assert!(e.contains("sample_tolerance"), "{bad}: {e}");
    }
}

#[cfg(feature = "solidcore")]
#[test]
fn the_ends_of_the_sample_tolerance_range_are_accepted() {
    let mut s = plate();
    for ok in [1e-6, 10.0] {
        run(&mut s, "inspect.section.curves", json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "at": 1}], "sample_tolerance": ok}));
    }
}

#[cfg(feature = "solidcore")]
#[test]
fn several_planes_give_one_result_each_in_the_order_given() {
    let mut s = plate();
    let r = run(
        &mut s,
        "inspect.section.curves",
        json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "at": 4}, {"plane": "XY", "at": 1}, {"plane": "XY", "at": 9}]}),
    );
    let planes = r["bodies"][0]["planes"].as_array().unwrap();
    let heights: Vec<f64> = planes.iter().map(|p| p["frame"]["origin"][2].as_f64().unwrap()).collect();
    assert_eq!(heights, [4.0, 1.0, 9.0], "{r}");
    assert_eq!(planes.iter().map(|p| p["regions"].as_array().unwrap().len()).collect::<Vec<_>>(), [1, 1, 0], "{r}");
}

#[cfg(feature = "solidcore")]
#[test]
fn a_plane_beside_the_body_gives_no_regions_and_no_error() {
    let mut s = plate();
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "at": 50}]}));
    assert!(regions(&r).is_empty(), "{r}");
}

#[cfg(feature = "solidcore")]
#[test]
fn a_construction_plane_is_read_where_it_stands_now() {
    let mut s = plate();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 2.5, "name": "Mid"}));
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Plate"], "planes": [{"plane": "Mid"}]}));
    close(regions(&r)[0]["area"].as_f64().unwrap(), 800.0 - 9.0 * PI, 1e-9);
}

#[test]
fn bad_input_is_refused_by_name_and_changes_nothing() {
    let mut s = blank();
    s.mark_saved();
    let doc = s.doc.clone();
    let cases = [
        (json!({"bodies": ["Nope"], "planes": [{"plane": "XY"}]}), "Nope"),
        (json!({"bodies": ["Plate"], "planes": [{"plane": {"origin": [0, 0, 0], "normal": [0, 0, 0]}}]}), "normal"),
        (json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "offset": 1e300}]}), "offset"),
        (json!({"bodies": ["Plate"], "planes": [{"plane": "XY"}, {"plane": "XY", "offset": 1, "at": 1}]}), "planes[1]"),
        (json!({"bodies": ["Plate"], "planes": [{"plane": {"normal": "Z"}}]}), "normal"),
        (json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "offset": "far"}]}), "offset"),
        (json!({"bodies": [], "planes": [{"plane": "XY"}]}), "bodies"),
        (json!({"bodies": ["Plate"], "planes": []}), "planes"),
    ];
    for (p, named) in cases {
        let e = err(&mut s, p.clone());
        assert!(e.contains(named), "{p}: {e}");
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && !s.is_dirty());
}

#[cfg(feature = "solidcore")]
#[test]
fn a_mesh_body_is_named_as_not_cut() {
    let dir = std::env::temp_dir().join(format!("solidcraft-section-curves-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let name = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["name"].as_str().unwrap().to_string();
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": [name], "planes": [{"plane": "XY", "at": 5}]}));
    assert!(r["bodies"][0]["planes"][0]["regions"].is_null(), "{r}");
    assert_eq!((&r["unmeasured"][0]["body"], &r["unmeasured"][0]["plane"]), (&json!(name), &json!(0)), "{r}");
    assert!(r["unmeasured"][0]["reason"].as_str().unwrap().contains("mesh body"), "{r}");
}

/// The command reads: the document, the view's section and its hidden planes, and the undo stack
/// are the same before and after.
#[cfg(feature = "solidcore")]
#[test]
fn the_command_changes_nothing() {
    let mut s = plate();
    run(&mut s, "inspect.section", json!({"plane": "XZ", "offset": 3}));
    run(&mut s, "inspect.section", json!({"plane": "YZ", "add": true}));
    run(&mut s, "inspect.section", json!({"hide": 2}));
    s.mark_saved();
    let (doc, section, hidden, undo) = (s.doc.clone(), s.section.clone(), s.section_hidden.clone(), s.undo.len());
    run(&mut s, "inspect.section.curves", json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "at": 2.5}, {"plane": "XZ"}]}));
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "the document was replaced");
    assert_eq!((s.section.clone(), s.section_hidden.clone(), s.undo.len()), (section, hidden, undo));
    assert!(!s.is_dirty());
}

/// The frame of a plane gives the axes the coordinates are in: world = origin + u*x_dir + v*y_dir.
#[cfg(feature = "solidcore")]
#[test]
fn the_frame_carries_the_planes_real_axes() {
    let mut s = plate();
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 5, "name": "Front5"}));
    let r = run(
        &mut s,
        "inspect.section.curves",
        json!({"bodies": ["Plate"], "planes": [{"plane": "XZ"}, {"plane": "Front5"}, {"plane": {"origin": [0, 0, 2.5], "normal": [1, 2, 2]}}]}),
    );
    let frames: Vec<&Value> = r["bodies"][0]["planes"].as_array().unwrap().iter().map(|p| &p["frame"]).collect();
    // XZ: x = +X, y = -Z, normal = +Y.
    near(v3(&frames[0]["x_dir"]), [1.0, 0.0, 0.0]);
    near(v3(&frames[0]["y_dir"]), [0.0, 0.0, -1.0]);
    near(v3(&frames[0]["normal"]), [0.0, 1.0, 0.0]);
    // A construction plane keeps its own axes (here its base's, not a base made from the normal).
    near(v3(&frames[1]["origin"]), [0.0, 5.0, 0.0]);
    near(v3(&frames[1]["x_dir"]), [1.0, 0.0, 0.0]);
    near(v3(&frames[1]["y_dir"]), [0.0, 0.0, -1.0]);
    near(v3(&frames[1]["normal"]), [0.0, 1.0, 0.0]);
    // {origin, normal}: an orthonormal base with x × y = the normal.
    let (x, y, n) = (v3(&frames[2]["x_dir"]), v3(&frames[2]["y_dir"]), v3(&frames[2]["normal"]));
    near(n, [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0]);
    near(cross(x, y), n);
    for (a, b, want) in [(x, x, 1.0), (y, y, 1.0), (x, y, 0.0), (x, n, 0.0), (y, n, 0.0)] {
        assert!((dot(a, b) - want).abs() <= 1e-9, "{a:?} . {b:?}");
    }
}

/// A 2D vertex goes back to the world through the frame, on a box that is not symmetric about
/// anything: x 10 to 50, y 20 to 40, z 30 to 35.
#[cfg(feature = "solidcore")]
#[test]
fn a_vertex_in_the_plane_goes_back_to_a_vertex_of_the_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [10, 20, 30], "length": 40, "width": 20, "height": 5, "body_name": "Box"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 25, "name": "Cut"}));
    let planes = json!([{"plane": "XZ", "at": 25}, {"plane": "Cut"}, {"plane": {"origin": [0, 25, 0], "normal": [0, 1, 0]}}]);
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Box"], "planes": planes}));
    for p in r["bodies"][0]["planes"].as_array().unwrap() {
        let (o, x, y) = (v3(&p["frame"]["origin"]), v3(&p["frame"]["x_dir"]), v3(&p["frame"]["y_dir"]));
        assert_eq!(p["regions"].as_array().unwrap().len(), 1, "{p}");
        let segs = p["regions"][0]["outer"]["segments"].as_array().unwrap();
        assert_eq!(segs.len(), 4, "{p}");
        for g in segs {
            let (u, v) = (g["a"][0].as_f64().unwrap(), g["a"][1].as_f64().unwrap());
            let w = [o[0] + u * x[0] + v * y[0], o[1] + u * x[1] + v * y[1], o[2] + u * x[2] + v * y[2]];
            let corner = [10.0, 50.0].iter().any(|cx| (w[0] - cx).abs() <= 1e-9) && [30.0, 35.0].iter().any(|cz| (w[2] - cz).abs() <= 1e-9);
            assert!(corner && (w[1] - 25.0).abs() <= 1e-9, "{w:?} is not a vertex of the box cut at y = 25: {p}");
        }
    }
}

/// The same plane written the same way cuts where `inspect.section.measure` cuts, in a design in
/// inches: `offset` runs against the normal, and it, `at` and `sample_tolerance` are in the
/// design's unit or an expression.
#[cfg(feature = "solidcore")]
#[test]
fn a_plane_cuts_where_a_measured_section_does_in_the_designs_unit() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-60, -60, -60], "length": 120, "width": 120, "height": 120, "body_name": "Cube"}));
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "5 mm", "name": "Side"}));
    for plane in [
        json!({"plane": "XY", "offset": 0.2}),
        json!({"plane": "XZ", "offset": "3 mm + 0.1 in"}),
        json!({"plane": "YZ", "at": 0.5}),
        json!({"plane": "XZ", "at": "-7 mm"}),
        json!({"plane": "Side", "offset": 0.2}),
        json!({"plane": {"origin": [1, 2, 3], "normal": [0, 0, -4]}, "offset": 0.2}),
    ] {
        let measured = run(&mut s, "inspect.section.measure", plane.clone());
        let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Cube"], "planes": [plane]}));
        let frame = &r["bodies"][0]["planes"][0]["frame"];
        near(v3(&frame["origin"]), v3(&measured["origin"]));
        near(v3(&frame["normal"]), v3(&measured["normal"]));
        close(regions(&r)[0]["area"].as_f64().unwrap(), measured["area_mm2"].as_f64().unwrap(), 1e-9);
    }
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Cube"], "planes": [{"plane": "XY", "offset": 0.2}], "sample_tolerance": 0.01}));
    close(r["bodies"][0]["planes"][0]["frame"]["origin"][2].as_f64().unwrap(), -5.08, 1e-9);
    close(r["sample_tolerance"].as_f64().unwrap(), 0.254, 1e-9);
    let r = run(&mut s, "inspect.section.curves", json!({"bodies": ["Cube"], "planes": [{"plane": "XY"}]}));
    assert_eq!(r["sample_tolerance"], 0.01, "the default is in mm in every design");
}

/// An open body, or a cut the kernel refuses (#41756: a box whose two rounds meet at a corner, at
/// some heights), is listed with its reason, and the other cuts are still given.
#[cfg(feature = "solidcore")]
#[test]
fn a_cut_that_cannot_be_read_loses_no_other() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [110, 0]], "ids": ["l1"]}));
    run(&mut s, "surface.extrude", json!({"curves": ["l1"], "distance": 10, "body_name": "Sheet"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "Rounded"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10], [40, 15, 10]], "radius": 3.3}));
    let r = run(
        &mut s,
        "inspect.section.curves",
        json!({"bodies": ["Sheet", "Rounded"], "planes": [{"plane": "XY", "at": 7.112}, {"plane": "XY", "at": 5}]}),
    );
    let measured = run(&mut s, "inspect.section.measure", json!({"plane": "XY", "at": 7.112, "bodies": ["Rounded"]}));
    // Once the kernel makes this cut, only the sheet's two are left.
    let refused = usize::from(!measured["unmeasured"].as_array().unwrap().is_empty());
    let left: Vec<(&str, u64)> =
        r["unmeasured"].as_array().unwrap().iter().map(|u| (u["body"].as_str().unwrap(), u["plane"].as_u64().unwrap())).collect();
    assert_eq!(left, [("Sheet", 0), ("Sheet", 1), ("Rounded", 0)][..2 + refused], "{r}");
    assert!(r["unmeasured"][0]["reason"].as_str().unwrap().contains("open body"), "{r}");
    let cut = |b: usize, p: usize| &r["bodies"][b]["planes"][p]["regions"];
    assert!(cut(0, 0).is_null() && cut(0, 1).is_null() && cut(1, 0).is_null() == (refused == 1), "{r}");
    close(cut(1, 1)[0]["area"].as_f64().unwrap(), 1200.0, 1e-9);
}

/// A cancelled call ends as cancelled, not as a list of cuts it could not make.
#[cfg(feature = "solidcore")]
#[test]
fn a_cancelled_call_stops_before_its_next_cut() {
    let mut s = plate();
    let p = json!({"bodies": ["Plate"], "planes": [{"plane": "XY", "at": 1}, {"plane": "XY", "at": 2}]});
    run(&mut s, "inspect.section.curves", p.clone());
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let r = stop.within(|| super::section_curves(&mut s, &p));
    assert!(matches!(r, Err(crate::EngineError::Cancelled(_))), "{r:?}");
}

/// A weighted spline's piece is told with its weights. Weights 1, 2, 2, 1 on (0, 0), (10, 10),
/// (20, 10), (30, 0): halfway it is at (15, 60/7).
#[test]
fn a_weighted_piece_is_told_with_its_weights() {
    use cad_values::{MAX_BEZIER_CTRL, Seg2, Vec2};
    let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
    p[..4].copy_from_slice(&[Vec2::ZERO, Vec2::new(10.0, 10.0), Vec2::new(20.0, 10.0), Vec2::new(30.0, 0.0)]);
    w[..4].copy_from_slice(&[1.0, 2.0, 2.0, 1.0]);
    let got = serde_json::to_value(super::section_curves::segment(&Seg2::Rational { n: 3, p, w }, 0.01)).unwrap();
    assert_eq!((&got["type"], &got["degree"]), (&json!("rational"), &json!(3)), "{got}");
    assert_eq!(got["points"], json!([[0.0, 0.0], [10.0, 10.0], [20.0, 10.0], [30.0, 0.0]]));
    assert_eq!(got["weights"], json!([1.0, 2.0, 2.0, 1.0]));
    let line: Vec<[f64; 2]> = serde_json::from_value(got["polyline"].clone()).unwrap();
    assert_eq!((line[0], line[line.len() - 1]), ([0.0, 0.0], [30.0, 0.0]));
    let top = line.iter().map(|q| q[1]).fold(0.0, f64::max);
    assert!((top - 60.0 / 7.0).abs() <= 0.01, "{top}");
}
