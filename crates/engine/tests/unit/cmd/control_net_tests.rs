use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;
use crate::status_items::{StatusId, StatusSetting};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn error(s: &mut Session, id: &str, p: Value) -> String {
    match s.execute(id, &p) {
        Ok(v) => panic!("{id} {p} should fail: {v}"),
        Err(e) => e.to_string(),
    }
}

/// A cubic through four control points in the XY plane, extruded 20 up as a surface body
/// `Sheet`: one face, ruled, whose net is the curve's four points at z = 0 and z = 20.
fn sheet(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    let r = run(s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}));
    let spline = r["curves"][0].clone();
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"distance": 20, "curves": [spline], "body_name": "Sheet"}));
}

fn n(v: &Value) -> usize {
    v.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(usize::MAX)
}

/// The extruded cubic's net: 4 by 2 points (the cubic along one direction, the straight run along
/// the other), clamped knots whose ends repeat degree + 1 times, every point where the sketch put
/// it, untrimmed and so editable; the same face by a point on it, by its index and by its name,
/// and in the component's frame, which is the world's with no components placed.
#[test]
fn an_extruded_cubic_reads_its_net_counts_knots_and_points() {
    let mut s = crate::session();
    sheet(&mut s);
    let r = run(&mut s, "model.control_net", json!({"body": "Sheet", "face": {"index": 0}}));
    assert_eq!((r["version"].as_u64(), r["body"].as_str(), n(&r["face"])), (Some(1), Some("Sheet"), 0), "{r}");
    assert_eq!((r["frame"].as_str(), r["surface"].as_str()), (Some("world"), Some("spline")), "{r}");
    let (cu, cv) = (n(&r["count"]["u"]), n(&r["count"]["v"]));
    let (du, dv) = (n(&r["degree"]["u"]), n(&r["degree"]["v"]));
    assert!(((cu, cv, du, dv) == (4, 2, 3, 1)) || ((cu, cv, du, dv) == (2, 4, 1, 3)), "{r}");
    for (dir, count, degree) in [("u", cu, du), ("v", cv, dv)] {
        assert_eq!(r["knots"][dir].as_array().map(Vec::len), Some(count + degree + 1), "{dir}: {r}");
        let distinct = r["distinct_knots"][dir].as_array().cloned().unwrap_or_default();
        let ends = [distinct.first(), distinct.last()].map(|k| k.map(|k| n(&k["multiplicity"])));
        assert_eq!(ends, [Some(degree + 1); 2], "clamped {dir}: {r}");
        let total: usize = distinct.iter().map(|k| n(&k["multiplicity"])).sum();
        assert_eq!(total, count + degree + 1, "{dir}: {r}");
        assert_eq!((r["clamped"][dir].as_bool(), r["periodic"][dir].as_bool()), (Some(true), Some(false)), "{dir}: {r}");
        assert_eq!(r["domain"][dir].as_array().map(Vec::len), Some(2), "{r}");
    }
    let rows = r["control_points"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), cu, "row i holds the points of u index i: {r}");
    assert!(rows.iter().all(|row| row.as_array().map(Vec::len) == Some(cv)), "{r}");
    let points: Vec<[f64; 3]> =
        rows.iter().flat_map(|row| row.as_array().cloned().unwrap_or_default()).filter_map(|p| serde_json::from_value(p).ok()).collect();
    for [x, y] in [[0.0, 0.0], [10.0, 10.0], [20.0, -10.0], [30.0, 0.0]] {
        for z in [0.0, 20.0] {
            assert!(points.iter().any(|p| (p[0] - x).abs() < 1e-9 && (p[1] - y).abs() < 1e-9 && (p[2] - z).abs() < 1e-9), "[{x}, {y}, {z}] in {r}");
        }
    }
    assert!(r["weights"].is_null() && r["ties"] == json!([]), "{r}");
    assert_eq!((r["trimmed"].as_bool(), &r["editable"]), (Some(false), &json!({"ok": true})), "{r}");
    assert!(r["same_sense"].is_boolean(), "a shell uses the face: {r}");

    // The same face picked by a point on it (the cubic starts at the origin), by its name, and in
    // the component's frame.
    let mut same = |p: Value| {
        let mut other = run(&mut s, "model.control_net", p);
        other["frame"] = r["frame"].clone();
        assert_eq!(other, r);
    };
    same(json!({"face": [0, 0, 10]}));
    same(json!({"face": [0, 0, 10], "body": "Sheet", "frame": "component"}));
    if let Some(name) = r["face_name"].as_str() {
        same(json!({"face": {"name": name}}));
    }
}

