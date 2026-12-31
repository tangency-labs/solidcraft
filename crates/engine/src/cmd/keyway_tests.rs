//! Tests of `keyway.insert`, which adds one Keyway feature to the History.
//!
//! The cut bodies are checked against closed-form analytical volumes:
//! - square-end or through keyseat of width `b = 2a` and depth `t1` in a shaft of radius `r`: removed section area
//!   `A_shaft = a * sqrt(r^2 - a^2) + r^2 * asin(a / r) - 2a(r - t1)`, times `length`;
//! - rounded-end keyseat (Form A): straight stretch `length - b` of `A_shaft`, plus two semicircular ends of radius
//!   `a` intersecting the shaft cylinder (integrated to machine precision over `theta` in `0..pi/2`);
//! - one open end and one rounded end (`open_start` / `open_end`): straight stretch `length - a` plus half of the
//!   two-end volume;
//! - through hub keyway of width `b = 2a` and depth `t2` in a bore of radius `r`: removed section area
//!   `A_hub = 2a(r + t2) - a * sqrt(r^2 - a^2) - r^2 * asin(a / r)`, times hub length.
//!
//! Faces are verified by their lasting names, parametric diameter updates verify both `auto` re-sizing and named-size
//! warnings, a keyed bore is verified to remain a single hole in `inspect.hole_stacks`, edits go through
//! `timeline.redefine`, suppress, delete, undo and save/reopen, and refusals and hostile parameters leave the design
//! unchanged without panicking.

use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::FeatureKind;
use solidcraft_doc::keyway::{HubFit, KeyEnds};
use solidcraft_kernel::PointClass;

use crate::{EngineError, Session};

const CMD: &str = "keyway.insert";

// ---------------------------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------------------------

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn with(mut p: Value, changes: Value) -> Value {
    for (k, v) in changes.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    p
}

/// The words of the command's refusal of `p`, after checking that the refusal left the design as it was.
fn refused(s: &mut Session, p: Value) -> String {
    let (doc, undo, features) = (s.doc.clone(), s.undo.len(), s.doc.features.len());
    let words = match s.execute(CMD, &p) {
        Err(EngineError::BadParams { msg, .. } | EngineError::Other(msg)) => msg,
        other => panic!("{p}: expected a refusal, got {other:?}"),
    };
    assert!(Arc::ptr_eq(&s.doc, &doc), "{p}: the refusal changed the design");
    assert_eq!((s.undo.len(), s.doc.features.len()), (undo, features), "{p}");
    assert!(!words.trim().is_empty(), "{p}: a refusal without words");
    words
}

fn feature_of(r: &Value) -> u64 {
    r["feature"].as_u64().unwrap_or_else(|| panic!("no feature in {r}"))
}

fn last_keyway(s: &Session) -> &FeatureKind {
    let f = s.doc.features.last().unwrap_or_else(|| panic!("the design has no feature"));
    assert!(matches!(f.kind, FeatureKind::Keyway { .. }), "the last feature is not a Keyway: {:?}", f.kind);
    &f.kind
}

fn notes(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone()).map(|w| format!("{}: {w}", r.name))).collect()
}

fn measure(s: &mut Session, name: &str) -> Value {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().and_then(|all| all.iter().find(|b| b["name"] == name)).cloned().unwrap_or_else(|| panic!("no body {name}: {m}"))
}

fn volume(s: &mut Session, name: &str) -> f64 {
    let b = measure(s, name);
    assert_eq!(b["closed"], json!(true), "{name} is not closed: {b}");
    b["volume_mm3"].as_f64().unwrap_or_else(|| panic!("{name} has no volume: {b}"))
}

fn assert_close(what: &str, got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-5 * want.abs().max(1.0), "{what}: {got}, expected {want}");
}

#[derive(Debug)]
struct Face {
    name: String,
}

fn faces(s: &mut Session, body: &str) -> Vec<Face> {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"]
        .as_array()
        .map(|all| all.iter().map(|f| Face { name: f["name"].as_str().unwrap_or_default().to_string() }).collect())
        .unwrap_or_default()
}

fn stem(name: &str) -> &str {
    name.split('#').next().unwrap_or(name)
}

