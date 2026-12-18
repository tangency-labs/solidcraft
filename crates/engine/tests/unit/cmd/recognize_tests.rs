//! Tests for `inspect.recognize`: the exact `solid.hole` specification of every hole of a body.
//! The expected values are derived by hand from a 60 x 40 x 10 plate from the origin, holes
//! entered on its top face (z = 10) and drilled down (axis [0, 0, -1]).

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
}

fn nums(v: &Value) -> Vec<f64> {
    v.as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default()
}

fn close(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() < 1e-3)
}

fn close_pair(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-3,
        _ => a == b,
    }
}

fn same_nums(a: &Value, b: &Value) -> bool {
    let (a, b) = (nums(a), nums(b));
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn candidates(r: &Value) -> Vec<Value> {
    r["candidates"].as_array().cloned().unwrap_or_default()
}

fn ids(r: &Value) -> Vec<String> {
    candidates(r).iter().map(|c| c["id"].as_str().unwrap_or_default().to_string()).collect()
}

/// The candidate's hole and the re-created one describe the same hole.
fn same_hole(a: &Value, b: &Value) {
    assert!(same_nums(&a["center"], &b["center"]), "{a} {b}");
    assert!(same_nums(&a["axis"], &b["axis"]), "{a} {b}");
    assert!(close_pair(&a["diameter"], &b["diameter"]), "{a} {b}");
    assert!(close_pair(&a["depth"], &b["depth"]), "{a} {b}");
    assert_eq!(a["through"], b["through"], "{a} {b}");
    for k in ["counterbore", "countersink"] {
        let (x, y) = (&a[k], &b[k]);
        if x.is_null() && y.is_null() {
            continue;
        }
        assert!(close_pair(&x["diameter"], &y["diameter"]), "{k}: {a} {b}");
        for f in ["depth", "angle_deg"] {
            if !x[f].is_null() || !y[f].is_null() {
                assert!(close_pair(&x[f], &y[f]), "{k}.{f}: {a} {b}");
            }
        }
    }
}

#[test]
fn a_through_hole_is_recognized_with_its_exact_specification() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    let r = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!((r["total"].as_u64(), r["offset"].as_u64(), r["limit"].as_u64()), (Some(1), Some(0), Some(1000)), "{r}");
    let cs = candidates(&r);
    assert_eq!(cs.len(), 1, "{r}");
    let c = &cs[0];
    assert_eq!(c["id"], "hole:Plate:1", "{c}");
    assert_eq!((&c["kind"], &c["body"]), (&json!("hole"), &json!("Plate")), "{c}");
    assert_eq!(c["spec"]["position"], json!(["15 mm", "20 mm", "10 mm"]), "{c}");
    assert_eq!(nums(&c["spec"]["direction"]), [0.0, 0.0, -1.0], "{c}");
    assert_eq!(c["spec"]["diameter"], "6 mm", "{c}");
    assert!(c["spec"].get("depth").is_none() && c["spec"].get("type").is_none() && c["spec"].get("tip_angle").is_none(), "{c}");
    assert_eq!(nums(&c["hole"]["center"]), [15.0, 20.0, 10.0], "{c}");
    assert!(close(&c["hole"]["depth"], 10.0) && c["hole"]["through"] == true, "{c}");
    assert_eq!(r["groups"][0]["quantity"], 1, "{r}");
    assert_eq!(r["groups"][0]["candidates"], json!(["hole:Plate:1"]), "{r}");

    let state = s.model.state();
    let body = state.body("Plate").unwrap_or_else(|| panic!("no Plate body"));
    let names = solidcraft_doc::naming::face_names(body);
    let faces = c["faces"].as_array().cloned().unwrap_or_default();
    assert!(!faces.is_empty(), "{c}");
    for f in &faces {
        let f = f.as_str().unwrap_or_default();
        assert!(names.iter().any(|n| n.as_str() == f), "face {f} is not one of {names:?}");
    }
}

