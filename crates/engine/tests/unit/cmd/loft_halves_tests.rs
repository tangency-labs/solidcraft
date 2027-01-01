//! Which of two equally long curves a surface loft cuts in half where an open section has fewer than
//! another (#38790, #39427): a new loft (`steady_halves`) always the last, so one moved by a hair is
//! the same surface, and a loft saved before the one the rounding of their lengths says, as it did.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use solidcraft_doc::{Document, FeatureKind};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn area(s: &mut Session, body: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["area_mm2"].as_f64().unwrap()
}

fn steady(s: &Session, loft: &str) -> bool {
    match s.doc.find_feature(loft).unwrap().kind {
        FeatureKind::SurfaceLoft { steady_halves, .. } => steady_halves,
        _ => panic!("{loft} is a surface loft"),
    }
}

/// The design as a version before the mark saved it.
fn unmarked(s: &Session) -> Session {
    let mut doc = Document::clone(&s.doc);
    for f in &mut doc.features {
        if let FeatureKind::SurfaceLoft { steady_halves, .. } = &mut f.kind {
            *steady_halves = false;
        }
    }
    let json = doc.to_json();
    assert!(!json.contains("steady_halves"), "off, the mark is not in the file");
    Session::new(Document::from_json(&json).unwrap())
}

/// Whether the areas are one surface's.
fn alike(areas: &[f64]) -> bool {
    areas.iter().all(|a| (a - areas[0]).abs() < 1e-6 * areas[0])
}

/// A connector moved by a billionth of its curve gives the same loft (#38790). B's line right of the
/// connector is cut in half to match the other sections, then one of its two halves again: they are
/// equally long, and the rounding of their lengths used to choose, so this loft jumped between
/// 2694.12 and 2702.08 mm2. Saved by such a version, it still does.
#[test]
fn a_loft_connector_moved_by_a_hair_does_not_change_the_surface() {
    let drawn = [
        ("sketch.create3d", json!({"name": "A"})),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[0, 0.455, -2.922], [29.5592, 0.31166666666666665, 10.412974876601503], [-16.1232, 0.24000000000000002, 10.412974876601503], [13.436, 0.025, 1.413]]}),
        ),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[13.436, 0.025, 1.413], [33.6386, 0.31633333333333336, 14.305391354352054], [2.416400000000001, 0.462, 14.305391354352054], [22.619, 0.899, -3.195]]}),
        ),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[22.619, 0.899, -3.195], [50.23780000000001, 0.42, 6.182048748942723], [7.554199999999998, 0.1805, 6.182048748942723], [35.173, -0.538, -3.363]]}),
        ),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[35.173, -0.538, -3.363], [59.775600000000004, -0.069, 4.967948937983397], [21.753400000000003, 0.16549999999999998, 4.967948937983397], [46.356, 0.869, 2.173]]}),
        ),
        ("sketch.finish", json!({})),
        ("sketch.create3d", json!({"name": "B"})),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[0, 19.175, -3.185], [26.461600000000004, 19.832333333333334, 8.540854865158119], [-14.4336, 20.161, 8.540854865158119], [12.028, 21.147, -3.243]]}),
        ),
        ("sketch.line3d", json!({"points": [[12.028, 21.1467, -3.243], [25.282, 21.053, -0.094]]})),
        ("sketch.finish", json!({})),
        ("sketch.create3d", json!({"name": "C"})),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[0, 40.688, 0.779], [18.2754, 40.288333333333334, 15.749234174571992], [-9.9684, 40.088499999999996, 15.749234174571992], [8.307, 39.489, -0.352]]}),
        ),
        ("sketch.line3d", json!({"points": [[8.307, 39.489, -0.352], [20.612, 40.245, -3.028]]})),
        ("sketch.line3d", json!({"points": [[20.612299999999998, 40.245, -3.028], [32.802, 39.927, -3.718]]})),
        ("sketch.line3d", json!({"points": [[32.802, 39.927, -3.718], [41.255, 41.686, 1.994]]})),
        ("sketch.finish", json!({})),
    ];
    let curves = |n: usize| (1..=n).map(|i| format!("w{i}")).collect::<Vec<_>>();
    let sections = json!([
        {"sketch": "A", "curves": curves(4)}, {"sketch": "B", "curves": curves(2)}, {"sketch": "C", "curves": curves(4)}
    ]);
    let cases = [0.0, 1e-9, -1e-9, 1e-7];
    let pairs = crate::run_parallel(cases.len(), |i| {
        let by = cases[i];
        let mut s = Session::default();
        for (command, params) in &drawn {
            run(&mut s, command, params.clone());
        }
        let connector = json!([{"curve": "w2", "at": 0.989 + by}, {"curve": "w2", "at": 0.141 + by}, {"curve": "w3", "at": 0.22 + by}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "connectors": [connector], "body_name": "L"}));
        let mut u = unmarked(&s);
        std::thread::scope(|sc| {
            let h = sc.spawn(|| area(&mut u, "L"));
            let n = area(&mut s, "L");
            (n, h.join().unwrap())
        })
    });
    let (new, saved): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
    assert!(alike(&new), "{new:?}");
    assert!((saved[0] - 2694.12).abs() < 0.01, "a saved loft keeps its shape: {saved:?}");
    assert!(!alike(&saved), "it still falls to the rounding: {saved:?}");
}