fn has(faces: &[Face], name: &str) -> bool {
    faces.iter().any(|f| stem(&f.name) == name)
}

fn assert_lasting_names(faces: &[Face]) {
    let names: Vec<&str> = faces.iter().map(|f| f.name.as_str()).collect();
    assert!(names.iter().all(|n| !n.is_empty() && !n.contains(":face:")), "{names:?}");
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "a name is used twice: {names:?}");
}

/// Exact material classification of points at `radius`, `z`, and `angles` (degrees CCW from +X).
fn material_at(s: &Session, name: &str, radius: f64, z: f64, angles: &[f64]) -> Vec<bool> {
    let st = s.model.state();
    let body = st.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
    let points: Vec<Vec3> = angles.iter().map(|a| Vec3::new(radius * a.to_radians().det_cos(), radius * a.to_radians().det_sin(), z)).collect();
    let classes = body.body.classify_points(&points).unwrap();
    classes
        .iter()
        .zip(angles)
        .map(|(c, a)| match c {
            PointClass::Inside => true,
            PointClass::Outside => false,
            PointClass::OnBoundary => panic!("{name}: the point at {a} degrees lies on a face"),
        })
        .collect()
}

/// Cross-section area removed from a shaft of radius `r` by a keyseat of width `b` and depth `t1`.
fn shaft_cut_area(r: f64, b: f64, t1: f64) -> f64 {
    let a = b / 2.0;
    a * (r * r - a * a).sqrt() + r * r * (a / r).det_asin() - 2.0 * a * (r - t1)
}

/// Volume removed by two semicircular ends of radius `b / 2` cutting a shaft of radius `r` down to `r - t1`.
fn two_rounded_ends_volume(r: f64, b: f64, t1: f64) -> f64 {
    let a = b / 2.0;
    let ratio = a / r;
    let steps = 400usize;
    let h = FRAC_PI_2 / steps as f64;
    let integrand = |th: f64| {
        let s = th.det_sin();
        let c = th.det_cos();
        c * c * (1.0 - ratio * ratio * s * s).sqrt()
    };
    let mut sum = integrand(0.0) + integrand(FRAC_PI_2);
    for i in 1..steps {
        let weight = if i % 2 == 1 { 4.0 } else { 2.0 };
        sum += weight * integrand(i as f64 * h);
    }
    4.0 * a * a * r * (sum * h / 3.0) - PI * a * a * (r - t1)
}

/// Remaining volume of a round shaft (`diameter`, `height`) with a keyseat (`width`, `t1`, `length`, `rounded_ends`).
fn shaft_volume_after_cut(diameter: f64, height: f64, width: f64, t1: f64, length: f64, rounded_ends: usize) -> f64 {
    let r = diameter / 2.0;
    let blank = PI * r * r * height;
    let straight = length - (rounded_ends as f64) * (width / 2.0);
    let cut = straight * shaft_cut_area(r, width, t1) + (rounded_ends as f64) * 0.5 * two_rounded_ends_volume(r, width, t1);
    blank - cut
}

/// Cross-section area removed from a hub bore of radius `r` by a keyway of width `b` and depth `t2`.
fn hub_cut_area(r: f64, b: f64, t2: f64) -> f64 {
    let a = b / 2.0;
    2.0 * a * (r + t2) - a * (r * r - a * a).sqrt() - r * r * (a / r).det_asin()
}

/// Remaining volume of a cylindrical hub (`outer_d`, `bore_d`, `length`) with a through keyway (`width`, `t2`).
fn hub_volume_after_cut(outer_d: f64, bore_d: f64, length: f64, width: f64, t2: f64) -> f64 {
    let ro = outer_d / 2.0;
    let ri = bore_d / 2.0;
    let blank = PI * (ro * ro - ri * ri) * length;
    blank - length * hub_cut_area(ri, width, t2)
}

/// A round shaft about Z, from z = 0 up, called Shaft.
fn shaft(s: &mut Session, diameter: f64, height: f64) -> u64 {
    feature_of(&run(s, "solid.cylinder", json!({"diameter": diameter, "height": height, "body_name": "Shaft"})))
}