/// Planes, a body with no such face, an index without a body, a point on nothing: each is
/// refused with its reason, in the glossary's words, and nothing panics.
#[test]
fn faces_with_no_net_and_hostile_picks_are_refused() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let e = error(&mut s, "model.control_net", json!({"body": "Box", "face": {"index": 0}}));
    assert!(e.contains("plane") && e.contains("control net") && !e.contains("pole"), "{e}");
    let e = error(&mut s, "model.control_net", json!({"face": [5, 5, 10]}));
    assert!(e.contains("plane"), "{e}");
    let e = error(&mut s, "inspect.control_net", json!({"faces": [[5, 5, 10]]}));
    assert!(e.contains("plane"), "{e}");
    assert!(s.control_nets.is_empty(), "a refused pick shows nothing");
    assert!(error(&mut s, "model.control_net", json!({"body": "Box", "face": {"index": 6}})).contains("no face 6"));
    assert!(error(&mut s, "model.control_net", json!({"body": "Box", "face": {"index": u64::MAX}})).contains("no face"));
    assert!(error(&mut s, "model.control_net", json!({"face": {"index": 0}})).contains("needs `body`"));
    assert!(error(&mut s, "model.control_net", json!({"face": [500, 500, 500]})).contains("no face there"));
    assert!(error(&mut s, "model.control_net", json!({"body": "Nope", "face": [5, 5, 10]})).contains("Nope"));
    let (long, many) = ("x".repeat(100_000), vec![[5, 5, 10]; 101]);
    for hostile in [
        json!({}),
        json!({"face": null}),
        json!({"face": "Box"}),
        json!({"face": [1, 2]}),
        json!({"face": [1e308, -1e308, 1e308]}),
        json!({"face": {"index": -1}}),
        json!({"face": {"index": 1.5}}),
        json!({"face": {"index": 0, "name": "x"}}),
        json!({"face": {"name": ""}}),
        json!({"face": {"name": long}}),
        json!({"face": {"name": 5}}),
        json!({"face": {}}),
        json!({"face": [5, 5, 10], "frame": "local"}),
        json!({"face": [5, 5, 10], "body": 5}),
        json!([1, 2, 3]),
    ] {
        error(&mut s, "model.control_net", hostile);
    }
    for hostile in [
        json!({}),
        json!({"faces": []}),
        json!({"faces": null}),
        json!({"faces": [[1, 2]]}),
        json!({"faces": many}),
        json!({"faces": [[5, 5, 10]], "show": "x"}),
        json!({"faces": [[5, 5, 10]], "show": {"knot_lines": true}}),
        json!({"faces": [[5, 5, 10]], "show": {"points": 3}}),
        json!({"faces": [[5, 5, 10]], "add": "x"}),
        json!({"clear": 1}),
    ] {
        error(&mut s, "inspect.control_net", hostile);
    }
}

