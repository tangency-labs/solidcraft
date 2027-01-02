//! Tests of `relief_groove.insert`, which adds one Relief Groove feature to the History.
//!
//! The grooved shafts are checked against volumes worked out apart from SolidCraft: each is the volume of the
//! finished part turned from its section (the shaft, the shoulder and the groove's outline as ISO 18388 draws it:
//! the runout, the floor, the round and the flank), integrated in closed form (Pappus's theorem, with Green's
//! theorem over the section and each arc integrated exactly). The section of each form is built from the
//! standard's numbers alone (r, t1, f, t2 and the angles), and the f, g and rise it gives are checked against the
//! table in `cad_geom::relief_groove`. Face counts follow from the shapes: a shaft's two end caps, its round face,
//! the shoulder's face and round face, the runout, the floor (E, F), the round and the flank (F, G, H).
//!
//! Faces are verified by their lasting names, a change of the shaft's diameter by parameter verifies both `auto`
//! sizes and named-size warnings, edits go through `timeline.redefine`, suppress, delete, undo and save/reopen,
//! and refusals leave the design unchanged.

use std::f64::consts::PI;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::FeatureKind;
use solidcraft_doc::relief_groove::{GrooveForm, GrooveLoad};

use crate::{EngineError, Session};

const CMD: &str = "relief_groove.insert";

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

fn last_groove(s: &Session) -> &FeatureKind {
    let f = s.doc.features.last().unwrap_or_else(|| panic!("the design has no feature"));
    assert!(matches!(f.kind, FeatureKind::ReliefGroove { .. }), "the last feature is not a Relief Groove: {:?}", f.kind);
    &f.kind
}

/// The features that fail, with why.
fn errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.clone().map(|e| format!("{}: {e}", r.name))).collect()
}

/// The features' warnings.
fn warnings(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.warning.clone()).collect()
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
    assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "{what}: {got}, expected {want}");
}

fn face_names(s: &mut Session, body: &str) -> Vec<String> {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"].as_array().map(|all| all.iter().map(|f| f["name"].as_str().unwrap_or_default().to_string()).collect()).unwrap_or_default()
}

fn stem(name: &str) -> &str {
    name.split('#').next().unwrap_or(name)
}

/// A shaft `d` across from z = 0 up `l1`, and its shoulder `big` across from there up `l2`: one body called Shaft,
/// its shoulder's edge at `[d / 2, 0, l1]`. The feature that makes the shoulder is returned.
fn shaft(s: &mut Session, d: f64, big: f64, l1: f64, l2: f64) -> u64 {
    run(s, "solid.cylinder", json!({"diameter": d, "height": l1, "body_name": "Shaft"}));
    feature_of(&run(s, "solid.cylinder", json!({"diameter": big, "height": l2, "base": [0, 0, l1], "operation": "join"})))
}

/// The shaft of most tests: 30 mm across and 40 mm long, on a 40 mm shoulder 20 mm long.
fn shaft_30(s: &mut Session) -> u64 {
    shaft(s, 30.0, 40.0, 40.0, 20.0)
}

/// The volume of that shaft with no groove.
fn plain_30() -> f64 {
    PI * 15.0 * 15.0 * 40.0 + PI * 20.0 * 20.0 * 20.0
}

const EDGE_30: [f64; 3] = [15.0, 0.0, 40.0];

/// One reference case: the call's own keys, the shaft (d, D, l1, l2), the part's volume, the size the reply names,
/// its f, g (none for E) and rise, and the part's face count.
struct Case {
    name: &'static str,
    keys: Value,
    shaft: [f64; 4],
    volume: f64,
    size: &'static str,
    width: f64,
    face_height: Option<f64>,
    rise: f64,
    faces: u64,
}