/// A hub about Z with a through round bore, from `z_start` up for `thick`, called Hub.
fn hub(s: &mut Session, outer_d: f64, bore_d: f64, z_start: f64, thick: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": z_start, "name": "Hub section"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": outer_d / 2.0}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": bore_d / 2.0}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": thick, "operation": "new", "body_name": "Hub"}));
    assert_close("hub blank", volume(s, "Hub"), PI * ((outer_d / 2.0) * (outer_d / 2.0) - (bore_d / 2.0) * (bore_d / 2.0)) * thick);
}

fn redefine(s: &mut Session, feature: u64, p: Value) -> Value {
    run(s, "timeline.redefine", json!({"feature": feature, "command": CMD, "params": p}))
}

// ---------------------------------------------------------------------------------------------------------------
// Shaft keyseats (rounded, square, open_start, open_end, through)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn shaft_keyseat_end_shapes_match_hand_derived_volumes_and_angular_placement() {
    // T1-A: Ø20 x 40 shaft, auto -> 6x6 (t1 = 3.5, t2 = 2.8), L = 25, offset = 8, angle = 90 deg, rounded.
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    let r = run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 8, "angle": 90}));
    assert_eq!(s.doc.features.len(), 2, "one History item added");
    last_keyway(&s);
    assert_eq!(r["standard"], "din6885_1", "{r}");
    assert_eq!(r["size"], "6x6", "{r}");
    assert_eq!(r["size_range"], json!([17.0, 22.0]), "{r}");
    assert_close("diameter", r["diameter"].as_f64().unwrap(), 20.0);
    assert_close("width", r["width"].as_f64().unwrap(), 6.0);
    assert_close("key_height", r["key_height"].as_f64().unwrap(), 6.0);
    assert_close("shaft_depth", r["shaft_depth"].as_f64().unwrap(), 3.5);
    assert_close("hub_depth", r["hub_depth"].as_f64().unwrap(), 2.8);
    assert_close("length", r["length"].as_f64().unwrap(), 25.0);
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert_eq!(r["changed_bodies"], json!(["Shaft"]), "{r}");
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));
    let want_t1a = shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 2);
    assert_close("T1-A analytical sanity", want_t1a, 12_088.966_754);
    assert_close("T1-A shaft volume", volume(&mut s, "Shaft"), want_t1a);
    // At angle 90 deg (+Y), the keyseat removes material above floor r - t1 = 6.5 over z in 8..33.
    assert_eq!(material_at(&s, "Shaft", 8.0, 20.0, &[0.0, 90.0, 180.0, -90.0]), [true, false, true, true]);
    assert_eq!(material_at(&s, "Shaft", 6.0, 20.0, &[90.0]), [true], "below the floor at 6.5");
    assert_eq!(material_at(&s, "Shaft", 8.0, 4.0, &[90.0]), [true], "before offset 8");
    assert_eq!(material_at(&s, "Shaft", 8.0, 36.0, &[90.0]), [true], "past offset + length = 33");

    // T1-B: same shaft with square ends.
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 8, "angle": 90, "ends": "square"}));
    let want_t1b = shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 0);
    assert_close("T1-B analytical sanity", want_t1b, 12_064.184_578);
    assert_close("T1-B square volume", volume(&mut s, "Shaft"), want_t1b);
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));

    // Open start: runs out at z = 0, rounded at z = 25.
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "ends": "open_start"}));
    let want_open = shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 1);
    assert_close("open_start volume", volume(&mut s, "Shaft"), want_open);
    assert_eq!(material_at(&s, "Shaft", 8.0, 0.5, &[0.0]), [false], "open at z = 0");
    assert_eq!(material_at(&s, "Shaft", 8.0, 30.0, &[0.0]), [true], "solid past z = 25");

    // Open end: rounded at z = 15, runs out at z = 40.
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 15, "ends": "open_end"}));
    assert_close("open_end volume", volume(&mut s, "Shaft"), want_open);
    assert_eq!(material_at(&s, "Shaft", 8.0, 39.5, &[0.0]), [false], "open at z = 40");
    assert_eq!(material_at(&s, "Shaft", 8.0, 5.0, &[0.0]), [true], "solid before z = 15");

    // T6: through keyseat on Ø20 x 40 shaft (no length or offset given).
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    let r = run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "ends": "through"}));
    assert_close("T6 reply length", r["length"].as_f64().unwrap(), 40.0);
    let want_t6 = shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 40.0, 0);
    assert_close("T6 analytical sanity", want_t6, 11_762.872_957);
    assert_close("T6 through volume", volume(&mut s, "Shaft"), want_t6);
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));
}