#[test]
fn the_spec_round_trips_through_solid_hole() {
    // (hole parameters, spec strings that must be present, spec keys that must be absent, through, depth)
    let cases: Vec<(Value, Vec<(&str, &str)>, Vec<&str>, bool, f64)> = vec![
        (json!({"position": [15, 20, 10], "diameter": 6}), vec![], vec!["depth", "type", "tip_angle"], true, 10.0),
        (json!({"position": [15, 20, 10], "diameter": 6, "depth": 5}), vec![("depth", "5 mm")], vec!["type", "tip_angle"], false, 5.0),
        (
            json!({"position": [15, 20, 10], "diameter": 6, "depth": 8, "type": "drilled", "tip_angle": "118 deg"}),
            vec![("type", "drilled"), ("tip_angle", "118 deg"), ("depth", "8 mm")],
            vec![],
            false,
            8.0,
        ),
        (
            json!({"position": [15, 20, 10], "diameter": 6, "depth": 8, "type": "counterbore", "cb_diameter": 10, "cb_depth": 2}),
            vec![("type", "counterbore"), ("cb_diameter", "10 mm"), ("cb_depth", "2 mm"), ("depth", "8 mm")],
            vec![],
            false,
            8.0,
        ),
        (
            json!({"position": [15, 20, 10], "diameter": 6, "type": "countersink", "cs_diameter": 10, "cs_angle": "90 deg"}),
            vec![("type", "countersink"), ("cs_diameter", "10 mm"), ("cs_angle", "90 deg")],
            vec!["depth"],
            true,
            10.0,
        ),
    ];
    for (params, present, absent, through, depth) in cases {
        let mut s = crate::session();
        plate(&mut s);
        run(&mut s, "solid.hole", params);
        let r = run(&mut s, "inspect.recognize", json!({}));
        let cs = candidates(&r);
        assert_eq!(cs.len(), 1, "{r}");
        let c = &cs[0];
        assert_eq!(c["spec"]["position"], json!(["15 mm", "20 mm", "10 mm"]), "{c}");
        assert_eq!(nums(&c["spec"]["direction"]), [0.0, 0.0, -1.0], "{c}");
        assert_eq!(c["spec"]["diameter"], "6 mm", "{c}");
        for (k, want) in present {
            assert_eq!(c["spec"][k].as_str(), Some(want), "{k}: {c}");
        }
        for k in absent {
            assert!(c["spec"].get(k).is_none(), "{k} must be absent: {c}");
        }
        assert_eq!(c["hole"]["through"], through, "{c}");
        assert!(close(&c["hole"]["depth"], depth), "{c}");

        let mut t = crate::session();
        plate(&mut t);
        let mut p = c["spec"].clone();
        p["name"] = json!("Recognized");
        run(&mut t, "solid.hole", p);
        let holes = run(&mut t, "inspect.holes", json!({}))["holes"].as_array().cloned().unwrap_or_default();
        assert_eq!(holes.len(), 1, "{}", json!(holes));
        assert_eq!(holes[0]["source_feature"]["name"], "Recognized", "{}", holes[0]);
        same_hole(&c["hole"], &holes[0]);
    }
}

#[test]
fn paging_slices_the_sorted_candidates_and_ids_stay_stable() {
    let mut s = crate::session();
    plate(&mut s);
    for x in [10, 20, 30, 40, 50] {
        run(&mut s, "solid.hole", json!({"position": [x, 20, 10], "diameter": 4}));
    }
    let all = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(all["total"].as_u64(), Some(5), "{all}");
    assert_eq!(ids(&all), ["hole:Plate:1", "hole:Plate:2", "hole:Plate:3", "hole:Plate:4", "hole:Plate:5"], "{all}");
    assert_eq!(all["groups"][0]["quantity"].as_u64(), Some(5), "{all}");
    assert_eq!(all["groups"][0]["candidates"].as_array().map(Vec::len), Some(5), "{all}");

    let page = run(&mut s, "inspect.recognize", json!({"limit": 2, "offset": 2}));
    assert_eq!((page["total"].as_u64(), page["limit"].as_u64(), page["offset"].as_u64()), (Some(5), Some(2), Some(2)), "{page}");
    assert_eq!(ids(&page), ["hole:Plate:3", "hole:Plate:4"], "{page}");

    let first = run(&mut s, "inspect.recognize", json!({"limit": 2}));
    assert_eq!(ids(&first), ["hole:Plate:1", "hole:Plate:2"], "{first}");
}