fn cases() -> Vec<Case> {
    let case =
        |name, keys, shaft, volume, size, width, face_height, rise, faces| Case { name, keys, shaft, volume, size, width, face_height, rise, faces };
    let (d30, d12, d100) = ([30.0, 40.0, 40.0, 20.0], [12.0, 20.0, 30.0, 15.0], [100.0, 120.0, 60.0, 30.0]);
    vec![
        case("E08x03_d30", json!({}), d30, 53_365.553_075, "0.8x0.3", 2.5, None, 0.5, 8),
        case("F08x03_d30", json!({"form": "F"}), d30, 53_334.955_030, "0.8x0.3", 2.5, Some(2.279_015), 0.0, 9),
        case("F06x03_d30", json!({"form": "F", "size": "F 0.6 x 0.3"}), d30, 53_333.658_355, "0.6x0.3", 2.5, Some(2.065_030), 0.0, 9),
        case("E12x02_d30_fatigue", json!({"load": "fatigue"}), d30, 53_396.494_789, "1.2x0.2", 2.5, None, 1.0, 8),
        case("F12x02_d30_fatigue", json!({"form": "F", "load": "fatigue"}), d30, 53_380.405_860, "1.2x0.2", 2.5, Some(1.995_449), 0.520_417, 9),
        case("G04x02_d12", json!({"form": "G"}), d12, 8_096.212_286, "0.4x0.2", 0.895_885, Some(1.095_885), 0.0, 8),
        case("H08x03_d30", json!({"form": "H"}), d30, 53_375.573_285, "0.8x0.3", 1.974_937, Some(1.091_925), 0.221_612, 8),
        case("F12x04_d100", json!({"form": "F"}), d100, 809_995.044_157, "1.2x0.4", 4.0, Some(3.418_523), 0.006_275, 9),
        case("F25x04_d100_fatigue", json!({"form": "F", "load": "fatigue"}), d100, 810_057.912_778, "2.5x0.4", 5.0, Some(4.809_428), 0.912_566, 9),
    ]
}

fn assert_near(what: &str, got: &Value, want: f64) {
    let got = got.as_f64().unwrap_or_else(|| panic!("{what}: {got} is not a number"));
    assert!((got - want).abs() <= 1e-6, "{what}: {got}, expected {want}");
}

// ---------------------------------------------------------------------------------------------------------------
// The reference grooves: forms E, F, G and H, both columns, a series 2 size, small and large shafts
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_reference_grooves_cut_the_volumes_of_their_closed_form_parts() {
    for c in cases() {
        let [d, big, l1, l2] = c.shaft;
        let mut s = Session::default();
        shaft(&mut s, d, big, l1, l2);
        let r = run(&mut s, CMD, with(c.keys.clone(), json!({"edge": [d / 2.0, 0.0, l1]})));
        assert_eq!(s.doc.features.len(), 3, "{}: one History item added", c.name);
        last_groove(&s);
        assert_eq!(r["size"], c.size, "{}: {r}", c.name);
        assert_eq!(r["standard"], "iso_18388_2016", "{}: {r}", c.name);
        assert_eq!(r["standard_edition"], "ISO 18388:2016", "{}: {r}", c.name);
        assert_near(&format!("{} shaft_diameter", c.name), &r["shaft_diameter"], d);
        assert_near(&format!("{} width", c.name), &r["width"], c.width);
        match c.face_height {
            Some(g) => assert_near(&format!("{} face_height", c.name), &r["face_height"], g),
            None => assert!(r["face_height"].is_null() && r["face_depth"].is_null(), "{}: {r}", c.name),
        }
        assert_near(&format!("{} rise", c.name), &r["rise"], c.rise);
        assert_eq!(r["changed_bodies"], json!(["Shaft"]), "{}: {r}", c.name);
        assert!(errors(&s).is_empty(), "{}: {:?}", c.name, errors(&s));
        assert_close(c.name, volume(&mut s, "Shaft"), c.volume);
        assert_eq!(measure(&mut s, "Shaft")["faces"], json!(c.faces), "{}", c.name);
    }
}