// ---------------------------------------------------------------------------------------------------------------
// Hub keyways (clearance and interference) and paired shaft + hub
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn hub_keyway_clearance_and_interference_match_hand_derived_volumes() {
    // T2: Ø40 / Ø20 x 25 hub, clearance (t2 = 2.8).
    let mut s = Session::default();
    hub(&mut s, 40.0, 20.0, 0.0, 25.0);
    let r = run(&mut s, CMD, json!({"bore_face": [10, 0, 12], "angle": 90}));
    assert_eq!(r["size"], "6x6", "{r}");
    assert_close("T2 shaft_depth", r["shaft_depth"].as_f64().unwrap(), 3.5);
    assert_close("T2 hub_depth", r["hub_depth"].as_f64().unwrap(), 2.8);
    assert!(r["length"].is_null(), "no shaft length on bore-only keyway: {r}");
    let want_t2 = hub_volume_after_cut(40.0, 20.0, 25.0, 6.0, 2.8);
    assert_close("T2 analytical sanity", want_t2, 23_119.130_938);
    assert_close("T2 hub volume", volume(&mut s, "Hub"), want_t2);
    assert_eq!(material_at(&s, "Hub", 11.5, 12.0, &[0.0, 90.0, 180.0, -90.0]), [true, false, true, true]);
    assert_eq!(material_at(&s, "Hub", 13.5, 12.0, &[90.0]), [true], "beyond floor at 12.8");
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));

    // T2-i: same hub, interference fit (t2 = 2.2).
    let mut s = Session::default();
    hub(&mut s, 40.0, 20.0, 0.0, 25.0);
    let r = run(&mut s, CMD, json!({"bore_face": [10, 0, 12], "angle": 90, "hub_fit": "interference"}));
    assert_close("T2-i hub_depth", r["hub_depth"].as_f64().unwrap(), 2.2);
    let want_t2i = hub_volume_after_cut(40.0, 20.0, 25.0, 6.0, 2.2);
    assert_close("T2-i analytical sanity", want_t2i, 23_209.130_938);
    assert_close("T2-i hub volume", volume(&mut s, "Hub"), want_t2i);
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));
}

#[test]
fn shaft_and_hub_in_one_feature_share_size_angle_and_back_clearance() {
    // T3: coaxial Ø20 x 40 shaft and Ø40 / Ø20 x 25 hub cut in one Keyway feature at 120 deg.
    for (fit, t2, expected_play) in [("clearance", 2.8, 0.3), ("interference", 2.2, -0.3)] {
        let mut s = Session::default();
        shaft(&mut s, 20.0, 40.0);
        hub(&mut s, 40.0, 20.0, 8.0, 25.0);
        let r = run(
            &mut s,
            CMD,
            json!({
                "shaft_face": [10, 0, 20], "shaft_start": [5, 0, 0], "bore_face": [10, 0, 20],
                "length": 25, "offset": 8, "angle": 120, "hub_fit": fit
            }),
        );
        let play = r["shaft_depth"].as_f64().unwrap() + r["hub_depth"].as_f64().unwrap() - r["key_height"].as_f64().unwrap();
        assert_close(&format!("T3 {fit} back play"), play, expected_play);
        assert_close(&format!("T3 {fit} shaft"), volume(&mut s, "Shaft"), shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 2));
        assert_close(&format!("T3 {fit} hub"), volume(&mut s, "Hub"), hub_volume_after_cut(40.0, 20.0, 25.0, 6.0, t2));
        // Both slots line up at 120 deg on the shared axis.
        assert_eq!(material_at(&s, "Shaft", 8.0, 20.0, &[120.0, 0.0]), [false, true], "{fit} shaft");
        assert_eq!(material_at(&s, "Hub", 11.0, 20.0, &[120.0, 0.0]), [false, true], "{fit} hub");
        assert!(notes(&s).is_empty(), "{fit}: {:?}", notes(&s));
    }

    // T5: Ø45 x 80 shaft + Ø90 / Ø45 x 50 hub, auto -> 14x9 (t1 = 5.5, t2 = 3.8), L = 50, rounded.
    let mut s = Session::default();
    shaft(&mut s, 45.0, 80.0);
    hub(&mut s, 90.0, 45.0, 15.0, 50.0);
    let r = run(&mut s, CMD, json!({"shaft_face": [22.5, 0, 5], "shaft_start": [10, 0, 0], "bore_face": [22.5, 0, 40], "length": 50, "offset": 15}));
    assert_eq!(r["size"], "14x9", "{r}");
    let want_shaft = shaft_volume_after_cut(45.0, 80.0, 14.0, 5.5, 50.0, 2);
    let want_hub = hub_volume_after_cut(90.0, 45.0, 50.0, 14.0, 3.8);
    assert_close("T5 shaft sanity", want_shaft, 123_843.957_267);
    assert_close("T5 hub sanity", want_hub, 235_646.795_411);
    assert_close("T5 shaft volume", volume(&mut s, "Shaft"), want_shaft);
    assert_close("T5 hub volume", volume(&mut s, "Hub"), want_hub);
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));
}