#[test]
fn body_kinds_and_limit_are_checked() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    assert_eq!(run(&mut s, "inspect.recognize", json!({"body": "Plate"}))["total"].as_u64(), Some(1));
    assert_eq!(run(&mut s, "inspect.recognize", json!({"kinds": "hole"}))["total"].as_u64(), Some(1));
    assert!(s.execute("inspect.recognize", &json!({"body": "Nope"})).is_err(), "an unknown body is an error");
    assert_eq!(run(&mut s, "inspect.recognize", json!({"kinds": ["fillet"]}))["total"].as_u64(), Some(0), "a holed plate has no round");
    assert!(s.execute("inspect.recognize", &json!({"kinds": ["chamfer"]})).is_err(), "an unknown kind is an error");
    assert!(s.execute("inspect.recognize", &json!({"limit": 0})).is_err(), "limit 0 is an error");
}

#[test]
fn a_straight_round_is_recognized_with_its_exact_specification() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[60, 40, 5]], "radius": 4}));
    let r = run(&mut s, "inspect.recognize", json!({"kinds": ["fillet"]}));
    assert_eq!(r["total"].as_u64(), Some(1), "{r}");
    let cs = candidates(&r);
    assert_eq!(cs.len(), 1, "{r}");
    let c = &cs[0];
    assert_eq!(c["id"], "fillet:Plate:1", "{c}");
    assert_eq!((&c["kind"], &c["body"]), (&json!("fillet"), &json!("Plate")), "{c}");
    assert_eq!(c["spec"]["radius"], "4 mm", "{c}");
    assert!(same_nums(&c["spec"]["edge"], &json!([60.0, 40.0, 5.0])), "{c}");
    assert!(c.get("hole").is_none(), "{c}");
    assert_eq!(r["groups"][0]["quantity"], 1, "{r}");
    assert_eq!(r["groups"][0]["candidates"], json!(["fillet:Plate:1"]), "{r}");
    assert_eq!(r["skipped"].as_array().map(Vec::len), Some(0), "{r}");

    let state = s.model.state();
    let body = state.body("Plate").unwrap_or_else(|| panic!("no Plate body"));
    let names = solidcraft_doc::naming::face_names(body);
    let faces = c["faces"].as_array().cloned().unwrap_or_default();
    assert_eq!(faces.len(), 1, "{c}");
    let f = faces[0].as_str().unwrap_or_default();
    assert!(names.iter().any(|n| n.as_str() == f), "face {f} is not one of {names:?}");

    // The spec's radius and edge point rebuild the round from the sharp box.
    let mut t = crate::session();
    plate(&mut t);
    run(&mut t, "solid.fillet", json!({"edges": [c["spec"]["edge"]], "radius": c["spec"]["radius"]}));
    let vol = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    let expected = 24000.0 - (16.0 - 4.0 * std::f64::consts::PI) * 10.0;
    let (a, b) = (vol(&mut s), vol(&mut t));
    assert!((a - expected).abs() < 1e-3 && (b - expected).abs() < 1e-3, "{a} {b} vs {expected}");
}

#[test]
fn four_rounds_of_one_radius_group_together_and_sort_by_edge() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5], [60, 0, 5], [60, 40, 5], [0, 40, 5]], "radius": 4}));
    let r = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(r["total"].as_u64(), Some(4), "{r}");
    assert_eq!(ids(&r), ["fillet:Plate:1", "fillet:Plate:2", "fillet:Plate:3", "fillet:Plate:4"], "{r}");
    let cs = candidates(&r);
    for (c, want) in cs.iter().zip([[0.0, 0.0, 5.0], [0.0, 40.0, 5.0], [60.0, 0.0, 5.0], [60.0, 40.0, 5.0]]) {
        assert!(same_nums(&c["spec"]["edge"], &json!(want)), "{c}");
        assert_eq!(c["spec"]["radius"], "4 mm", "{c}");
    }
    let groups = r["groups"].as_array().cloned().unwrap_or_default();
    assert_eq!(groups.len(), 1, "{r}");
    assert_eq!(groups[0]["quantity"].as_u64(), Some(4), "{r}");
    assert_eq!(groups[0]["spec"]["radius"], "4 mm", "{r}");
    assert_eq!(groups[0]["candidates"].as_array().map(Vec::len), Some(4), "{r}");
}