/// The sketches of #39427, moved by `by` along X: a line, an arc and a line, and three splines.
fn moved(by: f64) -> Session {
    let drawn = [
        ("sketch.create3d", json!({"name": "A"})),
        ("sketch.line3d", json!({"points": [[0, -1.979, 3.584], [11.837, 1.57, -3.916]]})),
        ("sketch.finish", json!({})),
        ("sketch.create3d", json!({"name": "B"})),
        (
            "sketch.arc3d",
            json!({"start": [0, 18.909, -1.837], "through": [4.379, 19.75359617456111, 1.754727338474635], "end": [8.758, 19.411, 0.923]}),
        ),
        ("sketch.line3d", json!({"points": [[8.758, 19.411, 0.923], [21.71, 20.99, 3.099]]})),
        ("sketch.finish", json!({})),
        ("sketch.create3d", json!({"name": "C"})),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[0, 38.448, 0.032], [2.2409999999999997, 40.62707253655874, 2.4657767389008205], [5.228999999999999, 40.62707253655874, -1.5342232610991793], [7.47, 41.558, 2.862]]}),
        ),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[7.47, 41.558, 2.862], [11.3235, 39.61484346005014, 0.20640695577364965], [16.4615, 39.61484346005014, -3.79359304422635], [20.315, 39.403, -3.211]]}),
        ),
        (
            "sketch.spline3d.control_point",
            json!({"points": [[20.315, 39.403, -3.211], [22.1462, 39.02192390814711, -1.0262414319753321], [24.5878, 39.02192390814711, -5.026241431975333], [26.419, 38.654, 1.392]]}),
        ),
        ("sketch.finish", json!({})),
    ];
    let mut s = Session::default();
    for (command, mut params) in drawn {
        for key in ["start", "through", "end"] {
            if let Some(x) = params.get_mut(key).and_then(|p| p.get_mut(0)) {
                *x = json!(x.as_f64().unwrap() + by);
            }
        }
        for p in params.get_mut("points").and_then(Value::as_array_mut).into_iter().flatten() {
            p[0] = json!(p[0].as_f64().unwrap() + by);
        }
        run(&mut s, command, params);
    }
    s
}

fn sections() -> Value {
    json!([{"sketch": "A", "curves": ["w1"]}, {"sketch": "B", "curves": ["w1", "w2"]}, {"sketch": "C", "curves": ["w1", "w2", "w3"]}])
}

/// The same without connectors (#39427): sketches moved by a hundred-millionth of a millimetre used
/// to give 928.64 mm2 in place of 918.65, whichever way its walls face.
#[test]
fn a_loft_moved_by_a_hair_does_not_change_the_surface() {
    let cases = [(true, 0.0), (true, 1e-8), (true, -1e-8), (false, 0.0), (false, 1e-8), (false, -1e-8)];
    let results = crate::run_parallel(cases.len(), |i| {
        let (faced, by) = cases[i];
        let mut s = moved(by);
        run(&mut s, "surface.loft", json!({"sections": sections(), "faced": faced, "body_name": "L"}));
        (area(&mut s, "L"), area(&mut unmarked(&s), "L"))
    });
    for (idx, faced) in [(0, true), (3, false)] {
        let (new, saved): (Vec<_>, Vec<_>) = results[idx..idx + 3].iter().copied().unzip();
        assert!(alike(&new), "faced {faced}: {new:?}");
        assert!((saved[0] - 918.65).abs() < 0.01 && (saved[1] - 928.64).abs() < 0.01, "a saved loft keeps its shape: {saved:?}");
    }
}

/// A loft saved before keeps its cut through a redefine and an edit, and the same loft made again is
/// a new one.
#[test]
fn a_saved_loft_keeps_its_cut_through_every_edit() {
    let mut s = moved(1e-8);
    run(&mut s, "surface.loft", json!({"sections": sections(), "body_name": "L", "name": "Loft"}));
    assert!(steady(&s, "Loft"));
    let mut s = unmarked(&s);
    let was = area(&mut s, "L");
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"continuity": ["g1", "g0"]}}));
    assert!(!steady(&s, "Loft"));
    let params = json!({"sections": sections(), "continuity": ["g0", "g0"], "body_name": "L", "name": "Loft"});
    run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params}));
    assert!(!steady(&s, "Loft"));
    let now = area(&mut s, "L");
    assert!((now - was).abs() < 1e-9 * was, "{now}, it was {was}");
    run(&mut s, "surface.loft", json!({"sections": sections(), "body_name": "Fresh", "name": "Fresh loft"}));
    assert!(steady(&s, "Fresh loft"));
    let fresh = area(&mut s, "Fresh");
    assert!((fresh - was).abs() > 1.0, "a loft made again has the new cut: {fresh}, {was}");
}

/// Planar sections as 3D ones: a line lofted to three, wherever a hair moves them.
#[test]
fn a_loft_through_planar_sketches_moved_by_a_hair_does_not_change_the_surface() {
    let mut areas = Vec::new();
    for by in [0.0, 1e-9, -1e-9, 1e-8, -1e-8, 3e-8] {
        let mut s = Session::default();
        for (name, z, points) in [("A", 0.0, vec![[0.37, 0.11], [17.3, 5.7]]), ("B", 20.0, vec![[0.0, 3.1], [4.0, 9.3], [11.0, 6.2], [19.0, 12.4]])] {
            run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
            let points: Vec<_> = points.iter().map(|[x, y]| [x + by, *y]).collect();
            let ids: Vec<_> = (1..points.len()).map(|i| format!("s{i}")).collect();
            run(&mut s, "sketch.line", json!({"points": points, "ids": ids}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(
            &mut s,
            "surface.loft",
            json!({"sections": [{"sketch": "A", "curves": ["s1"]}, {"sketch": "B", "curves": ["s1", "s2", "s3"]}], "body_name": "L"}),
        );
        areas.push(area(&mut s, "L"));
    }
    assert!(alike(&areas), "{areas:?}");
}