// ---------------------------------------------------------------------------------------------------------------
// Parametric rebuild: auto size follows diameter, named size stays with a warning
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn changing_the_shaft_diameter_updates_auto_size_and_warns_for_a_named_size() {
    // T4 with size auto: Ø20 (6x6) -> Ø24 (8x7, t1 = 4.0, L = 25, rounded).
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "20 mm", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d", "height": 40, "body_name": "Shaft"}));
    run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 8}));
    assert_close("auto Ø20", volume(&mut s, "Shaft"), shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 2));
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));

    run(&mut s, "parameters.change", json!({"name": "d", "expression": "24 mm", "unit": "mm"}));
    let want_t4 = shaft_volume_after_cut(24.0, 40.0, 8.0, 4.0, 25.0, 2);
    assert_close("T4 analytical sanity", want_t4, 17_389.757_007);
    assert_close("auto Ø24 -> 8x7", volume(&mut s, "Shaft"), want_t4);
    assert!(notes(&s).is_empty(), "auto size changes cleanly without warning: {:?}", notes(&s));

    // Named size "6x6": Ø20 -> Ø24 keeps 6x6 and warns naming 8x7.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "20 mm", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d", "height": 40, "body_name": "Shaft"}));
    run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "size": "6x6", "length": 25, "offset": 8}));
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));

    run(&mut s, "parameters.change", json!({"name": "d", "expression": "24 mm", "unit": "mm"}));
    assert_close("named 6x6 kept on Ø24", volume(&mut s, "Shaft"), shaft_volume_after_cut(24.0, 40.0, 6.0, 3.5, 25.0, 2));
    let warnings = notes(&s);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("6x6") && warnings[0].contains("8x7"), "{warnings:?}");
}