#[test]
fn a_round_along_a_curved_edge_is_skipped_not_recognized() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 10, "base": [30, 20, 10], "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[35, 20, 20]], "radius": 1}));
    let r = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(r["total"].as_u64(), Some(0), "{r}");
    let skipped = r["skipped"].as_array().cloned().unwrap_or_default();
    assert_eq!(skipped.len(), 1, "{r}");
    assert_eq!(skipped[0]["kind"], "fillet", "{r}");
    let reason = skipped[0]["reason"].as_str().unwrap_or_default().to_lowercase();
    assert!(reason.contains("torus") || reason.contains("curved"), "{r}");
    assert!(!skipped[0]["faces"].as_array().map(Vec::is_empty).unwrap_or(true), "{r}");
}

#[test]
fn kinds_select_holes_or_fillets() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    run(&mut s, "solid.fillet", json!({"edges": [[60, 40, 5]], "radius": 4}));
    let all = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(ids(&all), ["hole:Plate:1", "fillet:Plate:1"], "{all}");
    let holes = run(&mut s, "inspect.recognize", json!({"kinds": ["hole"]}));
    assert_eq!(ids(&holes), ["hole:Plate:1"], "{holes}");
    let fillets = run(&mut s, "inspect.recognize", json!({"kinds": ["fillet"]}));
    assert_eq!(ids(&fillets), ["fillet:Plate:1"], "{fillets}");
    let groups = all["groups"].as_array().cloned().unwrap_or_default();
    assert_eq!(groups.len(), 2, "{all}");
}

#[test]
fn cylinders_that_are_not_rounds_have_no_fillet_candidate() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 10, "base": [30, 20, 10], "operation": "join", "targets": ["Plate"]}));
    let boss = run(&mut s, "inspect.recognize", json!({"kinds": ["fillet"]}));
    assert_eq!(boss["total"].as_u64(), Some(0), "{boss}");
    assert!(boss["skipped"].as_array().is_some_and(Vec::is_empty), "{boss}");
}

#[test]
fn a_plain_body_a_boss_and_a_slot_have_no_hole_candidate() {
    let mut s = crate::session();
    plate(&mut s);
    let plain = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(plain["total"].as_u64(), Some(0), "{plain}");
    assert!(candidates(&plain).is_empty(), "{plain}");

    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 10, "base": [30, 20, 10], "operation": "join", "targets": ["Plate"]}));
    let boss = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(boss["total"].as_u64(), Some(0), "{boss}");
    assert!(candidates(&boss).is_empty(), "{boss}");

    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.box", json!({"corner": [20, 17, 0], "length": 20, "width": 6, "height": 10, "operation": "cut", "targets": ["Plate"]}));
    let slot = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(slot["total"].as_u64(), Some(0), "{slot}");
    assert!(candidates(&slot).is_empty(), "{slot}");
}

#[test]
fn a_modeled_thread_is_skipped_not_recognized() {
    let mut s = crate::session();
    plate(&mut s);
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 3.3, "height": 10, "base": [15, 20, 0], "operation": "cut", "targets": ["Plate"], "name": "Drill"}),
    );
    run(&mut s, "solid.thread", json!({"face": [16.65, 20, 5], "designation": "M4x0.7", "modeled": true}));
    let r = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(r["total"].as_u64(), Some(0), "{r}");
    let skipped = r["skipped"].as_array().cloned().unwrap_or_default();
    assert_eq!(skipped.len(), 1, "{r}");
    let reason = skipped[0]["reason"].as_str().unwrap_or_default().to_lowercase();
    assert!(reason.contains("modeled thread"), "{r}");
}

#[test]
fn the_same_call_twice_gives_the_same_reply_and_changes_nothing() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 6, "depth": 4, "type": "drilled", "tip_angle": "118 deg"}));
    let before = s.doc.features.len();
    let a = run(&mut s, "inspect.recognize", json!({}));
    let b = run(&mut s, "inspect.recognize", json!({}));
    assert_eq!(a, b);
    assert_eq!(s.doc.features.len(), before);
}

#[test]
fn a_hundred_hole_step_plate_is_recognized_in_time() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/plate_100_holes.step");
    let mut s = crate::session();
    let start = std::time::Instant::now();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let r = run(&mut s, "inspect.recognize", json!({}));
    let elapsed = start.elapsed();
    assert!(elapsed < std::time::Duration::from_secs(10), "{elapsed:?} for the import and the recognition");
    let cs = candidates(&r);
    let count = |kind: &str| cs.iter().filter(|c| c["kind"] == kind).count();
    assert_eq!((count("hole"), count("fillet")), (100, 4), "{r}");
    assert_eq!(r["total"].as_u64(), Some(104), "{r}");
}
