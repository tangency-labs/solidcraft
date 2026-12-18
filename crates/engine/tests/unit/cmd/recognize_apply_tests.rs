//! Tests for `import.recognize`: turning offered hole candidates into ordinary
//! `DeleteFace` + `Hole` features. Expected values are derived by hand from a 60 x 40 x 10
//! plate from the origin, holes entered on its top face (z = 10) and drilled down.

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
}

fn holes(s: &mut Session) -> Vec<Value> {
    run(s, "inspect.holes", json!({}))["holes"].as_array().cloned().unwrap_or_default()
}

fn measure(s: &mut Session) -> (f64, f64) {
    let m = run(s, "inspect.measure", json!({}))["total"].clone();
    (m["volume_mm3"].as_f64().unwrap_or(f64::NAN), m["area_mm2"].as_f64().unwrap_or(f64::NAN))
}

fn features(s: &Session) -> usize {
    s.doc.features.len()
}

fn nums(v: &Value) -> Vec<f64> {
    v.as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default()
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

fn by_x(hs: &[Value], x: f64) -> &Value {
    hs.iter()
        .find(|h| h["center"].as_array().is_some_and(|c| c[0].as_f64().is_some_and(|v| (v - x).abs() < 1e-6)))
        .unwrap_or_else(|| panic!("no hole at x = {x}: {}", json!(hs)))
}

fn applied(r: &Value) -> Vec<Value> {
    r["applied"].as_array().cloned().unwrap_or_default()
}

fn applied_ids(r: &Value) -> Vec<String> {
    applied(r).iter().map(|a| a["id"].as_str().unwrap_or_default().to_string()).collect()
}

fn skipped_len(r: &Value) -> usize {
    r["skipped"].as_array().map(Vec::len).unwrap_or(0)
}

fn relative(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= b.abs().max(1.0) * tol
}

fn recognize_id(s: &mut Session) -> String {
    run(s, "inspect.recognize", json!({}))["candidates"][0]["id"].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_through_hole_becomes_a_delete_face_and_a_hole_atomically() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    let before_holes = holes(&mut s);
    let (vol, area) = measure(&mut s);
    let undo = s.undo.len();
    let feature_count = features(&s);
    let id = recognize_id(&mut s);

    let r = run(&mut s, "import.recognize", json!({}));
    let ap = applied(&r);
    assert_eq!(ap.len(), 1, "{r}");
    assert_eq!(ap[0]["id"], id);
    assert_eq!(ap[0]["body"], "Plate");
    assert!(ap[0]["feature"].is_u64(), "the new Hole feature id: {r}");
    assert_eq!(skipped_len(&r), 0, "{r}");
    assert_eq!(r["unchanged"], false, "{r}");
    assert_eq!(r["total"].as_u64(), Some(1), "{r}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");

    assert_eq!(features(&s), feature_count + 2, "one DeleteFace and one Hole");
    let after_holes = holes(&mut s);
    assert_eq!(after_holes.len(), 1, "{}", json!(after_holes));
    same_hole(&before_holes[0], &after_holes[0]);
    let (vol2, area2) = measure(&mut s);
    assert!(relative(vol2, vol, 1e-6) && relative(area2, area, 1e-6), "{vol} {vol2} {area} {area2}");
}

#[test]
fn every_hole_shape_survives_recognition() {
    let cases = vec![
        json!({"position": [15, 20, 10], "diameter": 6, "depth": 5}),
        json!({"position": [15, 20, 10], "diameter": 6, "depth": 8, "type": "drilled", "tip_angle": "118 deg"}),
        json!({"position": [15, 20, 10], "diameter": 6, "depth": 8, "type": "counterbore", "cb_diameter": 10, "cb_depth": 2}),
        json!({"position": [15, 20, 10], "diameter": 6, "type": "countersink", "cs_diameter": 10, "cs_angle": "90 deg"}),
    ];
    for params in cases {
        let mut s = crate::session();
        plate(&mut s);
        run(&mut s, "solid.hole", params.clone());
        let before = holes(&mut s);
        assert_eq!(before.len(), 1, "{}", json!(before));
        let (vol, _) = measure(&mut s);
        let id = recognize_id(&mut s);

        let r = run(&mut s, "import.recognize", json!({}));
        assert_eq!(applied_ids(&r), [id], "{params}: {r}");
        assert_eq!(skipped_len(&r), 0, "{r}");
        let after = holes(&mut s);
        assert_eq!(after.len(), 1, "{params}: {}", json!(after));
        same_hole(&before[0], &after[0]);
        let (vol2, _) = measure(&mut s);
        assert!(relative(vol2, vol, 1e-3), "{params}: {vol} {vol2}");
    }
}

#[test]
fn only_the_named_candidates_are_turned_into_features() {
    let mut s = crate::session();
    plate(&mut s);
    for x in [10, 20, 30, 40, 50] {
        run(&mut s, "solid.hole", json!({"position": [x, 20, 10], "diameter": 4}));
    }
    let before = holes(&mut s);
    assert_eq!(before.len(), 5);
    let feature_count = features(&s);

    let r = run(&mut s, "import.recognize", json!({"candidates": ["hole:Plate:2", "hole:Plate:4"]}));
    assert_eq!(applied_ids(&r), ["hole:Plate:2", "hole:Plate:4"], "{r}");
    assert_eq!(skipped_len(&r), 0, "{r}");
    assert_eq!(features(&s), feature_count + 3, "one DeleteFace and two Holes");

    let after = holes(&mut s);
    assert_eq!(after.len(), 5, "{}", json!(after));
    for x in [10.0, 30.0, 50.0] {
        same_hole(by_x(&before, x), by_x(&after, x));
    }
}

#[test]
fn an_empty_candidate_list_changes_nothing() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    let feature_count = features(&s);
    let r = run(&mut s, "import.recognize", json!({"candidates": []}));
    assert!(applied(&r).is_empty(), "{r}");
    assert_eq!(skipped_len(&r), 0, "{r}");
    assert_eq!(r["unchanged"], true, "{r}");
    assert_eq!(features(&s), feature_count);
}