// ---------------------------------------------------------------------------------------------------------------
// Lasting face names, hole stacks recognition, X axis, shoulder refusal, custom dims
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn slot_faces_keep_lasting_names_and_a_keyed_bore_stays_one_hole_in_hole_stacks() {
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    hub(&mut s, 40.0, 20.0, 8.0, 25.0);
    let r = run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "bore_face": [10, 0, 20], "length": 25, "offset": 8}));
    let f = feature_of(&r);

    let shaft_faces = faces(&mut s, "Shaft");
    assert_lasting_names(&shaft_faces);
    for role in ["keyseat:floor", "keyseat:side:0", "keyseat:side:1", "keyseat:end:start", "keyseat:end:far"] {
        assert!(has(&shaft_faces, &format!("F{f}:{role}")), "missing {role}: {shaft_faces:?}");
    }

    let hub_faces = faces(&mut s, "Hub");
    assert_lasting_names(&hub_faces);
    for role in ["keyway:floor", "keyway:side:0", "keyway:side:1"] {
        assert!(has(&hub_faces, &format!("F{f}:{role}")), "missing {role}: {hub_faces:?}");
    }

    // A bore interrupted by a standard keyway is still recognised as one lone hole of Ø20.
    let mut hub_only = Session::default();
    hub(&mut hub_only, 40.0, 20.0, 0.0, 25.0);
    run(&mut hub_only, CMD, json!({"bore_face": [10, 0, 12]}));
    let stacks = run(&mut hub_only, "inspect.hole_stacks", json!({}));
    assert_eq!(stacks["stacks"], json!([]), "{stacks}");
    let lone = stacks["lone"].as_array().cloned().unwrap_or_default();
    assert_eq!(lone.len(), 1, "{stacks}");
    assert_eq!(lone[0]["body"], "Hub", "{stacks}");
    assert_close("hole_stacks d_mm", lone[0]["d_mm"].as_f64().unwrap_or(0.0), 20.0);
    assert_close("hole_stacks depth_mm", lone[0]["depth_mm"].as_f64().unwrap_or(0.0), 25.0);
}

#[test]
fn shaft_along_x_shoulder_refusal_nonstandard_length_warning_and_custom_dimensions() {
    // Shaft along +X: angle 0 is +Y (matching Shaft Spline).
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "axis": "X", "body_name": "Shaft"}));
    run(&mut s, CMD, json!({"shaft_face": [5, 10, 0], "shaft_start": [0, 5, 0], "length": 25, "offset": 8}));
    assert_close("shaft along X", volume(&mut s, "Shaft"), shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 2));
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));

    // Stepped shaft: Ø20 from z = 0..40, Ø30 shoulder from z = 40..60.
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 20, "base": [0, 0, 40], "operation": "join", "targets": ["Shaft"]}));
    let words = refused(&mut s, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 15, "ends": "open_end"}));
    assert!(words.starts_with("`ends`") && words.contains("shoulder"), "{words}");
    // A closed rounded keyseat on the same stepped shaft succeeds.
    run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 8, "ends": "rounded"}));
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));

    // Non-standard length (24 mm on 6x6): builds anyway and warns naming the nearest standard length (25 mm).
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    let r = run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 24, "offset": 8}));
    assert_close("L = 24 volume", volume(&mut s, "Shaft"), shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 24.0, 2));
    assert!(r["warnings"].as_array().is_some_and(|w| w.len() == 1 && w[0].as_str().unwrap_or("").contains("25 mm")), "{r}");

    // Ø5 shaft (below DIN 6885-1): auto is refused asking for width and shaft_depth; custom dimensions succeed.
    let mut s = Session::default();
    shaft(&mut s, 5.0, 20.0);
    let words = refused(&mut s, json!({"shaft_face": [2.5, 0, 5], "length": 10}));
    assert!(words.contains("`width`") && words.contains("`shaft_depth`"), "{words}");
    let r =
        run(&mut s, CMD, json!({"shaft_face": [2.5, 0, 5], "shaft_start": [1, 0, 0], "width": 1.5, "shaft_depth": 0.8, "length": 10, "offset": 4}));
    assert!(r["size"].is_null() && r["key_height"].is_null() && r["hub_depth"].is_null(), "{r}");
    assert_close("custom Ø5 volume", volume(&mut s, "Shaft"), shaft_volume_after_cut(5.0, 20.0, 1.5, 0.8, 10.0, 2));
    assert!(notes(&s).is_empty(), "{:?}", notes(&s));
}