/// A spline face with a hole cut through it is trimmed on its surface: its net reads (the whole
/// surface's), and an edit of it would not take the face.
#[test]
fn a_trimmed_spline_face_reads_but_is_not_editable() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 8], [40, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [28, -10, 15], "axis": "Y", "operation": "cut"}));
    let r = run(&mut s, "model.control_net", json!({"face": [28, 6.7, 5]}));
    assert_eq!(r["surface"].as_str(), Some("spline"), "{r}");
    assert_eq!(r["trimmed"].as_bool(), Some(true), "{r}");
    assert_eq!(r["editable"], json!({"ok": false, "reason": "trimmed"}), "{r}");
    let shown = run(&mut s, "inspect.control_net", json!({"faces": [[28, 6.7, 5]]}));
    assert_eq!(n(&shown["nets"][0]["count"]["u"]), n(&r["count"]["u"]), "{shown}");
}

/// Shown, the net draws rows × (cols − 1) + cols × (rows − 1) polygon lines and a marker per
/// point; `show` leaves either out, `add` keeps the nets shown (a face again once), and the status
/// row shows it until `clear` ends it.
#[test]
fn a_shown_net_draws_its_polygon_and_points_until_cleared() {
    let mut s = crate::session();
    sheet(&mut s);
    let r = run(&mut s, "inspect.control_net", json!({"faces": [[0, 0, 10]]}));
    let net = &r["nets"][0];
    let (rows, cols) = (n(&net["count"]["u"]), n(&net["count"]["v"]));
    assert_eq!(rows * cols, 8, "{r}");
    assert_eq!(n(&net["drawn_segments"]), rows * (cols - 1) + cols * (rows - 1), "{r}");
    assert_eq!((n(&net["drawn_segments"]), n(&net["drawn_points"])), (10, 8), "{r}");
    let overlay = s.control_net_overlay();
    assert_eq!(overlay.len(), 1);
    assert_eq!(overlay.first().map(|o| (o.segments.len(), o.points.len())), Some((10, 8)));
    let status = s.status_items().into_iter().find(|i| i.id == StatusId::ControlNet);
    assert_eq!(status.map(|i| (i.setting, i.clear.command)), Some((StatusSetting::ControlNet { face_count: 1 }, "inspect.control_net".into())));
    assert!(s.newest_status_item(&[StatusId::ControlNet]).is_some());

    let r = run(&mut s, "inspect.control_net", json!({"faces": [[0, 0, 10]], "show": {"points": false}, "add": true}));
    assert_eq!(r["nets"].as_array().map(Vec::len), Some(1), "a face again is shown once: {r}");
    assert_eq!((n(&r["nets"][0]["drawn_segments"]), n(&r["nets"][0]["drawn_points"])), (10, 0), "{r}");
    let r = run(&mut s, "inspect.control_net", json!({"faces": [[0, 0, 10]], "show": {"polygon": false}}));
    assert_eq!((n(&r["nets"][0]["drawn_segments"]), n(&r["nets"][0]["drawn_points"])), (0, 8), "{r}");

    // A view keeps its own nets.
    let view = s.inspect();
    let r = run(&mut s, "inspect.control_net", json!({"clear": true}));
    assert_eq!(r, json!({"analysis": "control_net", "cleared": true}));
    assert!(s.control_nets.is_empty() && s.control_net_overlay().is_empty());
    assert!(s.status_items().iter().all(|i| i.id != StatusId::ControlNet));
    s.set_inspect(view);
    assert_eq!(s.control_net_overlay().len(), 1);

    // A hidden body draws no net; the design and its undo history are untouched throughout.
    run(&mut s, "browser.visibility", json!({"visible": false, "items": ["Sheet"]}));
    assert!(s.control_net_overlay().is_empty());
}

/// The control net shows beside the analyses that are on one at a time: turning one of them on
/// leaves it, and it leaves them.
#[test]
fn control_nets_show_beside_the_other_analyses() {
    let mut s = crate::session();
    sheet(&mut s);
    run(&mut s, "inspect.isocurve", json!({"faces": [[0, 0, 10]]}));
    run(&mut s, "inspect.control_net", json!({"faces": [[0, 0, 10]]}));
    assert_eq!((s.isocurves.len(), s.control_nets.len()), (1, 1));
    run(&mut s, "inspect.zebra", json!({}));
    assert_eq!(s.control_nets.len(), 1, "the net stays");
    let ids: Vec<StatusId> = s.status_items().into_iter().map(|i| i.id).collect();
    assert!(ids.contains(&StatusId::SurfaceAnalysis) && ids.contains(&StatusId::ControlNet), "{ids:?}");
}