#[test]
fn a_stale_candidate_id_is_an_error_that_changes_nothing() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    let feature_count = features(&s);
    let before = holes(&mut s);
    let undo = s.undo.len();
    assert!(s.execute("import.recognize", &json!({"candidates": ["hole:Plate:99"]})).is_err());
    assert_eq!(features(&s), feature_count);
    assert_eq!(s.undo.len(), undo);
    let after = holes(&mut s);
    assert_eq!(after.len(), before.len());
    same_hole(&before[0], &after[0]);
}

#[test]
fn an_unsupported_kind_and_an_unknown_body_are_errors() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    let feature_count = features(&s);
    assert!(s.execute("import.recognize", &json!({"kinds": ["chamfer"]})).is_err(), "an unknown kind is an error");
    assert!(s.execute("import.recognize", &json!({"body": "Nope"})).is_err(), "an unknown body is an error");
    let nothing = run(&mut s, "import.recognize", json!({"kinds": ["fillet"]}));
    assert_eq!(nothing["unchanged"], true, "a holed plate has no round to apply: {nothing}");
    assert_eq!(features(&s), feature_count);
}

#[test]
fn a_plain_plate_has_nothing_to_apply() {
    let mut s = crate::session();
    plate(&mut s);
    let feature_count = features(&s);
    let r = run(&mut s, "import.recognize", json!({}));
    assert!(applied(&r).is_empty(), "{r}");
    assert!(r["skipped"].as_array().is_some_and(Vec::is_empty), "{r}");
    assert_eq!(r["unchanged"], true, "{r}");
    assert_eq!(features(&s), feature_count);
}

#[test]
fn applying_twice_reapplies_the_same_holes_without_error() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    let first = run(&mut s, "import.recognize", json!({}));
    assert_eq!(applied_ids(&first), ["hole:Plate:1"], "{first}");
    let after_first = holes(&mut s);
    assert_eq!(after_first.len(), 1);

    let second = run(&mut s, "import.recognize", json!({}));
    assert_eq!(applied_ids(&second), ["hole:Plate:1"], "{second}");
    let after_second = holes(&mut s);
    assert_eq!(after_second.len(), 1, "{}", json!(after_second));
    same_hole(&after_first[0], &after_second[0]);
}

#[test]
fn the_same_design_recognizes_to_the_same_reply() {
    let build = |s: &mut Session| {
        plate(s);
        run(s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
        run(s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 6, "depth": 4, "type": "drilled", "tip_angle": "118 deg"}));
    };
    let mut a = crate::session();
    build(&mut a);
    let ra = run(&mut a, "import.recognize", json!({}));
    let ha = holes(&mut a);

    let mut b = crate::session();
    build(&mut b);
    let rb = run(&mut b, "import.recognize", json!({}));
    let hb = holes(&mut b);

    assert_eq!(applied_ids(&ra), applied_ids(&rb), "{ra} {rb}");
    assert_eq!(ha.len(), 2);
    assert_eq!(hb.len(), 2);
    for (x, y) in ha.iter().zip(&hb) {
        same_hole(x, y);
    }
}