// ---------------------------------------------------------------------------------------------------------------
// Edits, undo, suppress, delete, save/reopen and active sketch refusal
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn redefine_suppress_delete_undo_save_reopen_and_active_sketch_refusal() {
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    let plain = PI * 10.0 * 10.0 * 40.0;
    let p = json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 8, "angle": 0, "ends": "rounded"});
    let r = run(&mut s, CMD, p.clone());
    let f = feature_of(&r);
    let rounded_vol = volume(&mut s, "Shaft");
    assert_close("rounded", rounded_vol, shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 2));

    // Redefine to square ends at 90 deg: same feature, one undo step.
    let (features, undo) = (s.doc.features.len(), s.undo.len());
    redefine(&mut s, f, with(p, json!({"ends": "square", "angle": 90})));
    assert_eq!((s.doc.features.len(), s.undo.len()), (features, undo + 1));
    let square_vol = volume(&mut s, "Shaft");
    assert_close("redefined square", square_vol, shaft_volume_after_cut(20.0, 40.0, 6.0, 3.5, 25.0, 0));
    assert_eq!(material_at(&s, "Shaft", 8.0, 20.0, &[0.0, 90.0]), [true, false]);

    // Undo and redo.
    run(&mut s, "edit.undo", json!({}));
    assert_close("undone", volume(&mut s, "Shaft"), rounded_vol);
    run(&mut s, "edit.redo", json!({}));
    assert_close("redone", volume(&mut s, "Shaft"), square_vol);

    // Save and reopen keeps the exact feature and geometry.
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(reopened.doc.features.len(), s.doc.features.len());
    let FeatureKind::Keyway { ends, hub_fit, angle, .. } = last_keyway(&reopened) else { panic!("not a Keyway") };
    assert_eq!((*ends, *hub_fit, angle.as_deref()), (KeyEnds::Square, HubFit::Clearance, Some("90")));
    assert_close("reopened volume", volume(&mut reopened, "Shaft"), square_vol);
    assert_eq!(faces(&mut reopened, "Shaft").len(), faces(&mut s, "Shaft").len());

    // Suppress, unsuppress and delete.
    run(&mut s, "timeline.suppress", json!({"feature": f, "suppressed": true}));
    assert_close("suppressed", volume(&mut s, "Shaft"), plain);
    run(&mut s, "timeline.suppress", json!({"feature": f, "suppressed": false}));
    assert_close("unsuppressed", volume(&mut s, "Shaft"), square_vol);
    run(&mut s, "timeline.delete", json!({"feature": f}));
    assert_close("deleted", volume(&mut s, "Shaft"), plain);

    // Active sketch refuses keyway.insert.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert_eq!(
        s.execute(CMD, &json!({"shaft_face": [10, 0, 5], "length": 25})).map_err(|e| e.to_string()).err().as_deref(),
        Some("invalid parameters for `keyway.insert`: a sketch is being edited: finish it first (sketch.finish)")
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Refusals and hostile inputs
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn refusals_name_the_parameter_and_hostile_parameters_never_panic() {
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    hub(&mut s, 40.0, 20.0, 8.0, 25.0);
    let base_shaft = json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 8});
    let base_bore = json!({"bore_face": [10, 0, 20]});

    // T7 refusals: each names the parameter to change and leaves the design untouched.
    for (p, prefix) in [
        (json!({}), "`shaft_face`"),
        (with(base_shaft.clone(), json!({"hub_fit": "interference"})), "`hub_fit`"),
        (with(base_bore.clone(), json!({"length": 20})), "`length`"),
        (with(base_shaft.clone(), json!({"standard": "asme"})), "`standard`"),
        (with(base_shaft.clone(), json!({"ends": "tapered"})), "`ends`"),
        (with(base_shaft.clone(), json!({"size": "7x7"})), "`size`"),
        (with(base_shaft.clone(), json!({"width": 20})), "`width`"),
        (with(base_shaft.clone(), json!({"shaft_depth": 10})), "`shaft_depth`"),
        (with(base_shaft.clone(), json!({"length": 6})), "`length`"),
        (with(base_shaft.clone(), json!({"length": 35})), "`length`"),
        (with(base_shaft.clone(), json!({"offset": -1})), "`offset`"),
        (with(base_shaft.clone(), json!({"ends": "open_start", "offset": 5})), "`offset`"),
        (with(base_shaft.clone(), json!({"ends": "open_end", "length": 20})), "`length`"),
        (with(base_shaft.clone(), json!({"ends": "through", "length": 40})), "`length`"),
        (with(base_shaft.clone(), json!({"length": "NaN"})), "length:"),
        (with(base_shaft.clone(), json!({"angle": "inf"})), "angle:"),
    ] {
        let words = refused(&mut s, p.clone());
        assert!(words.starts_with(prefix), "{p}: expected prefix {prefix:?}, got {words:?}");
    }

    // Wrong face kind: bore picked as shaft, shaft picked as bore.
    let mut shaft_only = Session::default();
    shaft(&mut shaft_only, 20.0, 40.0);
    let words = refused(&mut shaft_only, json!({"bore_face": [10, 0, 20]}));
    assert!(words.contains("outside of a shaft"), "{words}");
    let mut hub_only = Session::default();
    hub(&mut hub_only, 40.0, 20.0, 0.0, 25.0);
    let words = refused(&mut hub_only, json!({"shaft_face": [10, 0, 12], "length": 15}));
    assert!(words.contains("inside of a bore"), "{words}");

    // Hostile parameter sweep: never panics on any key or top-level value.
    let keys = [
        "shaft_face",
        "shaft_start",
        "bore_face",
        "standard",
        "size",
        "width",
        "shaft_depth",
        "hub_depth",
        "length",
        "offset",
        "angle",
        "ends",
        "hub_fit",
        "name",
        "body_name",
        "body_names",
        "participants",
    ];
    let mut values = crate::tests::hostile_values();
    values.extend([
        json!("NaN"),
        json!("inf"),
        json!("-inf"),
        json!("1e400"),
        json!(1e12),
        json!(-1e-12),
        json!([10, 0]),
        json!([1e308, 0, 0]),
        json!("100x50"),
    ]);
    let mut panicked = Vec::new();
    for base in [&base_shaft, &base_bore] {
        for key in keys {
            for v in &values {
                let p = with(base.clone(), json!({ key: v }));
                if let Err(EngineError::Internal(id, msg)) = s.scratch().execute(CMD, &p) {
                    panicked.push(format!("{id} {p}: {msg}"));
                }
            }
        }
    }
    for v in &values {
        if let Err(EngineError::Internal(id, msg)) = s.scratch().execute(CMD, v) {
            panicked.push(format!("{id} {v}: {msg}"));
        }
    }
    assert!(panicked.is_empty(), "{}", panicked.join("\n"));
}