/// The issue's example: F 0.6 x 0.3 on a 30 mm shaft, with its designation, its series and the warning that the
/// standard prefers the series 1 size; E's round rises above the shaft, and the hub's chamfer is named.
#[test]
fn the_reply_names_the_designation_the_series_and_what_deserves_a_look() {
    let mut s = Session::default();
    shaft_30(&mut s);
    let r = run(&mut s, CMD, json!({"edge": EDGE_30, "form": "F", "size": "0.6 x 0.3"}));
    assert_eq!(r["designation"], "DIN 509 - F 0.6 x 0.3", "{r}");
    assert_eq!((r["series"].clone(), r["load"].clone(), r["form"].clone()), (json!(2), json!("normal"), json!("F")), "{r}");
    assert_eq!(r["diameter_range"], json!({"over": 18.0, "up_to": 80.0}), "{r}");
    assert_near("radius", &r["radius"], 0.6);
    assert_near("depth", &r["depth"], 0.3);
    assert_near("face_depth", &r["face_depth"], 0.2);
    assert_near("mating_chamfer", &r["mating_chamfer"], 0.0);
    assert_eq!(r["warnings"], json!(["0.6 x 0.3 has a series 2 radius: ISO 18388:2016 prefers the series 1 radius, 0.8 x 0.3 for this shaft"]));

    let mut s = Session::default();
    shaft_30(&mut s);
    let r = run(&mut s, CMD, json!({"edge": EDGE_30, "designation": "iso_18388"}));
    assert_eq!(r["designation"], "ISO 18388 - E 0.8 x 0.3", "{r}");
    assert_near("mating_chamfer", &r["mating_chamfer"], 0.6);
    let rise = "the groove's round rises 0.5 mm above the shaft on the shoulder's face: the hub needs a chamfer of at least 0.6 mm there (ISO 18388:2016, table 3)";
    assert_eq!(r["warnings"], json!([rise]), "{r}");
    assert!(warnings(&s).iter().any(|w| w.contains(rise)), "{:?}", warnings(&s));
}

// ---------------------------------------------------------------------------------------------------------------
// Parametric rebuild: an auto size follows the diameter, a named size stays with a warning
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn changing_the_shaft_diameter_changes_an_auto_size_and_a_named_size_warns() {
    // E auto on a 30 mm shaft (0.8 x 0.3), then the shaft 16 mm across (0.4 x 0.2).
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "30 mm", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d", "height": 40, "body_name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "base": [0, 0, 40], "operation": "join"}));
    run(&mut s, CMD, json!({"edge": EDGE_30}));
    assert_close("auto on 30 mm", volume(&mut s, "Shaft"), 53_365.553_075);
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "16 mm", "unit": "mm"}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_close("auto on 16 mm: 0.4 x 0.2", volume(&mut s, "Shaft"), 33_160.754_950);
    assert!(warnings(&s).iter().all(|w| !w.contains("is for shafts")), "{:?}", warnings(&s));

    // The size named 0.8 x 0.3 stays on the 16 mm shaft, with a warning naming 0.4 x 0.2.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "30 mm", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d", "height": 40, "body_name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "base": [0, 0, 40], "operation": "join"}));
    run(&mut s, CMD, json!({"edge": EDGE_30, "size": "0.8x0.3"}));
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "16 mm", "unit": "mm"}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_close("0.8 x 0.3 kept on 16 mm", volume(&mut s, "Shaft"), 33_153.255_865);
    let off = "a 0.8 x 0.3 groove is for shafts over 18 mm and up to 80 mm, and this one is 16 mm across: the size for it is 0.4 x 0.2";
    assert!(warnings(&s).iter().any(|w| w.contains(off)), "{:?}", warnings(&s));
}

/// A shoulder exactly as high as E's round reaches is enough (the shoulder's face is gone, the round meets the
/// shoulder's round face); a hair lower is refused, naming both heights.
#[test]
fn a_shoulder_as_high_as_the_round_is_enough_and_a_hair_lower_is_refused() {
    let mut s = Session::default();
    shaft(&mut s, 30.0, 31.0, 40.0, 20.0);
    run(&mut s, CMD, json!({"edge": EDGE_30}));
    assert_close("the round up to the shoulder's rim", volume(&mut s, "Shaft"), 43_328.164_547);
    assert_eq!(measure(&mut s, "Shaft")["faces"], json!(7));

    let mut s = Session::default();
    shaft(&mut s, 30.0, 30.99, 40.0, 20.0);
    let words = refused(&mut s, json!({"edge": EDGE_30}));
    assert!(
        words.contains("`size` makes the groove reach 0.5 mm above the shaft on the shoulder's face, and the shoulder stands 0.495 mm above it"),
        "{words}"
    );
}

/// A hollow shaft whose bore stays under the groove's floor is grooved; one whose bore the floor would open is
/// refused.
#[test]
fn a_hollow_shaft_is_grooved_unless_the_floor_would_open_its_bore() {
    let mut s = Session::default();
    shaft_30(&mut s);
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 60, "operation": "cut"}));
    run(&mut s, CMD, json!({"edge": EDGE_30}));
    assert_close("a 20 mm bore stays closed", volume(&mut s, "Shaft"), 53_365.553_075 - PI * 10.0 * 10.0 * 60.0);

    let mut s = Session::default();
    shaft_30(&mut s);
    run(&mut s, "solid.cylinder", json!({"diameter": 29.6, "height": 60, "operation": "cut"}));
    let words = refused(&mut s, json!({"edge": EDGE_30}));
    assert!(words.contains("the shaft is hollow there, and the groove's floor, 14.7 mm from its axis, would cut through into its bore"), "{words}");
}