/// A sheet extruded 20 up from a control-point spline in the XY plane, named `name`.
fn sheet_through(s: &mut Session, points: Value, name: &str) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    let r = run(s, "sketch.spline.control_point", json!({ "points": points }));
    let spline = r["curves"][0].clone();
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"distance": 20, "curves": [spline], "body_name": name}));
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// The extruded cubic's net is clean: its points are evenly spread, no two lines run close, and
/// a Bézier has no inner knot to remove. The tolerance is the print preset unless asked; the
/// design is untouched.
#[test]
fn a_clean_net_checks_with_no_findings() {
    let mut s = crate::session();
    sheet(&mut s);
    let r = run(&mut s, "inspect.control_net_check", json!({"face": [0, 0, 10]}));
    assert_eq!((r["version"].as_u64(), r["body"].as_str()), (Some(1), Some("Sheet")), "{r}");
    assert_eq!(r["findings"], json!([]), "{r}");
    assert_eq!((r["skipped"].clone(), r["near_truncated"].as_bool()), (json!([]), Some(false)), "{r}");
    assert_eq!(r["tolerance"], json!({"mm": 0.2, "preset": "print"}), "{r}");
    assert_eq!(n(&r["net"]["count"]["u"]) * n(&r["net"]["count"]["v"]), 8, "{r}");
    let t = &r["thresholds"];
    assert!(num(&t["typical_spacing_mm"]) > 0.0, "{r}");
    assert!((num(&t["near_mm"]) - 0.05 * num(&t["typical_spacing_mm"])).abs() < 1e-12, "{r}");
    assert!((num(&t["crease_gap_mm"]) - 0.25 * num(&t["typical_spacing_mm"])).abs() < 1e-12, "{r}");
    let machine = run(&mut s, "inspect.control_net_check", json!({"face": [0, 0, 10], "preset": "machine"}));
    assert_eq!(machine["tolerance"], json!({"mm": 0.05, "preset": "machine"}), "{machine}");
    let typed = run(&mut s, "inspect.control_net_check", json!({"face": {"index": 0}, "body": "Sheet", "tolerance_mm": 0.1}));
    assert_eq!(typed["tolerance"], json!({"mm": 0.1, "preset": null}), "{typed}");
}

/// Two control points of the spline 0.02 apart are a pair at both ends of the extrusion: the
/// pair's indices, its distance, its midpoint in the world and how far joining it moves the
/// surface (half the distance, inside both presets). The ids stay the same on a second call.
#[test]
fn two_points_0_02_apart_are_found_with_stable_ids() {
    let mut s = crate::session();
    sheet_through(&mut s, json!([[0, 0], [10, 10], [10.02, 10], [30, 0]]), "Slip");
    let r = run(&mut s, "inspect.control_net_check", json!({"face": [0, 0, 10], "preset": "machine"}));
    let near: Vec<&Value> = r["findings"].as_array().into_iter().flatten().filter(|f| f["kind"] == "near_coincident").collect();
    assert_eq!(near.len(), 2, "{r}");
    for f in &near {
        assert!((num(&f["distance_mm"]) - 0.02).abs() < 1e-9, "{f}");
        assert!((num(&f["join_moves_at_most_mm"]) - 0.01).abs() < 1e-9, "{f}");
        assert_eq!(f["within_tolerance"].as_bool(), Some(true), "{f}");
        let at = &f["at"];
        assert!((num(&at[0]) - 10.01).abs() < 1e-9 && (num(&at[1]) - 10.0).abs() < 1e-9, "{f}");
        assert!(num(&at[2]).abs() < 1e-9 || (num(&at[2]) - 20.0).abs() < 1e-9, "{f}");
        assert!(f["id"].as_str().is_some_and(|id| id.starts_with("near_coincident:")), "{f}");
    }
    assert!(r["findings"].as_array().into_iter().flatten().all(|f| f["kind"] != "uneven_crease"), "two points across: no run: {r}");
    let again = run(&mut s, "inspect.control_net_check", json!({"face": [0, 0, 10], "preset": "machine"}));
    assert_eq!(again["findings"], r["findings"]);
}

