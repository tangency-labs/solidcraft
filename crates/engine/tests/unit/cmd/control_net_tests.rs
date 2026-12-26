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

/// The face an isocurve pick names is decided on the exact faces, not the display meshes. A point
/// exactly on the lens's curved wall is picked beside a copy of the lens moved a hair out along
/// the wall's normal, so close that a mesh pick could take the copy's wall; the copy's wall does
/// not hold the point. The curves are the lens's.
///
/// Test change (port, c19, D58): main stages the copy where its display mesh is nearer the point
/// than the lens's own (the point lies off the lens's triangles by their sag, and the copy is
/// moved half that out), and asserts that premise. On the port picks are decided on the exact
/// faces (decision 58): `appearance::nearest_face` reads the exact wall, so the point's "sag" is
/// 0 (1e-14) and a nearer mesh cannot be staged. The user expectation is tested directly: the
/// copy is moved 1e-4 mm out (well inside a display mesh's sag at this size), it lies that near
/// the point, and the pick still names the lens.
#[test]
fn an_isocurve_pick_on_a_curved_face_names_its_own_body_not_a_nearer_mesh() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lens sketch"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8]], "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "body_name": "Lens"}));
    // A point on the wall between the fit points (60, 0) and (70, 8), and the wall's outward
    // normal there.
    let (on, out) = {
        let world = s.model.state();
        let b = world.body("Lens").unwrap();
        let wall = solidcraft_doc::appearance::one_face_at(b, solidcraft_values::Vec3::new(70.0, 8.0, 10.0)).unwrap();
        let q = [63.0, 6.0, 10.0];
        let c = b.body.closest_to_point(&[wall], &[], q).unwrap().unwrap();
        let n = [q[0] - c.to[0], q[1] - c.to[1], q[2] - c.to[2]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let on = solidcraft_values::Vec3::new(c.to[0], c.to[1], c.to[2]);
        (on, [n[0] / len, n[1] / len, n[2] / len])
    };
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "operation": "new", "body_name": "Shadow"}));
    let shift = 1e-4;
    run(&mut s, "solid.move", json!({"bodies": ["Shadow"], "translate": [out[0] * shift, out[1] * shift, out[2] * shift]}));
    {
        let world = s.model.state();
        let near = |name: &str| solidcraft_doc::appearance::nearest_face(world.body(name).unwrap(), on).unwrap().0;
        assert!(near("Lens") < 1e-9, "the point is on the lens's wall: {}", near("Lens"));
        assert!((near("Shadow") - shift).abs() < 1e-6, "the copy's wall is a hair from the point: {}", near("Shadow"));
    }
    let r = run(&mut s, "inspect.isocurve", json!({"faces": [[on.x, on.y, on.z]]}));
    assert_eq!(r["faces"][0]["body"], json!("Lens"), "{r}");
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

/// The body a point picks is decided on the exact faces, not the display meshes. A point exactly
/// on the lens's curved wall is picked beside a copy of the lens moved a hair out along the wall's
/// normal; the copy's wall does not hold the point. The net read is the lens's.
///
/// Test change (r45): decision 58, as for the isocurve pick above. Main moves the copy by half the
/// sag of the lens's display triangles at the point, so that the copy's mesh is the nearer; here
/// `appearance::nearest_face` reads the exact wall, whose distance to a point on it is 0, so there is
/// no nearer mesh to stage. The copy is moved 1e-4 mm, well inside a display mesh's sag at this size.
#[test]
fn a_point_on_a_curved_face_reads_the_net_of_its_own_body_not_of_a_nearer_mesh() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lens sketch"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8]], "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "body_name": "Lens"}));
    // A point on the wall between the fit points (60, 0) and (70, 8), and the wall's outward
    // normal there (the kernel's own).
    let (on, out) = {
        let world = s.model.state();
        let b = world.body("Lens").unwrap();
        let wall = solidcraft_doc::appearance::one_face_at(b, solidcraft_values::Vec3::new(70.0, 8.0, 10.0)).unwrap();
        let c = b.body.closest_to_point(&[wall], &[], [63.0, 6.0, 10.0]).unwrap().unwrap();
        let on = solidcraft_values::Vec3::new(c.to[0], c.to[1], c.to[2]);
        (on, b.body.face_normal_at(wall, on).unwrap().unwrap())
    };
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "operation": "new", "body_name": "Shadow"}));
    let shift = 1e-4;
    run(&mut s, "solid.move", json!({"bodies": ["Shadow"], "translate": [out.x * shift, out.y * shift, out.z * shift]}));
    {
        let world = s.model.state();
        let near = |name: &str| solidcraft_doc::appearance::nearest_face(world.body(name).unwrap(), on).unwrap().0;
        assert!(near("Lens") < 1e-9, "the point is on the lens's wall: {}", near("Lens"));
        assert!((near("Shadow") - shift).abs() < 1e-6, "the copy's wall is a hair from the point: {}", near("Shadow"));
    }
    let r = run(&mut s, "model.control_net", json!({"face": [on.x, on.y, on.z]}));
    assert_eq!(r["body"], json!("Lens"), "{r}");
    run(&mut s, "inspect.control_net", json!({"faces": [[on.x, on.y, on.z]]}));
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Lens"]);
}

/// A point on a curved wall a hair from a planar cap is read as the wall again, as it was when the
/// net was shown: the exact wall holds the point, whatever face the display mesh puts nearest it. The
/// shown net stayed in the reply and the overlay, and a second `add` of the same point kept the
/// first pick.
///
/// Test change (r45): decision 58. Main takes the point a quarter of the wall's display sag below the
/// cap; here the distance to a face is the exact wall's, so there is no sag to read. The point is
/// 2.5e-5 mm below the cap, nearer than the wall's triangles can be trusted at this size, and on
/// the wall, both of which are asserted.
#[test]
fn a_net_shown_on_a_curved_wall_near_a_cap_is_still_shown_when_read_again() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lens sketch"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8]], "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Lens sketch", "distance": 20, "body_name": "Lens"}));
    let near = {
        let world = s.model.state();
        let b = world.body("Lens").unwrap();
        let wall = solidcraft_doc::appearance::one_face_at(b, solidcraft_values::Vec3::new(70.0, 8.0, 10.0)).unwrap();
        let c = b.body.closest_to_point(&[wall], &[], [63.0, 6.0, 20.0 - 2.5e-5]).unwrap().unwrap();
        assert!((c.to[2] - (20.0 - 2.5e-5)).abs() < 1e-9, "a hair below the cap: {:?}", c.to);
        let on = solidcraft_values::Vec3::new(c.to[0], c.to[1], c.to[2]);
        let off = solidcraft_doc::appearance::nearest_face(b, on).unwrap().0;
        assert!(off < 1e-9, "on the wall: {off}");
        on
    };
    let r = run(&mut s, "inspect.control_net", json!({"faces": [[near.x, near.y, near.z]]}));
    assert_eq!(r["nets"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(s.control_net_overlay().len(), 1, "the net is drawn as it was picked");
    let again = run(&mut s, "inspect.control_net", json!({"faces": [[near.x, near.y, near.z]], "add": true}));
    assert_eq!(again["nets"].as_array().map(Vec::len), Some(1), "a face picked again is shown once: {again}");
    assert_eq!(s.control_nets.len(), 1);
}