// ---------------------------------------------------------------------------------------------------------------
// Lasting names
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_grooves_faces_take_lasting_names_and_the_shoulders_face_keeps_its_own() {
    let mut s = Session::default();
    shaft_30(&mut s);
    let f = feature_of(&run(&mut s, CMD, json!({"edge": EDGE_30, "form": "F"})));
    let names = face_names(&mut s, "Shaft");
    assert!(names.iter().all(|n| !n.is_empty()), "{names:?}");
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "a name is used twice: {names:?}");
    for role in ["relief:runout", "relief:floor", "relief:face"] {
        assert!(names.iter().any(|n| stem(n) == format!("F{f}:{role}")), "missing {role}: {names:?}");
    }
    let round = names.iter().any(|n| n.starts_with(&format!("F{f}:blend(")) && n.contains("relief:floor") && n.contains("relief:face"));
    assert!(round, "the round is the blend of the floor and the flank: {names:?}");

    // Form E's flank lies on the shoulder's face, which keeps its name.
    let mut s = Session::default();
    let shoulder = shaft_30(&mut s);
    let f = feature_of(&run(&mut s, CMD, json!({"edge": EDGE_30})));
    let names = face_names(&mut s, "Shaft");
    for role in ["relief:runout", "relief:floor"] {
        assert!(names.iter().any(|n| stem(n) == format!("F{f}:{role}")), "missing {role}: {names:?}");
    }
    assert!(names.iter().any(|n| stem(n) == format!("F{shoulder}:bottom")), "the shoulder's face: {names:?}");
}