/// Bad tolerances, both a preset and a typed one, faces with no net and hostile picks are each
/// refused with their reason, and nothing panics.
#[test]
fn a_control_net_check_refuses_bad_tolerances_and_faces() {
    let mut s = crate::session();
    sheet(&mut s);
    let e = error(&mut s, "inspect.control_net_check", json!({"face": [0, 0, 10], "preset": "print", "tolerance_mm": 0.1}));
    assert!(e.contains("not both"), "{e}");
    for bad in [json!("fine"), json!(1), json!(true)] {
        let e = error(&mut s, "inspect.control_net_check", json!({"face": [0, 0, 10], "preset": bad}));
        assert!(e.contains("print") && e.contains("machine"), "{e}");
    }
    for bad in [json!(0), json!(-1), json!(100.5), json!(1e308), json!("0.2"), json!([0.2])] {
        let e = error(&mut s, "inspect.control_net_check", json!({"face": [0, 0, 10], "tolerance_mm": bad}));
        assert!(e.contains("tolerance_mm"), "{e}");
    }
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let e = error(&mut s, "inspect.control_net_check", json!({"body": "Box", "face": {"index": 0}}));
    assert!(e.contains("plane") && e.contains("control net"), "{e}");
    assert!(error(&mut s, "inspect.control_net_check", json!({"body": "Box", "face": {"index": 6}})).contains("no face 6"));
    assert!(error(&mut s, "inspect.control_net_check", json!({"face": [500, 500, 500]})).contains("no face there"));
    for hostile in [
        json!({}),
        json!({"face": null}),
        json!({"face": [1, 2]}),
        json!({"face": [1e308, -1e308, 1e308]}),
        json!({"face": {"index": -1}}),
        json!({"face": {"index": 0}}),
        json!({"face": {"name": ""}}),
        json!({"face": [0, 0, 10], "body": 5}),
        json!({"face": [0, 0, 10], "tolerance_mm": null, "preset": null, "extra": 1}),
        json!([1, 2, 3]),
    ] {
        let _ = s.execute("inspect.control_net_check", &hostile);
    }
}

/// A shown net follows its body's rename, and a deleted body's net is neither drawn nor counted in
/// the status pill, which goes away with it.
#[test]
fn a_shown_net_follows_a_rename_and_leaves_the_count_with_its_body() {
    let mut s = crate::session();
    sheet(&mut s);
    run(&mut s, "inspect.control_net", json!({"faces": [[0, 0, 10]]}));
    run(&mut s, "body.rename", json!({"body": "Sheet", "name": "Panel"}));
    assert_eq!(s.control_net_overlay().len(), 1, "the net follows the rename");
    let status = s.status_items().into_iter().find(|i| i.id == StatusId::ControlNet);
    assert_eq!(status.map(|i| i.setting), Some(StatusSetting::ControlNet { face_count: 1 }));

    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body("Sheet").is_none() && s.model.state().body("Panel").is_none());
    assert!(s.control_net_overlay().is_empty());
    assert!(s.status_items().iter().all(|i| i.id != StatusId::ControlNet), "no pill for a deleted body's face");
}

/// The control points of `Sheet`'s face, flat, as `model.control_net` reads them.
fn net_points(s: &mut Session) -> Vec<[f64; 3]> {
    let r = run(s, "model.control_net", json!({"body": "Sheet", "face": {"index": 0}}));
    let rows = r["control_points"].as_array().cloned().unwrap_or_default();
    rows.iter().flat_map(|row| row.as_array().cloned().unwrap_or_default()).filter_map(|p| serde_json::from_value(p).ok()).collect()
}