#[test]
fn editing_a_recognized_hole_changes_only_that_hole() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 6}));
    let before = holes(&mut s);
    let r = run(&mut s, "import.recognize", json!({"candidates": ["hole:Plate:1"]}));
    let feature = applied(&r)[0]["feature"].as_u64().unwrap_or_else(|| panic!("no feature id: {r}"));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    let v0 = volume(&mut s);

    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(feature)
        && let solidcraft_doc::FeatureKind::Hole { diameter, .. } = &mut f.kind
    {
        *diameter = "8 mm".into();
    }
    s.refresh();

    let after = holes(&mut s);
    assert_eq!(after.len(), 2, "{}", json!(after));
    let edited = by_x(&after, 15.0);
    assert!(close_pair(&edited["diameter"], &json!(8.0)), "{edited}");
    same_hole(by_x(&before, 45.0), by_x(&after, 45.0));
    let v1 = volume(&mut s);
    let lost = 70.0 * std::f64::consts::PI;
    assert!((v0 - v1 - lost).abs() < 1e-3, "{v0} {v1}: expected to lose {lost}");
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

#[test]
fn a_round_becomes_a_delete_face_and_a_fillet_atomically() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[60, 40, 5]], "radius": 4}));
    let (vol, area) = measure(&mut s);
    let expected = 24000.0 - (16.0 - 4.0 * std::f64::consts::PI) * 10.0;
    assert!((vol - expected).abs() < 1e-3, "{vol} vs {expected}");
    let undo = s.undo.len();
    let feature_count = features(&s);
    let id = run(&mut s, "inspect.recognize", json!({"kinds": ["fillet"]}))["candidates"][0]["id"].as_str().unwrap_or_default().to_string();
    assert_eq!(id, "fillet:Plate:1");

    let r = run(&mut s, "import.recognize", json!({"kinds": ["fillet"]}));
    let ap = applied(&r);
    assert_eq!(ap.len(), 1, "{r}");
    assert_eq!(ap[0]["id"], "fillet:Plate:1");
    assert_eq!(ap[0]["body"], "Plate");
    assert!(ap[0]["feature"].is_u64(), "the new Fillet feature id: {r}");
    assert_eq!(skipped_len(&r), 0, "{r}");
    assert_eq!(r["total"].as_u64(), Some(1), "{r}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert_eq!(features(&s), feature_count + 2, "one DeleteFace and one Fillet");

    let (vol2, area2) = measure(&mut s);
    assert!(relative(vol2, vol, 1e-6) && relative(area2, area, 1e-6), "{vol} {vol2} {area} {area2}");
    assert!(s.doc.features.last().is_some_and(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Fillet { .. })), "the last feature is a Fillet");
}

#[test]
fn editing_a_recognized_fillet_changes_only_that_fillet() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[60, 0, 5], [60, 40, 5]], "radius": 4}));
    let r = run(&mut s, "import.recognize", json!({"kinds": ["fillet"]}));
    assert_eq!(applied_ids(&r), ["fillet:Plate:1", "fillet:Plate:2"], "{r}");
    let v0 = total_volume(&mut s);
    let edited_id = applied(&r)[1]["feature"].as_u64().unwrap_or_else(|| panic!("no feature: {r}"));
    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(edited_id)
        && let solidcraft_doc::FeatureKind::Fillet { radius, .. } = &mut f.kind
    {
        *radius = "2 mm".into();
    }
    s.refresh();
    let v1 = total_volume(&mut s);
    let gained = 120.0 - 30.0 * std::f64::consts::PI;
    assert!((v1 - v0 - gained).abs() < 1e-2, "{v0} {v1}: expected to gain {gained}");
    let after = run(&mut s, "inspect.recognize", json!({"kinds": ["fillet"]}));
    let cs = after["candidates"].as_array().cloned().unwrap_or_default();
    assert_eq!(cs.len(), 2, "{after}");
    let mut radii: Vec<String> = cs.iter().map(|c| c["spec"]["radius"].as_str().unwrap_or_default().to_string()).collect();
    radii.sort();
    assert_eq!(radii, ["2 mm", "4 mm"], "{after}");
}

#[test]
fn holes_and_fillets_apply_together_in_one_step() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6}));
    run(&mut s, "solid.fillet", json!({"edges": [[60, 40, 5]], "radius": 4}));
    let (vol, area) = measure(&mut s);
    let undo = s.undo.len();
    let feature_count = features(&s);
    let r = run(&mut s, "import.recognize", json!({}));
    assert_eq!(applied_ids(&r), ["hole:Plate:1", "fillet:Plate:1"], "{r}");
    assert_eq!(skipped_len(&r), 0, "{r}");
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(features(&s), feature_count + 3, "one DeleteFace, one Hole and one Fillet");
    let (vol2, area2) = measure(&mut s);
    assert!(relative(vol2, vol, 1e-6) && relative(area2, area, 1e-6), "{vol} {vol2} {area} {area2}");
    let hs = holes(&mut s);
    assert_eq!(hs.len(), 1, "{}", json!(hs));
    let rounds = run(&mut s, "inspect.recognize", json!({"kinds": ["fillet"]}));
    assert_eq!(rounds["total"].as_u64(), Some(1), "{rounds}");
}