/// Custom F and G grooves whose flank emerges inside the shaft (`g < t1`) step out along the shoulder's face to
/// the shaft's corner so the tool's closing edge stays outside the shaft: no stray face, exact closed-form volume.
#[test]
fn custom_low_flank_grooves_keep_the_shaft_clean() {
    for (label, keys, want_vol, want_faces, want_width, want_g) in [
        ("F low flank", json!({"form": "F", "radius": 0.5, "depth": 2.0, "width": 10.0, "face_depth": 0.05}), 52_290.156_630, 9, 10.0, 0.890_732),
        ("G low flank", json!({"form": "G", "radius": 0.4, "depth": 1.2, "face_depth": 0.2}), 53_158.319_724, 8, 4.067_480, 1.095_885),
    ] {
        let mut s = Session::default();
        let shoulder = shaft_30(&mut s);
        let r = run(&mut s, CMD, with(keys, json!({"edge": EDGE_30})));
        assert!(errors(&s).is_empty(), "{label}: {:?}", errors(&s));
        assert!(r["size"].is_null() && r["designation"].is_null(), "{label}: {r}");
        assert_near(&format!("{label} width"), &r["width"], want_width);
        assert_near(&format!("{label} face_height"), &r["face_height"], want_g);
        assert_near(&format!("{label} rise"), &r["rise"], 0.0);
        assert_close(label, volume(&mut s, "Shaft"), want_vol);
        assert_eq!(measure(&mut s, "Shaft")["faces"], json!(want_faces), "{label}");
        let names = face_names(&mut s, "Shaft");
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "{label}: duplicate face names {names:?}");
        assert!(names.iter().all(|n| !n.contains("relief:outside")), "{label}: stray outside face {names:?}");
        assert!(names.iter().any(|n| stem(n) == format!("F{shoulder}:bottom")), "{label}: shoulder face {names:?}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Edits
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn timeline_edit_refreshes_the_shoulder_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 16, "height": 30, "body_name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 30, "base": [0, 0, 30], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "base": [0, 0, 60], "operation": "join"}));
    let f = feature_of(&run(&mut s, CMD, json!({"edge": [15, 0, 60]})));
    assert_close("auto on 30 mm shoulder", volume(&mut s, "Shaft"), 52_328.827_499);
    let old_names = s.doc.feature(f).unwrap().edge_names.clone();
    assert!(!old_names.is_empty());

    run(&mut s, "timeline.edit", json!({"feature": f, "set": {"edge": [8, 0, 30]}}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_ne!(s.doc.feature(f).unwrap().edge_names, old_names, "the saved edge name must follow the new shoulder");
    assert_close("moved to 16 mm shoulder", volume(&mut s, "Shaft"), 52_355.886_063);
    assert_eq!(measure(&mut s, "Shaft")["faces"], json!(10));
}

#[test]
fn redefine_undo_save_reopen_suppress_and_delete() {
    let mut s = Session::default();
    shaft_30(&mut s);
    let r = run(&mut s, CMD, json!({"edge": EDGE_30}));
    let f = feature_of(&r);
    assert_close("E", volume(&mut s, "Shaft"), 53_365.553_075);

    // Redefined to form F: the same feature, one undo step.
    let (features, undo) = (s.doc.features.len(), s.undo.len());
    run(&mut s, "timeline.redefine", json!({"feature": f, "command": CMD, "params": {"edge": EDGE_30, "form": "F"}}));
    assert_eq!((s.doc.features.len(), s.undo.len()), (features, undo + 1));
    assert_close("redefined F", volume(&mut s, "Shaft"), 53_334.955_030);
    run(&mut s, "edit.undo", json!({}));
    assert_close("undone", volume(&mut s, "Shaft"), 53_365.553_075);
    run(&mut s, "edit.redo", json!({}));
    assert_close("redone", volume(&mut s, "Shaft"), 53_334.955_030);

    // Saved and opened again: the same feature, keywords and part.
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    let FeatureKind::ReliefGroove { form, load, size, .. } = last_groove(&reopened) else { panic!("not a Relief Groove") };
    assert_eq!((*form, *load, size.as_deref()), (GrooveForm::F, GrooveLoad::Normal, None));
    assert_close("reopened", volume(&mut reopened, "Shaft"), 53_334.955_030);

    run(&mut s, "timeline.suppress", json!({"feature": f, "suppressed": true}));
    assert_close("suppressed", volume(&mut s, "Shaft"), plain_30());
    run(&mut s, "timeline.suppress", json!({"feature": f, "suppressed": false}));
    assert_close("unsuppressed", volume(&mut s, "Shaft"), 53_334.955_030);
    run(&mut s, "timeline.delete", json!({"feature": f}));
    assert_close("deleted", volume(&mut s, "Shaft"), plain_30());

    // A sketch being edited refuses the command.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let words = refused(&mut s, json!({"edge": EDGE_30}));
    assert!(words.contains("a sketch is being edited: finish it first (sketch.finish)"), "{words}");
}

/// A round on the shaft's far end, made before the groove and deleted after it: the groove is found again and
/// rebuilt on its edge.
#[test]
fn the_groove_rebuilds_after_a_feature_before_it_is_deleted() {
    let mut s = Session::default();
    shaft_30(&mut s);
    let round = feature_of(&run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 60]], "radius": 2})));
    run(&mut s, CMD, json!({"edge": EDGE_30}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    run(&mut s, "timeline.delete", json!({"feature": round}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_close("the groove on the plain shaft", volume(&mut s, "Shaft"), 53_365.553_075);
}

// ---------------------------------------------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn refusals_name_what_to_change() {
    let mut s = Session::default();
    shaft_30(&mut s);
    let pick = "pick the round edge where the outside of a shaft meets the flat face of its shoulder";
    for (p, words) in [
        (json!({"edge": [15, 0, 0]}), format!("`edge`: the edge picked is at the shaft's end: nothing stands out past it; {pick}")),
        (json!({"edge": [20, 0, 40]}), format!("`edge`: the edge picked is at the shaft's end: nothing stands out past it; {pick}")),
        (json!({"edge": [100, 100, 100]}), format!("`edge`: no edge at [100, 100, 100]: {pick}")),
        (
            json!({"edge": EDGE_30, "form": "G"}),
            "`radius`: ISO 18388:2016 has no form G size for a shaft 30 mm across under normal loads (its sizes are for shafts over 3 mm and up to 18 mm): give `radius`, `depth` and `face_depth`".into(),
        ),
        (
            json!({"edge": EDGE_30, "form": "G", "width": 2}),
            "`width` is for forms E and F: form G takes its width from the insert's shape; leave it out".into(),
        ),
        (
            json!({"edge": EDGE_30, "size": "7x7"}),
            "`size`: form E has no 7 x 7 size; its sizes are 0.2x0.1, 0.4x0.2, 0.6x0.2, 0.6x0.3, 0.8x0.3, 1x0.4, 1.2x0.4, 1x0.2, 1.2x0.2, 1.6x0.3, 2.5x0.4 and 4x0.5".into(),
        ),
        (json!({"edge": EDGE_30, "form": "F", "size": "G 0.4 x 0.2"}), "`size` names form G, and `form` is F: give the same letter, or none".into()),
        (
            json!({"edge": EDGE_30, "depth": 15}),
            "`depth` takes the groove to the shaft's axis: it must be less than the shaft's radius, 15 mm".into(),
        ),
    ] {
        let got = refused(&mut s, p.clone());
        assert!(got.contains(&words), "{p}: {got}");
    }
    assert!(!refused(&mut s, json!({})).is_empty());

    // A round face shorter than the groove is wide.
    let mut s = Session::default();
    shaft(&mut s, 30.0, 40.0, 2.0, 20.0);
    let words = refused(&mut s, json!({"edge": [15, 0, 2]}));
    assert!(words.contains("`size` makes the groove 2.5 mm wide along the shaft, more than its round face, 2 mm long"), "{words}");

    // A chamfer or a round already at the shoulder: the edge beside the shaft is not a flat shoulder's.
    for (blend, what) in [("solid.chamfer", "a cone (a chamfer?)"), ("solid.fillet", "curved (a round?)")] {
        let mut s = Session::default();
        shaft_30(&mut s);
        let size = if blend == "solid.chamfer" { json!({"edges": [EDGE_30], "distance": 1}) } else { json!({"edges": [EDGE_30], "radius": 1}) };
        run(&mut s, blend, size);
        let words = refused(&mut s, json!({"edge": [15, 0, 39]}));
        assert!(words.starts_with("`edge`: the face beside the shaft there is ") && words.contains(what), "{blend}: {words}");
    }
}

/// Forms G and H reject a `face_depth` that leaves no positive groove width along the shaft, naming `face_depth`,
/// while a nearby smaller `face_depth` builds a valid closed groove.
#[test]
fn form_g_and_h_reject_non_positive_width_and_build_nearby_positive_width() {
    for form in ["G", "H"] {
        let mut s = Session::default();
        shaft(&mut s, 30.0, 50.0, 40.0, 20.0);
        let words = refused(&mut s, json!({"edge": EDGE_30, "form": form, "radius": 0.4, "depth": 0.2, "face_depth": 2.0}));
        assert!(words.contains("`face_depth`") && words.contains("positive groove width"), "{form}: {words}");

        let r = run(&mut s, CMD, json!({"edge": EDGE_30, "form": form, "radius": 0.4, "depth": 0.2, "face_depth": 1.0}));
        assert!(errors(&s).is_empty(), "{form}: {:?}", errors(&s));
        assert!(r["width"].as_f64().is_some_and(|w| w > 0.0), "{form}: {r}");
        assert_eq!(measure(&mut s, "Shaft")["closed"], json!(true), "{form}");
    }
}

/// Form G's pre-fillet cutting corner lies deeper than its finished floor: a bore whose radius sits between the
/// corner and the floor is refused cleanly instead of letting the fillet miss its edge, while a bore inside the
/// corner builds a closed grooved shaft.
#[test]
fn hollow_shaft_refuses_bore_between_form_g_corner_and_floor() {
    // 30 mm shaft, form G (r=0.4, t1=0.2, t2=0.2): finished floor is at r=14.8 mm, cutting corner at r≈14.59 mm.
    let mut s = Session::default();
    shaft_30(&mut s);
    run(&mut s, "solid.cylinder", json!({"diameter": 29.4, "height": 60, "operation": "cut"}));
    let words = refused(&mut s, json!({"edge": EDGE_30, "form": "G", "radius": 0.4, "depth": 0.2, "face_depth": 0.2}));
    assert!(words.contains("cutting corner") && words.contains("bore"), "{words}");

    // Bore diameter 29.0 mm (r=14.5 mm < 14.59 mm): cutting corner stays in solid material and the round builds.
    let mut s = Session::default();
    shaft_30(&mut s);
    run(&mut s, "solid.cylinder", json!({"diameter": 29.0, "height": 60, "operation": "cut"}));
    run(&mut s, CMD, json!({"edge": EDGE_30, "form": "G", "radius": 0.4, "depth": 0.2, "face_depth": 0.2}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_eq!(measure(&mut s, "Shaft")["closed"], json!(true));
    assert_eq!(measure(&mut s, "Shaft")["faces"], json!(9));
}

/// A relief groove replayed through `timeline.add` without saved `edge_names`/`edge_refs` still captures them and
/// follows an upstream shaft diameter change.
#[test]
fn timeline_add_captures_edge_names_and_follows_diameter_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "30 mm", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d", "height": 40, "body_name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "base": [0, 0, 40], "operation": "join"}));
    let def = json!({
        "type": "relief_groove",
        "edge": EDGE_30,
        "form": "E",
        "load": "normal",
        "standard": "iso_18388_2016",
        "designation": "din_509",
    });
    run(&mut s, "timeline.add", json!({"feature": def}));
    let groove = s.doc.features.last().unwrap();
    assert!(!groove.edge_names.is_empty(), "timeline.add must capture edge_names");
    assert!(!groove.edge_refs.is_empty(), "timeline.add must capture edge_refs");
    assert_close("added on 30 mm", volume(&mut s, "Shaft"), 53_365.553_075);

    run(&mut s, "parameters.change", json!({"name": "d", "expression": "16 mm", "unit": "mm"}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_close("rebuilt on 16 mm", volume(&mut s, "Shaft"), 33_160.754_950);
}

/// When two components hold shafts at the same coordinates and `body` is omitted, capture chooses the active
/// component's shaft just as rebuild does, so the groove cuts the active component's shaft and follows its edits.
#[test]
fn active_component_shaft_wins_capture_when_two_components_share_coordinates() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d_b", "expression": "30 mm", "unit": "mm"}));
    run(&mut s, "component.create", json!({"name": "First"}));
    run(&mut s, "component.activate", json!({"component": "First"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "body_name": "ShaftA"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "base": [0, 0, 40], "operation": "join"}));

    run(&mut s, "component.create", json!({"name": "Second"}));
    run(&mut s, "component.activate", json!({"component": "Second"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d_b", "height": 40, "body_name": "ShaftB"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "base": [0, 0, 40], "operation": "join"}));

    let r = run(&mut s, CMD, json!({"edge": EDGE_30}));
    assert_eq!(r["changed_bodies"], json!(["ShaftB"]), "{r}");
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_close("ShaftA untouched", volume(&mut s, "ShaftA"), plain_30());
    assert_close("ShaftB grooved", volume(&mut s, "ShaftB"), 53_365.553_075);

    // Changing ShaftB's diameter must follow ShaftB's captured edge name, leaving ShaftA untouched.
    run(&mut s, "parameters.change", json!({"name": "d_b", "expression": "16 mm", "unit": "mm"}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_close("ShaftA still untouched", volume(&mut s, "ShaftA"), plain_30());
    assert_close("ShaftB rebuilt on 16 mm", volume(&mut s, "ShaftB"), 33_160.754_950);
}

/// After an upstream diameter change moves the shoulder edge, `timeline.redefine` resubmitting the stored point
/// resolves it through its saved edge identity and succeeds, keeping the groove tracking future changes.
#[test]
fn redefine_preserves_saved_shoulder_edge_after_diameter_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "30 mm", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d", "height": 40, "body_name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "base": [0, 0, 40], "operation": "join"}));
    let f = feature_of(&run(&mut s, CMD, json!({"edge": EDGE_30})));
    assert_close("E on 30 mm", volume(&mut s, "Shaft"), 53_365.553_075);

    // Move the shoulder edge from r=15 to r=16.
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "32 mm", "unit": "mm"}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));

    // Redefine to form F resubmitting the original stored edge [15, 0, 40].
    run(&mut s, "timeline.redefine", json!({"feature": f, "command": CMD, "params": {"edge": EDGE_30, "form": "F"}}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    let FeatureKind::ReliefGroove { form, .. } = last_groove(&s) else { panic!("not a Relief Groove") };
    assert_eq!(*form, GrooveForm::F);
    assert_eq!(measure(&mut s, "Shaft")["faces"], json!(9));

    // A further upstream change still tracks the shoulder edge cleanly.
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "16 mm", "unit": "mm"}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    assert_eq!(measure(&mut s, "Shaft")["closed"], json!(true));
    assert_eq!(measure(&mut s, "Shaft")["faces"], json!(9));
}