fn holds(points: &[[f64; 3]], want: [f64; 3]) -> bool {
    points.iter().any(|p| p.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9))
}

/// The extruded cubic's net index of its second point (the one at [10, 10]): which of u and v
/// runs along the cubic, as the kernel laid the net out.
fn second_line(s: &mut Session) -> Value {
    let r = run(s, "model.control_net", json!({"body": "Sheet", "face": {"index": 0}}));
    if n(&r["count"]["u"]) == 4 { json!({"kind": "rows", "rows": [1]}) } else { json!({"kind": "columns", "columns": [1]}) }
}

/// #26034 step 3: moving the cubic's second control line by an offset moves both its points (at
/// z = 0 and z = 20) and nothing else; the move is a timeline feature, undone in one step, saved
/// in the design and run again when it reopens; an offset that names a parameter follows it when
/// the parameter changes.
#[test]
fn moved_control_points_are_a_feature_that_reruns_on_rebuild() {
    let mut s = crate::session();
    sheet(&mut s);
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "5 mm"}));
    let line = second_line(&mut s);
    let before = net_points(&mut s);
    let report = run(&mut s, "surface.move_control_points", json!({"body": "Sheet", "face": [0, 0, 10], "points": line, "offset": [0, "lift", 0]}));
    assert_eq!(report["body"], "Sheet");
    assert_eq!(report["face"], 0);
    assert_eq!(report["moved_points"], 2);
    assert!((num(&report["largest_move_mm"]) - 5.0).abs() < 1e-9);
    assert_eq!(report["changed_faces"], json!([0]));
    let moved = net_points(&mut s);
    assert_eq!(moved.len(), before.len());
    for z in [0.0, 20.0] {
        assert!(holds(&moved, [10.0, 15.0, z]) && !holds(&moved, [10.0, 10.0, z]), "{moved:?}");
        for [x, y] in [[0.0, 0.0], [20.0, -10.0], [30.0, 0.0]] {
            assert!(holds(&moved, [x, y, z]), "[{x}, {y}, {z}] stays: {moved:?}");
        }
    }
    let saved = s.doc.to_json();
    assert!(saved.contains("surface_move_control_points"), "the design saves the move");

    // a parameter the offset names moves the points again on rebuild
    run(&mut s, "parameters.change", json!({"name": "lift", "expression": "8 mm"}));
    let lifted = net_points(&mut s);
    assert!(holds(&lifted, [10.0, 18.0, 0.0]) && holds(&lifted, [10.0, 18.0, 20.0]), "{lifted:?}");

    // reopened, the design runs the move again
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(net_points(&mut again), lifted, "reopened");

    // one undo step back to the parameter's change, two to before the move
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(net_points(&mut s), moved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(net_points(&mut s), before);
}

/// A command at root picks the displayed sheet, then replays in its definition's frame.
#[test]
fn all_face_selectors_move_a_placed_sheet_in_its_own_frame() {
    let mut s = crate::session();
    let c = run(&mut s, "component.create", json!({"name": "Panel"}));
    sheet(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": c["occurrence"], "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [100, 0, 0]}));
    let net = run(&mut s, "model.control_net", json!({"body": "Sheet", "face": {"index": 0}}));
    let line = second_line(&mut s);
    assert!(net["face_name"].is_string(), "{net}");
    for face in [json!([100, 0, 10]), json!({"name": net["face_name"]}), json!({"index": 0})] {
        run(&mut s, "surface.move_control_points", json!({"body": "Sheet", "face": face, "points": line, "offset": [0, 5, 0]}));
        assert!(holds(&net_points(&mut s), [110.0, 15.0, 0.0]));
        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(holds(&net_points(&mut reopened), [110.0, 15.0, 0.0]));
        run(&mut s, "edit.undo", json!({}));
    }
}