#[test]
fn shallow_chord_inch_formula_and_active_component_preflight_agree_with_rebuild() {
    // Custom shallow keyseat whose requested width exceeds the cylinder chord at that depth is refused.
    let mut s = Session::default();
    shaft(&mut s, 20.0, 40.0);
    let words = refused(&mut s, json!({"shaft_face": [10, 0, 5], "width": 10, "shaft_depth": 0.1, "length": 25}));
    assert!(words.starts_with("`width`") && words.contains("wider than the shaft"), "{words}");
    let words = refused(&mut s, json!({"shaft_face": [10, 0, 5], "shaft_depth": 0.1, "length": 25}));
    assert!(words.starts_with("`shaft_depth`") && words.contains("wider than the shaft"), "{words}");

    // Inch design with unitless parameter formula evaluates identically in preflight and rebuild.
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "1", "unit": ""}));
    run(&mut s, "solid.cylinder", json!({"diameter": "20 mm", "height": "40 mm", "body_name": "Shaft"}));
    let r = run(&mut s, CMD, json!({"shaft_face": [10, 0, 5], "width": "n / 4", "shaft_depth": "3.5 mm", "length": "25 mm", "ends": "square"}));
    assert_close("inch formula reply width", r["width"].as_f64().unwrap(), 6.35);
    assert_close("inch formula volume", volume(&mut s, "Shaft"), shaft_volume_after_cut(20.0, 40.0, 6.35, 3.5, 25.0, 0));

    // Coaxial shafts in two components: preflight and rebuild both pick the active component's shaft.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "ActiveShaft"}));
    shaft(&mut s, 22.0, 40.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "OtherShaft"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 22.2, "height": 40.0, "body_name": "Outer"}));
    run(&mut s, "component.activate", json!({"component": "ActiveShaft"}));
    let r = run(&mut s, CMD, json!({"shaft_face": [11.1, 0, 20], "length": 25}));
    assert_eq!(r["size"], "6x6", "{r}");
    assert_close("active component diameter", r["diameter"].as_f64().unwrap(), 22.0);
}