/// A falloff of one step moves the picked point by the whole offset and its neighbours by part
/// of it, and the points past the radius not at all.
#[test]
fn a_falloff_moves_the_neighbours_by_part_of_the_offset() {
    let mut s = crate::session();
    sheet(&mut s);
    let r = run(&mut s, "model.control_net", json!({"body": "Sheet", "face": {"index": 0}}));
    let cubic_is_u = n(&r["count"]["u"]) == 4;
    let at = |cubic: u32, straight: u32| if cubic_is_u { json!([cubic, straight]) } else { json!([straight, cubic]) };
    let points = json!({"kind": "points", "points": [at(1, 0)]});
    run(
        &mut s,
        "surface.move_control_points",
        json!({"body": "Sheet", "face": [0, 0, 10], "points": points, "offset": [0, 0, -4], "falloff": {"radius": 1, "shape": "linear"}}),
    );
    let moved = net_points(&mut s);
    assert!(holds(&moved, [10.0, 10.0, -4.0]), "the pick moves the whole offset: {moved:?}");
    // its neighbours one step away (along the cubic and across) move by part of it
    let part = |x: f64, y: f64, z: f64| moved.iter().any(|p| (p[0] - x).abs() < 1e-9 && (p[1] - y).abs() < 1e-9 && p[2] < z && p[2] > z - 4.0);
    assert!(part(0.0, 0.0, 0.0) && part(20.0, -10.0, 0.0) && part(10.0, 10.0, 20.0), "{moved:?}");
    assert!(holds(&moved, [30.0, 0.0, 0.0]) && holds(&moved, [30.0, 0.0, 20.0]), "two steps away stays: {moved:?}");
}

/// A plane has no net to edit; picks past the net, an empty pick, a turned-round region, a
/// falloff past its limit and offsets that are not three lengths are each refused, and nothing is
/// added to the timeline.
#[test]
fn moves_the_net_cannot_take_are_refused() {
    let mut s = crate::session();
    sheet(&mut s);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box", "corner": [100, 0, 0]}));
    let features = s.doc.features.len();
    let e = error(
        &mut s,
        "surface.move_control_points",
        json!({"body": "Box", "face": [105, 5, 10], "points": {"kind": "rows", "rows": [0]}, "offset": [0, 0, 1]}),
    );
    assert!(e.contains("plane"), "{e}");
    let e = error(
        &mut s,
        "surface.move_control_points",
        json!({"body": "Sheet", "face": [0, 0, 10], "points": {"kind": "points", "points": [[9, 0]]}, "offset": [0, 0, 1]}),
    );
    assert!(e.contains("[9, 0]") && e.contains("past"), "{e}");
    let mut base = json!({"body": "Sheet", "face": [0, 0, 10], "points": {"kind": "rows", "rows": [0]}, "offset": [0, 0, 1]});
    for (key, hostile) in [
        ("points", json!({"kind": "rows", "rows": []})),
        ("points", json!({"kind": "region", "u": [1, 0], "v": [0, 0]})),
        ("points", json!({"kind": "lasso"})),
        ("points", json!({"kind": "points", "points": [[-1, 0]]})),
        ("points", Value::Null),
        ("offset", json!([0, 0])),
        ("offset", json!([0, 0, "nope"])),
        ("offset", json!([0, 0, 1e300])),
        ("offset", json!("up")),
        ("falloff", json!({"radius": 5000})),
        ("falloff", json!({"radius": 1, "shape": "spiky"})),
        ("face", json!([500, 500, 500])),
        ("body", json!("Nope")),
    ] {
        let mut p = base.clone();
        p[key] = hostile;
        error(&mut s, "surface.move_control_points", p);
    }
    base["body"] = Value::Null;
    // A point can locate a face without a body, but an index is local to one body.
    base["face"] = json!({"index": 0});
    error(&mut s, "surface.move_control_points", base);
    assert_eq!(s.doc.features.len(), features, "a refused move adds nothing");
}
