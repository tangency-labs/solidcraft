use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::{EngineError, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn err(s: &mut Session, id: &str, p: Value) -> String {
    match s.execute(id, &p) {
        Ok(v) => panic!("{id} {p} should fail, gave {v}"),
        Err(e) => e.to_string(),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

fn row<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).unwrap_or(&Value::Null)
}

fn expr_of(s: &mut Session, name: &str) -> String {
    let l = run(s, "parameters.list", json!({}));
    row(&l, name)["expression"].as_str().unwrap_or_default().to_string()
}

/// A sketched block 40 x (len / 2) x 10 whose width is an expression of a user parameter.
fn block(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "len", "expression": "60 mm", "comment": "overall length", "favorite": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(s, "sketch.dimension", json!({"entities": ["l2"], "value": "len/2"}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10, "body_name": "Block"}));
}

#[test]
fn width_follows_an_expression() {
    let mut s = Session::default();
    block(&mut s);
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 10.0) < 1e-9);
    let r = run(&mut s, "parameters.change", json!({"name": "len", "expression": "100 mm"}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    assert!(rel(volume(&mut s), 40.0 * 50.0 * 10.0) < 1e-9);
    // Units convert: 4 in = 101.6 mm.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "4 in"}));
    assert!(rel(volume(&mut s), 40.0 * 50.8 * 10.0) < 1e-9);
    // A parameter in inches reads bare numbers as inches.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "5", "unit": "in"}));
    assert!(rel(volume(&mut s), 40.0 * 63.5 * 10.0) < 1e-9);
    let l = run(&mut s, "parameters.list", json!({}));
    // `value` is mm in every reply; the own-unit number is `display_value` (#10747).
    assert_eq!(row(&l, "len")["value"], 127.0, "{l}");
    assert_eq!(row(&l, "len")["display_value"], 5.0, "{l}");
    assert_eq!(row(&l, "len")["unit"], "in");
    // A failing parameter fails the features using it, with its error.
    let e = err(&mut s, "parameters.change", json!({"name": "len", "expression": "5 deg"}));
    assert!(e.contains("expected a length, got an angle"), "{e}");
}

/// #39410: a unit given for a feature's size is used for a plain number, as a user parameter's is.
/// Where it would change another expression, is of another kind or is no unit, it is refused and
/// nothing changes; where it makes no difference it is taken. Capitals and the inch, foot and
/// degree marks are read too, and the unit is saved as an expression reads it.
#[test]
fn a_unit_given_for_a_features_size_is_used_or_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    let value = |s: &mut Session, name: &str| row(&run(s, "parameters.list", json!({"filter": "all"})), name)["value"].as_f64().unwrap();
    for name in ["d1", "h"] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": "5", "unit": "in"}));
        assert!((value(&mut s, name) - 127.0).abs() < 1e-9, "{name}");
    }
    assert!(rel(volume(&mut s), 127.0 * 20.0 * 10.0) < 1e-9);
    for (expression, unit, why) in
        [("h + 1", "in", "write `in` after the numbers in `h + 1`"), ("5", "deg", "`d1` takes a length"), ("5", "furlong", "unknown unit `furlong`")]
    {
        let e = err(&mut s, "parameters.change", json!({"name": "d1", "expression": expression, "unit": unit}));
        assert!(e.contains(why), "{expression} {unit}: {e}");
        assert!((value(&mut s, "d1") - 127.0).abs() < 1e-9, "{expression} {unit}");
    }
    for (expression, unit, want) in [("30 mm", "in", 30.0), ("h / 2", "in", 63.5), ("7", "", 7.0), ("h + 1", "mm", 128.0)] {
        run(&mut s, "parameters.change", json!({"name": "d1", "expression": expression, "unit": unit}));
        assert!((value(&mut s, "d1") - want).abs() < 1e-9, "{expression} {unit}: {}", value(&mut s, "d1"));
    }
    let saved = |s: &mut Session, name: &str| {
        let list = run(s, "parameters.list", json!({"filter": "all"}));
        let row = row(&list, name);
        (row["expression"].as_str().unwrap_or_default().to_string(), row["value"].as_f64().unwrap_or(f64::NAN))
    };
    for units in ["mm", "in"] {
        run(&mut s, "document.units", json!({"units": units}));
        for (number, unit, expression, want) in [
            ("6", "MM", "6 mm", 6.0),
            ("6", " Mm ", "6 mm", 6.0),
            ("6", "\"", "6 in", 152.4),
            ("6", "″", "6 in", 152.4),
            ("6", "IN", "6 in", 152.4),
            ("2", "'", "2 ft", 609.6),
            ("2", "′", "2 ft", 609.6),
        ] {
            run(&mut s, "parameters.change", json!({"name": "d1", "expression": number, "unit": unit}));
            let (e, v) = saved(&mut s, "d1");
            assert!(e == expression && (v - want).abs() < 1e-9, "{number} {unit} in {units}: {e}, {v}");
        }
        for (unit, why) in [("Furlong", "unknown unit `Furlong`"), ("DEG", "`d1` takes a length")] {
            let e = err(&mut s, "parameters.change", json!({"name": "d1", "expression": "6", "unit": unit}));
            assert!(e.contains(why), "{unit} in {units}: {e}");
            assert_eq!(saved(&mut s, "d1").0, "2 ft", "{unit} in {units}");
        }
    }
    // An angle: the taper of an extrude, `d2` after its distance.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "taper": 5}));
    for (number, unit, expression, want) in [("3", "DEG", "3 deg", 3.0), ("4", "°", "4 deg", 4.0), ("6", "Degrees", "6 deg", 6.0)] {
        run(&mut s, "parameters.change", json!({"name": "d2", "expression": number, "unit": unit}));
        let (e, v) = saved(&mut s, "d2");
        assert!(e == expression && (v - want).abs() < 1e-9, "{number} {unit}: {e}, {v}");
    }
    let e = err(&mut s, "parameters.change", json!({"name": "d2", "expression": "6", "unit": "'"}));
    assert!(e.contains("`d2` takes an angle, so its unit can't be `ft`"), "{e}");
}

/// Setting a value back reuses the earlier results and says so: the features it restored are
/// reported next to `recomputed`, so `recomputed: 0` is not mistaken for "nothing changed". A
/// sketch dimension set back solves the sketch again from its current state (value edits
/// continue from the last solved state); the features after it see the same geometry and are
/// restored.
#[test]
fn setting_a_parameter_back_reports_restored_features() {
    let mut s = Session::default();
    block(&mut s);
    let r = run(&mut s, "parameters.change", json!({"name": "len", "expression": "100 mm"}));
    assert_eq!((r["recomputed"].as_u64(), r["restored"].as_u64()), (Some(2), Some(0)), "{r}");
    let r = run(&mut s, "parameters.change", json!({"name": "len", "expression": "60 mm"}));
    assert_eq!((r["recomputed"].as_u64(), r["restored"].as_u64()), (Some(1), Some(1)), "{r}");
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 10.0) < 1e-9);
    let r = run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent": {"distance": "20"}}}));
    assert_eq!((r["recomputed"].as_u64(), r["restored"].as_u64()), (Some(1), Some(0)), "{r}");
    let r = run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent": {"distance": "10"}}}));
    assert_eq!((r["recomputed"].as_u64(), r["restored"].as_u64()), (Some(0), Some(1)), "{r}");
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 10.0) < 1e-9);
}

#[test]
fn feature_inputs_are_named_and_editable() {
    let mut s = Session::default();
    block(&mut s);
    let l = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let dist = l["parameters"].as_array().unwrap().iter().find(|r| r["input"] == "Distance").unwrap().clone();
    assert_eq!(dist["feature"], "Extrude1", "{l}");
    let d = dist["name"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": d, "expression": "len / 3"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 20.0) < 1e-9);
    // Editing the feature keeps its parameter name.
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent": {"distance": "12 mm"}}}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 12.0) < 1e-9);
    assert_eq!(expr_of(&mut s, &d), "12 mm");
    // Another feature can use it.
    run(&mut s, "solid.box", json!({"length": d, "width": 5, "height": 5, "corner": [100, 0, 0]}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 12.0 + 12.0 * 25.0) < 1e-9);
    let u = run(&mut s, "parameters.users", json!({"name": d}));
    assert_eq!(u["users"].as_array().map(Vec::len), Some(1), "{u}");
    assert_eq!(u["drives"].as_array().map(Vec::len), Some(2), "{u}");
    // Feature inputs can't be deleted on their own.
    assert!(err(&mut s, "parameters.delete", json!({"name": d})).contains("feature's input"));
}

#[test]
fn unit_errors_and_cycles_are_refused() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "10 mm"}));
    let e = err(&mut s, "parameters.add", json!({"name": "bad", "expression": "a + 5 deg"}));
    assert!(e.contains("cannot add a length and an angle"), "{e}");
    let e = err(&mut s, "parameters.add", json!({"name": "ang", "expression": "a", "unit": "deg"}));
    assert!(e.contains("expected an angle, got a length"), "{e}");
    assert!(err(&mut s, "parameters.add", json!({"name": "x", "expression": "1", "unit": "furlong"})).contains("unknown unit"));
    run(&mut s, "parameters.add", json!({"name": "b", "expression": "a * 2"}));
    let e = err(&mut s, "parameters.change", json!({"name": "a", "expression": "b + 1"}));
    assert!(e.contains("circular reference: a → b → a"), "{e}");
    assert!(err(&mut s, "parameters.add", json!({"name": "selfref", "expression": "selfref"})).contains("circular"));
    assert!(err(&mut s, "parameters.add", json!({"name": "a", "expression": "1"})).contains("already"));
    assert!(err(&mut s, "parameters.add", json!({"name": "sin", "expression": "1"})).contains("function"));
    assert!(err(&mut s, "parameters.add", json!({"name": "2x", "expression": "1"})).contains("not a valid parameter name"));
    // Units are inferred for new parameters.
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30 deg"}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "b / a"}));
    assert_eq!(s.doc.param("tilt").map(|p| p.unit.as_str()), Some("deg"));
    assert_eq!(s.doc.param("n").map(|p| p.unit.as_str()), Some(""));
    let r = run(&mut s, "expr.evaluate", json!({"expression": "atan2(b; a) + tilt", "kind": "angle"}));
    assert!((r["display_value"].as_f64().unwrap_or(0.0) - (2.0f64.det_atan().to_degrees() + 30.0)).abs() < 1e-9, "{r}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "a + tilt"}));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap_or("").contains("cannot add"), "{r}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "2", "unit": "in"}));
    assert!((r["value"].as_f64().unwrap_or(0.0) - 50.8).abs() < 1e-9, "{r}");
}

/// A product of lengths evaluates as the volume or area it is (#4811), shown in mm³ or mm², and
/// `kind` can ask for a mass, a volume or an area.
#[test]
fn products_of_lengths_evaluate_as_volumes_and_areas() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "10 mm"}));
    let r = run(&mut s, "expr.evaluate", json!({"expression": "a^3"}));
    assert_eq!((r["kind"].as_str(), r["display_value"].as_f64()), (Some("volume"), Some(1000.0)), "{r}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "a * 2 mm", "kind": "area"}));
    assert_eq!((r["kind"].as_str(), r["value"].as_f64()), (Some("area"), Some(20.0)), "{r}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "a^2", "kind": "volume"}));
    assert!(r["error"].as_str().unwrap_or("").contains("expected a volume, got an area"), "{r}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "2", "kind": "mass"}));
    assert_eq!((r["kind"].as_str(), r["value"].as_f64()), (Some("mass"), Some(2000.0)), "a bare mass is kilograms (in grams): {r}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "4", "kind": "number"}));
    assert_eq!((r["kind"].as_str(), r["value"].as_f64()), (Some("unitless"), Some(4.0)), "{r}");
    let e = err(&mut s, "expr.evaluate", json!({"expression": "1", "kind": "weight"}));
    assert!(e.contains("(length, angle, unitless, mass, volume, area or number)"), "{e}");
}

/// Masses, volumes and areas as parameters (#4811): `50 g` is a mass, shown in kilograms; a bare
/// number in a kilogram parameter is kilograms; a unit's name can't be a parameter's; the units
/// are offered as a word is typed; and the table exports and imports with its units.
#[test]
fn mass_volume_and_area_parameters() {
    let mut s = Session::default();
    let r = run(&mut s, "parameters.add", json!({"name": "grease", "expression": "50 g"}));
    assert_eq!((r["unit"].as_str(), r["value"].as_f64(), r["display_value"].as_f64()), (Some("kg"), Some(50.0), Some(0.05)), "{r}");
    run(&mut s, "parameters.add", json!({"name": "kit", "expression": "2", "unit": "kg"}));
    run(&mut s, "parameters.add", json!({"name": "total", "expression": "kit + grease * 4"}));
    run(&mut s, "parameters.add", json!({"name": "sheet", "expression": "2.5 m²"}));
    run(&mut s, "parameters.add", json!({"name": "oil", "expression": "500 ml", "unit": "cm³"}));
    let l = run(&mut s, "parameters.list", json!({}));
    let shown = |n: &str| (row(&l, n)["unit"].as_str().map(str::to_string), row(&l, n)["display_value"].as_f64());
    assert_eq!(shown("kit"), (Some("kg".into()), Some(2.0)), "{l}");
    assert_eq!(shown("total"), (Some("kg".into()), Some(2.2)), "{l}");
    assert_eq!(shown("sheet"), (Some("mm²".into()), Some(2.5e6)), "{l}");
    // A bare number beside a mass means the same in a preview and in the parameter it makes: kg.
    let preview = run(&mut s, "expr.evaluate", json!({"expression": "kit + 1"}));
    let made = run(&mut s, "parameters.add", json!({"name": "more", "expression": "kit + 1"}));
    assert_eq!((preview["value"].as_f64(), preview["display_value"].as_f64()), (Some(3000.0), Some(3.0)), "{preview}");
    assert_eq!((made["unit"].as_str(), made["value"].as_f64(), made["display_value"].as_f64()), (Some("kg"), Some(3000.0), Some(3.0)), "{made}");
    let bare = run(&mut s, "expr.evaluate", json!({"expression": "3", "kind": "mass"}));
    let typed = run(&mut s, "parameters.add", json!({"name": "three", "expression": "3", "unit": "kg"}));
    assert_eq!((bare["value"].as_f64(), typed["value"].as_f64()), (Some(3000.0), Some(3000.0)));
    assert_eq!(shown("oil"), (Some("cm³".into()), Some(500.0)), "{l}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "kit / 2", "unit": "lb"}));
    assert_eq!(r["display_value"].as_f64(), Some(solidcraft_doc::expr::round_reported(1000.0 / 453.592_37)), "reported to 12 digits: {r}");
    let r = run(&mut s, "expr.evaluate", json!({"expression": "kit"}));
    assert_eq!((r["kind"].as_str(), r["display_value"].as_f64()), (Some("mass"), Some(2.0)), "shown in kg: {r}");
    // A mass is not a length, either way round.
    let e = err(&mut s, "parameters.add", json!({"name": "bad", "expression": "kit", "unit": "mm"}));
    assert!(e.contains("expected a length, got a mass"), "{e}");
    let e = err(&mut s, "parameters.change", json!({"name": "kit", "expression": "2 mm"}));
    assert!(e.contains("expected a mass, got a length"), "{e}");
    // A unit's name can't be a parameter's, new or renamed; an unknown unit names the known ones.
    for unit in ["g", "kg", "lb", "ml", "cm³", "m²"] {
        assert!(err(&mut s, "parameters.add", json!({"name": unit, "expression": "1"})).contains("unit name"), "{unit}");
        assert!(err(&mut s, "parameters.rename", json!({"name": "kit", "new_name": unit})).contains("unit name"), "{unit}");
    }
    assert!(err(&mut s, "parameters.add", json!({"name": "x", "expression": "1", "unit": "tonne"})).contains("kg"));
    // The units are offered as the word is typed, with their kind.
    let c = run(&mut s, "parameters.complete", json!({"prefix": "2 * k"}));
    let kg = c["suggestions"].as_array().and_then(|a| a.iter().find(|x| x["text"] == "kg")).cloned();
    assert_eq!(kg.map(|x| (x["kind"].clone(), x["detail"].clone())), Some((json!("unit"), json!("mass"))), "{c}");
    let c = run(&mut s, "parameters.complete", json!({"prefix": "cm"}));
    assert!(c["suggestions"].as_array().is_some_and(|a| a.iter().any(|x| x["text"] == "cm³")), "{c}");
    // Export and import keep the units.
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}))["text"].as_str().unwrap_or_default().to_string();
    assert!(csv.contains("grease,kg,50 g,0.05,,false"), "{csv}");
    let mut t = Session::default();
    run(&mut t, "parameters.import", json!({"text": csv}));
    assert_eq!(t.doc.param("oil").map(|p| p.unit.as_str()), Some("cm³"));
    assert_eq!(t.doc.param_values().0.get("total"), s.doc.param_values().0.get("total"));
}

/// `parameters.change` sends its readers to the guide for the units, so the guide names every
/// unit expressions know.
#[test]
fn the_guide_lists_every_unit() {
    let guide = include_str!("../../../../docs/book/src/guide/parameters.md");
    let change = super::COMMANDS.iter().find(|c| c.id == "parameters.change").map_or("", |c| c.params);
    assert!(change.contains("docs/book/src/guide/parameters.md"), "{change}");
    for (unit, _, _) in solidcraft_doc::expr::UNITS {
        assert!(guide.contains(&format!("`{unit}`")), "{unit} is missing from the guide");
    }
}

#[test]
fn rename_updates_every_reference() {
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "twice", "expression": "len * 2"}));
    let r = run(&mut s, "parameters.rename", json!({"name": "len", "new_name": "length"}));
    assert_eq!(r["references_updated"], 2, "{r}");
    assert_eq!(expr_of(&mut s, "twice"), "length * 2");
    let l = run(&mut s, "parameters.list", json!({"favorites": true}));
    assert_eq!(l["count"], 1, "the favourite follows the rename");
    assert_eq!(row(&l, "length")["comment"], "overall length");
    run(&mut s, "parameters.change", json!({"name": "length", "expression": "80"}));
    assert!(rel(volume(&mut s), 40.0 * 40.0 * 10.0) < 1e-9);
    // Model and feature parameters can be renamed too: dimensions and features follow.
    let dim = s.doc.features.first().and_then(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Sketch { sketch, .. } => sketch.constraints.iter().filter_map(|c| c.param.clone()).next(),
        _ => None,
    });
    let dim = dim.unwrap_or_default();
    run(&mut s, "parameters.change", json!({"name": dim, "new_name": "base_w", "expression": "50"}));
    assert!(rel(volume(&mut s), 50.0 * 40.0 * 10.0) < 1e-9);
    let ext = s.doc.features.get(1).and_then(|f| f.param_names.first().cloned()).unwrap_or_default();
    run(&mut s, "parameters.rename", json!({"name": ext, "new_name": "thick"}));
    run(&mut s, "parameters.change", json!({"name": "thick", "expression": "base_w / 10"}));
    assert!(rel(volume(&mut s), 50.0 * 40.0 * 5.0) < 1e-9);
    assert!(err(&mut s, "parameters.rename", json!({"name": "twice", "new_name": "length"})).contains("already"));
    assert!(err(&mut s, "parameters.rename", json!({"name": "nope", "new_name": "x"})).contains("unknown"));
    // Undo puts the old name back.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.features.get(1).is_some_and(|f| f.param_names.first() == Some(&ext)));
}

#[test]
fn deleting_a_used_parameter_lists_its_users() {
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "spare", "expression": "len + 1"}));
    let e = err(&mut s, "parameters.delete", json!({"name": "len"}));
    assert!(e.contains("parameter spare") && e.contains("parameter d"), "{e}");
    let u = run(&mut s, "parameters.users", json!({"name": "len"}));
    assert_eq!(u["users"].as_array().map(Vec::len), Some(2), "{u}");
    assert_eq!(u["drives"][0]["name"], "Base", "{u}");
    let dim = u["users"].as_array().unwrap().iter().find(|x| x["name"] != "spare").unwrap()["name"].as_str().unwrap().to_string();
    let e = err(&mut s, "parameters.change", json!({"delete": dim}));
    assert!(e.contains("Base dimension"), "{e}");
    run(&mut s, "parameters.delete", json!({"name": "spare"}));
    assert!(s.doc.param("spare").is_none());
    let g = run(&mut s, "parameters.graph", json!({}));
    assert!(g["edges"].as_array().unwrap().iter().any(|e| e[0] == dim.as_str() && e[1] == "len"), "{g}");
    assert!(g["edges"].as_array().unwrap().iter().any(|e| e[0] == "Feature:Base" && e[1] == dim.as_str()), "{g}");
}

/// #12293: a parameter that only a sketch point's coordinate reads lists that sketch in the
/// parameter list's `used_by`, as `parameters.graph` and `parameters.users` already show it.
#[test]
fn a_parameter_read_by_a_sketch_point_lists_the_sketch_as_its_user() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "20 mm"}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["a", 0], ["a", 10], [0, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": "h", "name": "E"}));
    let g = run(&mut s, "parameters.graph", json!({}));
    assert!(g["edges"].as_array().unwrap().iter().any(|e| e[0] == "Feature:S" && e[1] == "a"), "{g}");
    let list = run(&mut s, "parameters.list", json!({"filter": "user"}));
    assert_eq!(row(&list, "a")["used_by"], json!(["Feature:S"]), "{list}");
    // `h` is read through the extrude's named input, not by the extrude itself.
    let h = row(&list, "h")["used_by"].clone();
    assert_eq!(h.as_array().map(Vec::len), Some(1), "{list}");
    assert!(h[0].as_str().is_some_and(|n| n.starts_with('d')), "{list}");
    // The sketch still reads `a` after `a` changes.
    run(&mut s, "parameters.change", json!({"name": "a", "expression": "30 mm"}));
    let list = run(&mut s, "parameters.list", json!({"filter": "user"}));
    assert_eq!(row(&list, "a")["used_by"], json!(["Feature:S"]), "{list}");
}

/// A parameter that only a feature's placement reads (a hole's position, a box's corner) lists
/// that feature in the parameter list's `used_by` and in `parameters.graph`, as
/// `parameters.users` already names it: such a parameter looked unused.
#[test]
fn a_parameter_read_by_a_feature_placement_lists_the_feature_as_its_user() {
    let mut s = Session::default();
    for (name, expression) in [("x_pivot", "12 mm"), ("z_top", "8 mm"), ("x0", "5 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": expression}));
    }
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 8, "corner": ["x0", 0, 0], "name": "Lever"}));
    run(&mut s, "solid.hole", json!({"position": ["x_pivot", 10, 8], "diameter": 4, "name": "Pivot"}));
    run(&mut s, "solid.hole", json!({"position": [35, 10, "z_top"], "diameter": 3, "name": "Cable"}));
    let list = run(&mut s, "parameters.list", json!({"filter": "user"}));
    assert_eq!(row(&list, "x_pivot")["used_by"], json!(["Feature:Pivot"]), "{list}");
    assert_eq!(row(&list, "z_top")["used_by"], json!(["Feature:Cable"]), "{list}");
    assert_eq!(row(&list, "x0")["used_by"], json!(["Feature:Lever"]), "{list}");
    let g = run(&mut s, "parameters.graph", json!({}));
    let edges = g["edges"].as_array().unwrap();
    for (feature, name) in [("Feature:Pivot", "x_pivot"), ("Feature:Cable", "z_top"), ("Feature:Lever", "x0")] {
        assert!(edges.iter().any(|e| e[0] == feature && e[1] == name), "{feature} reads {name}: {g}");
    }
    // `parameters.users` named the hole already; the list now agrees with it.
    let users = run(&mut s, "parameters.users", json!({"name": "x_pivot"}));
    assert!(users["users"].as_array().is_some_and(|u| u.iter().any(|x| x["name"] == "Pivot")), "{users}");
}

/// #39397: a sketch on a drawing sheet uses the design's parameters in its dimensions and point
/// coordinates. Such a parameter looked unused, and deleting it left a drawing that can't be exported.
#[test]
fn a_parameter_read_by_a_sheet_sketch_lists_the_drawing_as_its_user_and_stays() {
    let mut s = Session::default();
    for (name, expression) in [("Width", "40 mm"), ("Up", "150 mm"), ("spare", "1 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": expression}));
    }
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5}));
    let made = run(&mut s, "drawing.create", json!({"name": "Plate"}));
    let sheet_sketch = run(&mut s, "drawing.sketch.create", json!({"owner": made["sheets"][0]["id"]}));
    let line = run(&mut s, "sketch.line", json!({"points": [[60, "Up"], [140, "Up"]], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": [line["curves"][0]], "value": "2 * Width"}));
    run(&mut s, "sketch.finish", json!({}));
    let list = run(&mut s, "parameters.list", json!({"filter": "user"}));
    let g = run(&mut s, "parameters.graph", json!({}));
    for name in ["Width", "Up"] {
        assert_eq!(row(&list, name)["used_by"], json!(["Drawing:Plate"]), "{list}");
        assert!(g["edges"].as_array().unwrap().iter().any(|e| e[0] == "Drawing:Plate" && e[1] == name), "{g}");
        let users = run(&mut s, "parameters.users", json!({"name": name}))["users"].clone();
        assert_eq!(users.as_array().map(Vec::len), Some(1), "{users}");
        assert_eq!(users[0]["type"], "sheet_sketch");
        assert_eq!((&users[0]["drawing"], &users[0]["sketch"]), (&sheet_sketch["drawing"], &sheet_sketch["sketch"]), "{users}");
        let why = err(&mut s, "parameters.delete", json!({"name": name}));
        assert!(why.contains(&format!("`{name}` is used by sketch")) && why.contains("in drawing Plate"), "{why}");
        assert!(s.doc.param(name).is_some());
    }
    assert_eq!(row(&list, "spare")["used_by"], json!([]), "{list}");
    run(&mut s, "parameters.delete", json!({"name": "spare"}));
    // Without the sketch, nothing holds the parameter any more.
    run(&mut s, "drawing.delete", json!({"drawing": "Plate"}));
    run(&mut s, "parameters.delete", json!({"name": "Width"}));
}

/// #4420: sheet metal and plastic rules and the plane of a canvas hold expressions too. Renaming a
/// parameter they use renames it there, and they count as its users (so it can't be deleted).
#[test]
fn rules_and_canvases_follow_a_renamed_parameter() {
    let mut s = Session::default();
    for (name, expression) in [("gauge", "2 mm"), ("lift", "15 mm"), ("taper", "3 deg")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": expression}));
    }
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 0, 4, 0, 0, 0, 2, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png), "plane": "XY", "offset": "lift"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Steel", "thickness": "gauge", "active": true}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 2, "body_name": "Tray"}));
    run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [30, 20, 2], "rule": "Steel"}));
    run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "draft": "taper", "clearance": "gauge / 10"}));
    let users = |s: &mut Session, name: &str| -> Vec<String> {
        let u = run(s, "parameters.users", json!({"name": name}));
        u["users"].as_array().unwrap().iter().map(|x| x["type"].as_str().unwrap_or_default().to_string()).collect()
    };
    assert_eq!(users(&mut s, "gauge"), ["rule", "rule"], "the sheet metal thickness and the plastic clearance");
    assert_eq!(users(&mut s, "lift"), ["canvas"]);
    let e = err(&mut s, "parameters.delete", json!({"name": "taper"}));
    assert!(e.contains("plastic rule Housing (draft)"), "{e}");
    // The sheet metal features rebuild when a rule's parameter changes, so they are what it drives.
    let u = run(&mut s, "parameters.users", json!({"name": "gauge"}));
    assert_eq!(
        u["drives"].as_array().map(|d| d.iter().map(|x| x["name"].clone()).collect::<Vec<_>>()),
        Some(vec![json!("ConvertToSheetMetal1")]),
        "{u}"
    );
    let g = run(&mut s, "parameters.graph", json!({}));
    assert!(g["edges"].as_array().unwrap().iter().any(|e| e[0] == "Feature:ConvertToSheetMetal1" && e[1] == "gauge"), "{g}");
    assert!(!g["edges"].as_array().unwrap().iter().any(|e| e[0] == "Feature:Box1" && e[1] == "gauge"), "{g}");
    // Every field of the shared list follows: `gap` was set through `sheet.manage_rules` too.
    run(&mut s, "parameters.add", json!({"name": "seam", "expression": "0.5 mm"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Steel", "gap": "seam"}));
    run(&mut s, "parameters.rename", json!({"name": "seam", "new_name": "joint_gap"}));
    assert_eq!(s.doc.sheet.rules[0].gap, "joint_gap");
    for (old, new) in [("gauge", "sheet_t"), ("lift", "raise"), ("taper", "draft_angle")] {
        run(&mut s, "parameters.rename", json!({"name": old, "new_name": new}));
    }
    let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failing.is_empty(), "{failing:?}");
    assert_eq!(s.doc.sheet.rules[0].thickness, "sheet_t");
    let housing = s.doc.plastic.rules.iter().find(|r| r.name == "Housing").unwrap();
    assert_eq!((housing.draft.as_str(), housing.clearance.as_str()), ("draft_angle", "sheet_t / 10"));
    assert!(run(&mut s, "plastic.rules", json!({}))["rules"].as_array().unwrap().iter().any(|r| r["name"] == "Housing" && !r["values"].is_null()));
    match &s.doc.canvases[0].plane {
        solidcraft_doc::PlaneRef::Offset { distance, .. } => assert_eq!(distance.as_ref(), "raise"),
        other => panic!("{other:?}"),
    }
    assert_eq!(users(&mut s, "raise"), ["canvas"]);
    // Undo takes the old names back.
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.sheet.rules[0].thickness, "gauge");
}

/// #39394: a change of only the unit of a parameter that a sheet metal rule uses rebuilds the sheet,
/// and a rule that can't be read any more fails at once, not at the next Compute All.
#[test]
fn a_new_unit_alone_rebuilds_the_sheet_metal_of_a_rule() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "0.1", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "0.44", "unit": ""}));
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "t", "k_factor": "k", "bend_radius": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "S", "body_name": "Sheet"}));
    // 60 x 40 mm, first 0.1 in thick, then 0.1 mm.
    assert!(rel(volume(&mut s), 60.0 * 40.0 * 2.54) < 1e-9, "{}", volume(&mut s));
    run(&mut s, "parameters.change", json!({"name": "t", "expression": "0.1", "unit": "mm"}));
    assert!(rel(volume(&mut s), 60.0 * 40.0 * 0.1) < 1e-9, "{}", volume(&mut s));
    // A K-factor is no length: the rule, and so the sheet, can't be worked out.
    let failing = |s: &Session| s.model.results.iter().filter(|r| r.error.is_some()).count();
    assert_eq!(failing(&s), 0);
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "0.44", "unit": "mm"}));
    assert_eq!(failing(&s), 1);
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "0.44", "unit": ""}));
    assert_eq!(failing(&s), 0);
}

/// #39394: the same for a plastic rule: a draft of 0.03 is degrees, and 0.03 rad is 1.72 degrees.
#[test]
fn a_new_unit_alone_rebuilds_the_plastic_features_of_a_rule() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "taper", "expression": "0.03", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 3, "body_name": "Plate"}));
    run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "draft": "taper"}));
    run(&mut s, "plastic.assign_rule", json!({"bodies": ["Plate"], "rule": "Housing"}));
    run(&mut s, "plastic.boss", json!({"position": [30, 30, 3], "diameter": 10, "height": 12}));
    // The plate and a cone frustum: radius 5 at the foot, less the draft at the top.
    let want = |draft: f64| {
        let top = 5.0 - 12.0 * draft.det_tan();
        60.0 * 60.0 * 3.0 + std::f64::consts::PI * 12.0 / 3.0 * (25.0 + 5.0 * top + top * top)
    };
    assert!(rel(volume(&mut s), want(0.03f64.to_radians())) < 1e-4, "{}", volume(&mut s));
    run(&mut s, "parameters.change", json!({"name": "taper", "expression": "0.03", "unit": "rad"}));
    assert!(rel(volume(&mut s), want(0.03)) < 1e-4, "{} {}", volume(&mut s), want(0.03));
}

/// #9623: outside a rule's own `thickness`, `Thickness` is the rule's thickness, not a design
/// parameter of that name: renaming that parameter leaves it, and it doesn't count as a user.
#[test]
fn a_rules_own_thickness_is_not_a_parameter_named_thickness() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Thickness", "expression": "2 mm"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "Thickness", "bend_radius": "Thickness", "active": true}));
    run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "thickness": "3 mm", "clearance": "Thickness / 10"}));
    let u = run(&mut s, "parameters.users", json!({"name": "Thickness"}));
    let fields: Vec<String> = u["users"].as_array().unwrap().iter().map(|x| x.to_string()).collect();
    assert_eq!(fields.len(), 1, "only the sheet metal rule's thickness: {u}");
    run(&mut s, "parameters.rename", json!({"name": "Thickness", "new_name": "Gauge"}));
    let r = &s.doc.sheet.rules[0];
    assert_eq!((r.thickness.as_str(), r.bend_radius.as_str(), r.gap.as_str()), ("Gauge", "Thickness", "Thickness"));
    let housing = s.doc.plastic.rules.iter().find(|r| r.name == "Housing").unwrap();
    assert_eq!(housing.clearance, "Thickness / 10");
}

/// #9623: renaming a parameter to `Thickness` is refused while a rule field other than its own
/// thickness uses it (that field would then read the rule's thickness), and nothing changes.
#[test]
fn renaming_to_thickness_is_refused_where_a_rule_would_read_its_own() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Factor", "expression": "0.3", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "Gauge", "expression": "2 mm"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "Gauge", "k_factor": "Factor", "active": true}));
    let before = s.doc.clone();
    let e = err(&mut s, "parameters.rename", json!({"name": "Factor", "new_name": "Thickness"}));
    assert!(e.contains("sheet metal rule R (k_factor)"), "{e}");
    assert!(s.doc == before, "a refused rename changes nothing");
    // Used only by a rule's own thickness, the rename goes through.
    run(&mut s, "parameters.rename", json!({"name": "Gauge", "new_name": "Thickness"}));
    assert_eq!((s.doc.sheet.rules[0].thickness.as_str(), s.doc.sheet.rules[0].k_factor.as_str()), ("Thickness", "Factor"));
}

#[test]
fn favorites_comments_and_completion() {
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "parameters.favorite", json!({"name": "len", "favorite": false}));
    assert_eq!(run(&mut s, "parameters.list", json!({"favorites": true}))["count"], 0);
    let ext = s.doc.features.get(1).and_then(|f| f.param_names.first().cloned()).unwrap_or_default();
    run(&mut s, "parameters.comment", json!({"name": ext, "comment": "plate thickness"}));
    let l = run(&mut s, "parameters.list", json!({}));
    assert_eq!(row(&l, &ext)["comment"], "plate thickness");
    let c = run(&mut s, "parameters.complete", json!({"prefix": "2 * le"}));
    assert_eq!(c["word"], "le");
    assert_eq!(c["suggestions"][0]["text"], "len", "{c}");
    let c = run(&mut s, "parameters.complete", json!({"prefix": "at"}));
    assert!(c["suggestions"].as_array().unwrap().iter().any(|x| x["text"] == "atan2("), "{c}");
}

/// #29737: a text parameter's suggestion shows its words, quoted, beside the expression it was
/// typed as (`x038-007 = 'x038-007'`, `'SN-' + number(k, 0) = 'SN-3'`), not "error" for a number it
/// has none of; a number parameter still shows its value and unit.
#[test]
fn a_text_parameter_completes_with_its_words() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "3 mm"}));
    run(&mut s, "parameters.add", json!({"name": "p_SerialNo", "unit": "text", "expression": "x038-007"}));
    run(&mut s, "parameters.add", json!({"name": "p_Label", "unit": "text", "expression": "'SN-' + number(k, 0)"}));
    let c = run(&mut s, "parameters.complete", json!({"prefix": "p_"}));
    let detail = |name: &str| c["suggestions"].as_array().unwrap().iter().find(|x| x["text"] == name).map(|x| x["detail"].clone());
    assert_eq!(detail("p_SerialNo"), Some(json!("x038-007 = 'x038-007'")), "{c}");
    assert_eq!(detail("p_Label"), Some(json!("'SN-' + number(k, 0) = 'SN-3'")), "{c}");
    let c = run(&mut s, "parameters.complete", json!({"prefix": "k"}));
    assert!(c["suggestions"].as_array().unwrap().iter().any(|x| x["text"] == "k" && x["detail"] == "3 mm = 3.0000 mm"), "{c}");
    // One that can't be worked out says so, not its expression in quotes as if those were its
    // words (#29737 review).
    let rows = s.doc.param_completion_rows_with(None);
    let mut broken = rows.iter().find(|r| r.name == "p_Label").cloned().unwrap();
    broken.error = Some("too long".into());
    let c = super::completions(&[broken], "p_L");
    assert_eq!(c.suggestions[0].detail, "'SN-' + number(k, 0) = error");
}

/// #2757: a parameter is suggested for a word anywhere in its name, not only at its start;
/// names that start with the word come first. Functions still match from the start.
#[test]
fn completion_matches_parameters_anywhere_in_their_name() {
    let mut s = Session::default();
    for (name, e) in [("cab_side_thickness", "18 mm"), ("side", "40 mm"), ("door_width", "300 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": e}));
    }
    let texts = |c: &Value| -> Vec<String> {
        c["suggestions"].as_array().unwrap().iter().filter(|x| x["kind"] == "parameter").map(|x| x["text"].as_str().unwrap().to_string()).collect()
    };
    let c = run(&mut s, "parameters.complete", json!({"prefix": "2 * side"}));
    assert_eq!(texts(&c), ["side", "cab_side_thickness"], "the name starting with it first: {c}");
    let c = run(&mut s, "parameters.complete", json!({"prefix": "THICK"}));
    assert_eq!(texts(&c), ["cab_side_thickness"], "any case: {c}");
    assert!(texts(&run(&mut s, "parameters.complete", json!({"prefix": "xyz"}))).is_empty());
    // #11978: the starts of the name's words, in order, find it; out of order they don't.
    let c = run(&mut s, "parameters.complete", json!({"prefix": "2 * cabthi"}));
    assert_eq!(texts(&c), ["cab_side_thickness"], "{c}");
    assert_eq!(texts(&run(&mut s, "parameters.complete", json!({"prefix": "doowid"}))), ["door_width"]);
    assert!(texts(&run(&mut s, "parameters.complete", json!({"prefix": "thicab"}))).is_empty());
    // A match by word starts alone comes after every name that contains the word, even a
    // favourite: `inner_diameter` has no `id` in it.
    run(&mut s, "parameters.add", json!({"name": "inner_diameter", "expression": "6 mm"}));
    run(&mut s, "parameters.favorite", json!({"name": "inner_diameter", "favorite": true}));
    let c = run(&mut s, "parameters.complete", json!({"prefix": "id"}));
    assert_eq!(texts(&c), ["cab_side_thickness", "side", "door_width", "inner_diameter"], "{c}");
    // Functions keep matching from the start: `in` is not `sin(`.
    let c = run(&mut s, "parameters.complete", json!({"prefix": "in"}));
    assert!(!c["suggestions"].as_array().unwrap().iter().any(|x| x["text"] == "sin("), "{c}");

    // The expression boxes ask for several prefixes at once, with the parameters listed once
    // for them all: each answer is the command's for that prefix.
    let prefixes: Vec<String> = ["", "2 * side", "THICK", "id", "in", "m", "xyz"].iter().map(|p| p.to_string()).collect();
    let each = crate::parameter_completions(&s, &prefixes);
    let asked: Vec<Value> = prefixes.iter().map(|p| run(&mut s, "parameters.complete", json!({"prefix": p}))).collect();
    assert_eq!(each, asked);
}

/// #29569: the driving dimension, its measured diagonal and the extrusion each belong to
/// the feature that defines them. The user parameter supplies 3 cm and the sketch reads 30 mm.
#[test]
fn export_include_model_reports_owners_expressions_and_values_in_each_rows_unit() {
    let mut s = Session::default();
    let sketch = "@Base, \"XY\"";
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "3 cm", "unit": "cm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    let width = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "span"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.rename", json!({"name": width["param"], "new_name": "panel_width"}));
    run(&mut s, "solid.extrude", json!({"distance": "diag / 2", "body_name": "Block"}));
    let before = s.doc.to_json();

    let plain = run(&mut s, "parameters.export", json!({"format": "json"}));
    let user: Vec<Value> = serde_json::from_str(plain["text"].as_str().unwrap()).unwrap();
    assert_eq!(user, [json!({"name": "span", "expression": "3 cm", "unit": "cm", "value": 3.0, "comment": "", "favorite": false})]);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.json");
    let report = run(&mut s, "parameters.export", json!({"include_model": true, "path": path}));
    assert_eq!(report["text"], std::fs::read_to_string(path).unwrap());
    let rows: Vec<Value> = serde_json::from_str(report["text"].as_str().unwrap()).unwrap();
    let named = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap();
    let span = named("span");
    assert_eq!(span["source"], "user");
    assert!(span["owner"].is_null());
    assert_eq!(span["unit"], "cm");
    assert_eq!(span["value"], 3.0);
    let width = named("panel_width");
    assert_eq!(width["source"], "sketch");
    assert_eq!(width["owner"], sketch);
    assert_eq!(width["expression"], "span");
    assert_eq!(width["value"], 30.0);
    assert_eq!(width["unit"], "mm");
    let diag = named("diag");
    assert_eq!(diag["source"], "driven");
    assert_eq!(diag["owner"], sketch);
    assert_eq!(diag["expression"], "(driven)");
    assert_eq!(diag["value"], 50.0);
    let depth = rows.iter().find(|r| r["input"] == "Distance").unwrap();
    assert_eq!(depth["source"], "feature");
    assert_eq!(depth["owner"], "Extrude1");
    assert_eq!(depth["expression"], "diag / 2");
    assert_eq!(depth["value"], 25.0);
    let name = depth["name"].as_str().unwrap();

    let table = run(&mut s, "parameters.export", json!({"include_model": true}));
    let csv = table["text"].as_str().unwrap();
    assert!(csv.starts_with("name,unit,expression,value,comment,favorite,source,owner,input\n"));
    assert!(csv.contains("span,cm,3 cm,3,,false,user,,\n"), "{csv}");
    // Owners get the same formula guard and quoting as the other text columns.
    assert!(csv.contains(r#"panel_width,mm,span,30,,false,sketch,"'@Base, ""XY""","#), "{csv}");
    assert!(csv.contains(r#"diag,mm,(driven),50,,false,driven,"'@Base, ""XY""",Driven Dimension"#), "{csv}");
    assert!(csv.contains(&format!("{name},mm,diag / 2,25,,false,feature,Extrude1,Distance\n")), "{csv}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn export_include_model_is_opt_in_even_without_user_parameters() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    for (format, empty) in [("csv", "name,unit,expression,value,comment,favorite\n"), ("json", "[]")] {
        assert_eq!(run(&mut s, "parameters.export", json!({"format": format}))["text"], empty);
        assert_eq!(run(&mut s, "parameters.export", json!({"format": format, "include_model": false}))["text"], empty);
        let full = run(&mut s, "parameters.export", json!({"format": format, "include_model": true}));
        assert!(full["text"].as_str().unwrap().contains("Box1"), "{full}");
    }
    assert!(err(&mut s, "parameters.export", json!({"include_model": "all"})).contains("include_model"));
}

#[test]
fn csv_and_json_round_trip() {
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "note", "expression": "len / 4", "comment": "has, a \"comma\""}));
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}))["text"].as_str().unwrap_or_default().to_string();
    assert!(csv.contains("note,mm,len / 4,15,\"has, a \"\"comma\"\"\",false"), "{csv}");
    let json_text = run(&mut s, "parameters.export", json!({"format": "json"}))["text"].as_str().unwrap_or_default().to_string();

    let mut t = Session::default();
    run(&mut t, "parameters.import", json!({"text": csv}));
    assert_eq!(t.doc.param("note").map(|p| p.comment.as_str()), Some("has, a \"comma\""));
    let mut u = Session::default();
    run(&mut u, "parameters.import", json!({"text": json_text}));
    assert_eq!(u.doc.param("note").map(|p| p.expr.as_str()), Some("len / 4"));

    // Importing into the design updates values and rebuilds; all or nothing.
    run(&mut s, "parameters.import", json!({"text": "name,expression\nlen,80 mm\nextra,3\n"}));
    assert!(rel(volume(&mut s), 40.0 * 40.0 * 10.0) < 1e-9);
    assert!(s.execute("parameters.import", &json!({"text": "name,expression\nlen,90 mm\nbroken,len + 1 deg\n"})).is_err());
    assert_eq!(s.doc.param("len").map(|p| p.expr.as_str()), Some("80 mm"));
    assert!(matches!(s.execute("parameters.import", &json!({})), Err(EngineError::BadParams { .. })));

    let dir = std::env::temp_dir().join(format!("solidcraft-params-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("p.json");
    let r = run(&mut s, "parameters.export", json!({"path": path.to_string_lossy()}));
    assert_eq!(r["format"], "json");
    let mut v = Session::default();
    run(&mut v, "parameters.import", json!({"path": path.to_string_lossy()}));
    assert_eq!(v.doc.param("len").map(|p| p.expr.as_str()), Some("80 mm"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Export writes a `favorite` column and field; import reads it back, so a favourite stays one.
#[test]
fn favorites_survive_export_and_import() {
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "parameters.favorite", json!({"name": "len", "favorite": false}));
    run(&mut s, "parameters.add", json!({"name": "note", "expression": "len / 4", "favorite": true}));
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}))["text"].as_str().unwrap_or_default().to_string();
    let json_text = run(&mut s, "parameters.export", json!({"format": "json"}))["text"].as_str().unwrap_or_default().to_string();
    for (format, text) in [("csv", csv.clone()), ("json", json_text)] {
        let mut t = Session::default();
        run(&mut t, "parameters.import", json!({"text": text}));
        let marked: Vec<_> = t.doc.param_rows().into_iter().filter(|r| r.favorite).map(|r| r.name).collect();
        assert_eq!(marked, ["note"], "{format}");
    }
    // A column that says `false` clears a mark; a table without the column leaves marks alone.
    run(&mut s, "parameters.import", json!({"text": "name,expression,favorite\nnote,len / 4,false\n"}));
    assert!(!s.doc.param_rows().iter().any(|r| r.favorite));
    run(&mut s, "parameters.favorite", json!({"name": "note"}));
    run(&mut s, "parameters.import", json!({"text": "name,expression\nnote,len / 5\n"}));
    assert!(s.doc.param_rows().iter().any(|r| r.name == "note" && r.favorite));
    // A mark that is neither true nor false is refused, and nothing changes.
    let refused = err(&mut s, "parameters.import", json!({"text": "name,expression,favorite\nnote,len / 6,maybe\n"}));
    assert!(refused.contains("favorite"), "{refused}");
    assert_eq!(s.doc.param("note").map(|p| p.expr.as_str()), Some("len / 5"));
}

/// An import sets values as `parameters.change` does, so the configuration rules apply to it too:
/// a switch parameter switches its features, and a limit marked `enforce_on_edit` holds.
#[test]
fn an_import_follows_the_configuration_rules_as_a_change_does() {
    // A 10 mm cube with a 4 mm hole that `Enable` = 0 switches off; `W` is held between 5 and 40 mm.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Enable", "expression": "1", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.hole", json!({"position": [5, 5, 10], "diameter": 4, "name": "Hole"}));
    let hole = s.doc.features.last().map_or(0, |f| f.id);
    run(&mut s, "config.configure", json!({"params": ["Enable", "W"], "features": ["Hole"]}));
    let off = json!({"type": "parameter", "parameter": "Enable", "operator": "eq", "expression": "0"});
    run(
        &mut s,
        "config.rule",
        json!({"rule": {"id": "off", "name": "Hole off", "enabled": true, "condition": off,
            "effect": {"type": "drive_suppression", "feature": hole, "value": true}}}),
    );
    run(
        &mut s,
        "config.rule",
        json!({"rule": {"id": "range", "name": "Width range", "enforce_on_edit": true, "condition": {"type": "always"},
            "effect": {"type": "parameter_range", "parameter": "W", "minimum": "5 mm", "maximum": "40 mm"}}}),
    );
    let drilled = volume(&mut s);
    assert!(drilled < 900.0, "the hole is cut: {drilled}");

    // A value outside the limit refuses the whole table, as `parameters.change` refuses the edit.
    let refused = err(&mut s, "parameters.import", json!({"text": "name,expression\nEnable,0\nW,90 mm\n"}));
    assert!(refused.contains("Width range"), "{refused}");
    assert!(refused.contains("W = 90 mm"), "{refused}");
    assert_eq!((expr_of(&mut s, "Enable"), expr_of(&mut s, "W")), ("1".to_string(), "10 mm".to_string()));
    assert!(rel(volume(&mut s), drilled) < 1e-9);

    let r = run(&mut s, "parameters.import", json!({"text": "name,expression\nEnable,0\n"}));
    assert_eq!(r["switched"], json!([{"feature": hole, "name": "Hole", "suppressed": true}]), "{r}");
    assert!(rel(volume(&mut s), 1000.0) < 1e-9, "the hole is off: {}", volume(&mut s));
    // One undo takes back the imported value and the switch.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(expr_of(&mut s, "Enable"), "1");
    assert!(rel(volume(&mut s), drilled) < 1e-9);
}

/// A design whose only parameters are its dimensions (a sketch's dimensions, an extrude's
/// distance) exports an empty table, since export writes user parameters only. The reply says
/// so: how many dimension parameters were left out, and a note on what to do (#28815). With
/// `include_model` none is left out and there is no note. With a user parameter in the design
/// the export has rows and no note, and the count is the same.
#[test]
fn an_export_with_only_dimension_parameters_says_why_it_is_empty() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 30}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Block"}));
    let count = |s: &mut Session, filter: &str| run(s, "parameters.list", json!({"filter": filter}))["count"].as_u64().unwrap_or(0);
    assert_eq!(count(&mut s, "user"), 0);
    // The extrude's distance at least.
    let dimensions = count(&mut s, "feature") + count(&mut s, "sketch");
    assert!(dimensions >= 1, "{dimensions}");
    let note = format!(
        "No user parameters to export. This design has {dimensions} dimension parameters (feature or sketch), which export \
         writes only with `include_model` (a report, not for import); add user parameters in the Parameters window to export \
         them."
    );
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}));
    assert_eq!(csv["text"], "name,unit,expression,value,comment,favorite\n", "{csv}");
    assert_eq!(csv["not_exported"], dimensions, "{csv}");
    assert_eq!(csv["note"], note.as_str(), "{csv}");
    let json_text = run(&mut s, "parameters.export", json!({"format": "json"}));
    assert_eq!(json_text["text"], "[]", "{json_text}");
    assert_eq!(json_text["note"], note.as_str(), "{json_text}");
    // The report writes them all: nothing is left out and there is nothing to explain.
    for format in ["csv", "json"] {
        let r = run(&mut s, "parameters.export", json!({"format": format, "include_model": true}));
        assert_eq!(r["not_exported"], 0, "{r}");
        assert!(r.get("note").is_none(), "{r}");
    }

    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "2 mm"}));
    for format in ["csv", "json"] {
        let r = run(&mut s, "parameters.export", json!({"format": format}));
        assert!(r["text"].as_str().is_some_and(|t| t.contains("gap")), "{r}");
        assert!(r.get("note").is_none(), "{r}");
        assert_eq!(r["not_exported"], dimensions, "{r}");
    }
}

/// A named driven dimension is a dimension parameter too: a design whose only parameter is one
/// exports an empty table and says why, counting it (#28815).
#[test]
fn an_export_with_only_a_driven_dimension_says_why_it_is_empty() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
    run(&mut s, "sketch.finish", json!({}));
    let count = |s: &mut Session, filter: &str| run(s, "parameters.list", json!({"filter": filter}))["count"].as_u64().unwrap_or(0);
    assert_eq!(count(&mut s, "user"), 0);
    assert_eq!(count(&mut s, "driven"), 1);
    let dimensions = count(&mut s, "feature") + count(&mut s, "sketch") + 1;
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}));
    assert_eq!(csv["text"], "name,unit,expression,value,comment,favorite\n", "{csv}");
    assert_eq!(csv["not_exported"], dimensions, "{csv}");
    assert!(csv["note"].as_str().is_some_and(|n| n.starts_with("No user parameters to export.")), "{csv}");
}

/// One dimension parameter is named in the singular.
#[test]
fn the_export_note_counts_one_dimension_parameter_in_the_singular() {
    assert!(super::export_note(1).contains("This design has 1 dimension parameter (feature or sketch)"));
    assert!(super::export_note(2).contains("This design has 2 dimension parameters (feature or sketch)"));
}

#[test]
fn json_import_resolves_forward_references() {
    let mut session = Session::default();
    let rows = json!([
        {"name": "panel_width", "unit": "in", "expression": "opening_width - (panel_thickness * 2)"},
        {"name": "opening_width", "unit": "in", "expression": "24 in"},
        {"name": "panel_thickness", "unit": "in", "expression": "3/4 in"},
        {"name": "panel_angle", "expression": "door_angle + 15 deg"},
        {"name": "door_angle", "expression": "30 deg"}
    ]);

    run(&mut session, "parameters.import", json!({"text": rows.to_string()}));

    let (values, errors) = session.doc.param_values();
    assert!(errors.is_empty(), "{errors:?}");
    // Inch and angle conversions can round at the last bit on different platforms.
    for (name, expected) in [("panel_width", 22.5), ("panel_angle", 45.0)] {
        let actual = session.doc.param_display_value(&values, name).expect("imported parameter has a value");
        assert!(rel(actual, expected) < 1e-12, "{name}: expected {expected}, got {actual}");
    }
}

#[test]
fn parameter_import_preserves_input_and_existing_table_order() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "existing", "expression": "1"}));
    let rows = json!([
        {"name": "a", "expression": "b + 1 mm"},
        {"name": "b", "expression": "2 mm"},
        {"name": "c", "expression": "3 mm"}
    ]);
    let imported = run(&mut s, "parameters.import", json!({"text": rows.to_string()}));
    assert_eq!(imported["imported"], json!(["a", "b", "c"]));
    let names: Vec<_> = s.doc.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["existing", "a", "b", "c"]);
    assert_eq!(row(&run(&mut s, "parameters.list", json!({})), "a")["value"], 3.0);
}

/// Forward references resolve through a chain of any length. The rows stay in the file's order,
/// and in that order a chain of more than 512 rows was refused: "parameters nested too deeply".
#[test]
fn parameter_import_resolves_a_long_chain_of_forward_references() {
    let rows: Vec<String> = (0..600).rev().map(|i| if i == 0 { "p0,1".to_string() } else { format!("p{i},p{} + 1", i - 1) }).collect();
    let mut s = Session::default();
    let imported = run(&mut s, "parameters.import", json!({"text": format!("name,expression\n{}\n", rows.join("\n"))}));
    assert_eq!(imported["imported"].as_array().map(Vec::len), Some(600));
    assert_eq!(s.doc.params.first().map(|p| p.name.as_str()), Some("p599"));
    let (values, errors) = s.doc.param_values();
    assert_eq!(errors.iter().next(), None);
    assert_eq!(values.get("p599").map(|v| v.v), Some(600.0));
}

#[test]
fn parameter_import_keeps_last_duplicate_and_inherited_metadata() {
    let mut s = Session::default();
    let rows = json!([
        {"name": "a", "expression": "b", "unit": "", "comment": "kept"},
        {"name": "b", "expression": "a", "unit": ""},
        {"name": "a", "expression": "1", "unit": ""}
    ]);
    run(&mut s, "parameters.import", json!({"text": rows.to_string()}));
    let list = run(&mut s, "parameters.list", json!({}));
    assert_eq!(row(&list, "a")["value"], 1.0);
    assert_eq!(row(&list, "b")["value"], 1.0);
    assert_eq!(row(&list, "a")["comment"], "kept");
    let rows = json!([
        {"name": "a", "expression": "c", "unit": ""},
        {"name": "a", "expression": "5", "unit": ""},
        {"name": "c", "expression": "7", "unit": ""}
    ]);
    run(&mut s, "parameters.import", json!({"text": rows.to_string()}));
    assert_eq!(row(&run(&mut s, "parameters.list", json!({})), "a")["value"], 5.0);
}

#[test]
fn parameter_import_keeps_text_literal_with_explicit_or_inherited_unit() {
    let mut s = Session::default();
    let rows = json!([{"name": "label", "unit": "Text", "expression": "label"}]);
    run(&mut s, "parameters.import", json!({"text": rows.to_string()}));
    assert_eq!(s.doc.text_param("label").unwrap().text, "label");
    // An existing text parameter stays text when unit is omitted.
    run(&mut s, "parameters.import", json!({"text": "name,expression\nlabel,label\n"}));
    let exported = run(&mut s, "parameters.export", json!({"format": "csv"}));
    let mut fresh = Session::default();
    run(&mut fresh, "parameters.import", json!({"text": exported["text"]}));
    assert_eq!(fresh.doc.text_param("label").unwrap().text, "label");
    // The second definition inherits the first definition's text unit.
    let rows = json!([
        {"name": "other", "unit": "text", "expression": "first"},
        {"name": "other", "expression": "other"}
    ]);
    run(&mut fresh, "parameters.import", json!({"text": rows.to_string()}));
    assert_eq!(fresh.doc.text_param("other").unwrap().text, "other");
}

#[test]
fn parameter_import_rejects_final_cycles_and_oversized_expressions_atomically() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "existing", "expression": "1"}));
    let before = s.doc.to_json();
    for rows in [
        json!([{"name": "a", "expression": "b"}, {"name": "b", "expression": "a"}]),
        json!([{"name": "a", "expression": "x".repeat(4097)}]),
        json!([{"name": "a", "expression": "1", "unit": "invalid"}, {"name": "a", "expression": "2"}]),
    ] {
        assert!(s.execute("parameters.import", &json!({"text": rows.to_string()})).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
}

/// A value a spreadsheet would run as a formula is exported as text, with a `'` first, and
/// imports back as it was (#12728). A plain number keeps its sign, and `;` makes a field quoted.
#[test]
fn csv_keeps_formulas_as_text_and_imports_them_back() {
    let mut s = Session::default();
    let rows = [("d3", "4", "plain"), ("a", "=d3", "+2 for the fit"), ("b", "=5", "'=kept"), ("c", "-5 mm", "@x"), ("e", "6", "one; two")];
    for (name, expression, comment) in rows {
        run(&mut s, "parameters.add", json!({"name": name, "expression": expression, "comment": comment}));
    }
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}))["text"].as_str().unwrap_or_default().to_string();
    for written in [",'=d3,", ",'+2 for the fit,", ",'=5,", ",''=kept,", ",'-5 mm,-5,'@x,", ",\"one; two\","] {
        assert!(csv.contains(written), "{written}: {csv}");
    }
    let mut t = Session::default();
    run(&mut t, "parameters.import", json!({"text": csv}));
    for (name, _, comment) in rows {
        let (before, after) = (s.doc.param(name), t.doc.param(name));
        assert_eq!(after.map(|p| (p.expr.as_str(), p.comment.as_str())), before.map(|p| (p.expr.as_str(), comment)), "{name}: {csv}");
    }
}

#[test]
fn csv_round_trips_comments_with_line_breaks() {
    for comment in ["line one\nline two", "\r\nfirst, \"quoted\"\r\n\r\nlast\r\n", "one\rtwo"] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "L", "expression": "30", "comment": comment}));
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "10"}));
        let exported = run(&mut s, "parameters.export", json!({"format": "csv"}));

        let mut fresh = Session::default();
        let imported = run(&mut fresh, "parameters.import", json!({"text": exported["text"]}));
        assert_eq!(imported["imported"], json!(["L", "W"]));
        let list = run(&mut fresh, "parameters.list", json!({}));
        assert_eq!(row(&list, "L")["comment"], comment);
        assert_eq!(row(&list, "L")["value"], 30.0);
        assert_eq!(row(&list, "W")["value"], 10.0);
    }
}

#[test]
fn csv_import_accepts_a_bom_before_the_header() {
    let mut s = Session::default();
    let csv = "\u{feff}\"NAME\",expression\r\n\r\nA,5";
    let imported = run(&mut s, "parameters.import", json!({"text": csv}));
    assert_eq!(imported["imported"], json!(["A"]));
    assert_eq!(row(&run(&mut s, "parameters.list", json!({})), "A")["value"], 5.0);
}

/// Windows Notepad and others put a byte order mark in front of a `.json` file. The list is still
/// JSON, not a CSV with odd quoting.
#[test]
fn json_import_accepts_a_bom_before_the_list() {
    let mut s = Session::default();
    let json = "\u{feff}\r\n[{\"name\":\"A\",\"expression\":\"5\"}]";
    let imported = run(&mut s, "parameters.import", json!({"text": json}));
    assert_eq!(imported["imported"], json!(["A"]));
    assert_eq!(row(&run(&mut s, "parameters.list", json!({})), "A")["value"], 5.0);
}

#[test]
fn csv_import_with_an_unclosed_quote_leaves_parameters_alone() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10"}));
    let before = s.doc.to_json();
    let csv = "name,expression,comment\nL,30,updated\nW,5,\"unfinished\n";
    assert!(s.execute("parameters.import", &json!({"text": csv})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

/// A spreadsheet set to German, French or Spanish saves a CSV with `;` between columns and a decimal
/// comma inside numbers. It is read, and a `;` or `,` inside a quoted comment stays in the comment.
#[test]
fn a_semicolon_separated_csv_is_imported_with_its_decimal_commas() {
    let mut s = Session::default();
    let csv = "name;expression;comment\nlen;2,5 mm;\"a; b, c\"\nwide;len * 2;\n";
    run(&mut s, "parameters.import", json!({"text": csv}));
    assert_eq!(expr_of(&mut s, "len"), "2,5 mm");
    assert_eq!(expr_of(&mut s, "wide"), "len * 2");
    assert_eq!(s.doc.param("len").map(|p| p.comment.as_str()), Some("a; b, c"));
    let (values, errors) = s.doc.param_values();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        values.get("wide").and_then(|v| v.to_kind(solidcraft_doc::expr::Kind::Length).ok()).is_some_and(|mm| (mm - 5.0).abs() < 1e-9),
        "{values:?}"
    );
}

/// #8960: the text marker accepts ASCII case variants without changing numeric units.
#[test]
fn text_parameter_imports_accept_mixed_case_units() {
    for unit in ["text", "Text", "TEXT", "tExT", " Text "] {
        let csv = format!("name,unit,expression,comment\nwidth,in,1,numeric control\nverID,{unit},\"\"\"REV-A\"\"\",quoted label\n");
        let json_text = json!([
            {"name": "width", "unit": "in", "expression": "1", "comment": "numeric control"},
            {"name": "verID", "unit": unit, "expression": "\"REV-A\"", "comment": "quoted label"}
        ])
        .to_string();
        for text in [csv, json_text] {
            let mut s = Session::default();
            // Check both adding and updating a text parameter through the import command.
            for expected in ["REV-A", "REV-B"] {
                let r = run(&mut s, "parameters.import", json!({"text": text.replace("REV-A", expected)}));
                assert_eq!(r["imported"], json!(["width", "verID"]));
                assert_eq!(r["errors"], json!([]));
                let list = run(&mut s, "parameters.list", json!({}));
                assert_eq!(list["count"], 2);
                let label = row(&list, "verID");
                assert_eq!(label["unit"], "text");
                assert_eq!(label["text"], expected);
                assert_eq!(label["expression"], expected);
                assert_eq!(label["comment"], "quoted label");
                assert!(label["value"].is_null());
                assert_eq!(row(&list, "width")["unit"], "in");
                assert_eq!(row(&list, "width")["value"], 25.4);
                assert_eq!(row(&list, "width")["display_value"], 1.0);
                assert_eq!(s.doc.param_values().0["width"].v, 25.4);
            }
            // Export still uses the canonical marker and round-trips the unquoted text.
            let exported = run(&mut s, "parameters.export", json!({"format": "csv"}));
            assert!(exported["text"].as_str().unwrap().contains("verID,text,REV-B,,quoted label,"), "{exported}");
            let mut reopened = Session::default();
            run(&mut reopened, "parameters.import", json!({"text": exported["text"]}));
            assert_eq!(reopened.doc.text_param("verID").unwrap().text, "REV-B");
        }
    }
}

#[test]
fn text_parameter_imports_keep_unknown_units_atomic() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "verID", "unit": "text", "expression": "original"}));
    run(&mut s, "parameters.add", json!({"name": "width", "unit": "mm", "expression": "20"}));
    let before = s.doc.to_json();
    for unit in ["Textual", "MM"] {
        let csv = format!("name,unit,expression\nverID,Text,replacement\nwidth,mm,30\nbad,{unit},1\n");
        let json_text = json!([
            {"name": "verID", "unit": "Text", "expression": "replacement"},
            {"name": "width", "unit": "mm", "expression": "30"},
            {"name": "bad", "unit": unit, "expression": "1"}
        ])
        .to_string();
        for text in [csv, json_text] {
            let why = err(&mut s, "parameters.import", json!({"text": text}));
            assert!(why.contains(&format!("unknown unit `{unit}`")), "{why}");
            assert_eq!(s.doc.to_json(), before, "a rejected row must roll back the entire import");
        }
    }
}

/// A text parameter built from a name the design does not have, or from a text that is built from
/// it in turn, is refused by `parameters.import` as `parameters.add` refuses it, and the import
/// changes nothing. It was imported, and the reply said `"errors": []`.
#[test]
fn text_parameter_imports_refuse_a_built_text_that_cannot_be_read() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "4", "unit": ""}));
    let before = s.doc.to_json();
    let unknown = [json!({"name": "code", "unit": "text", "expression": "'STRIP-' + number(nope, 0)"})];
    let circle = [json!({"name": "a", "unit": "text", "expression": "'A' + b"}), json!({"name": "b", "unit": "text", "expression": "'B' + a"})];
    for (rows, said) in [(json!(unknown), "`nope`"), (json!(circle), "in a circle")] {
        let csv = std::iter::once("name,unit,expression".to_string())
            .chain(rows.as_array().unwrap().iter().map(|r| format!("{},text,\"{}\"", r["name"].as_str().unwrap(), r["expression"].as_str().unwrap())))
            .collect::<Vec<_>>()
            .join("\n");
        for text in [rows.to_string(), csv] {
            let why = err(&mut s, "parameters.import", json!({"text": text}));
            assert!(why.contains(said), "{text}: {why}");
            assert_eq!(s.doc.to_json(), before, "{text}");
        }
    }
}

#[test]
fn text_parameter_commands_accept_mixed_case_units() {
    let mut s = Session::default();
    let r = run(&mut s, "parameters.add", json!({"name": "Label", "unit": "Text", "expression": "\"TAG-A\""}));
    assert_eq!(r["unit"], "text");
    assert_eq!(r["text"], "TAG-A");
    run(&mut s, "parameters.change", json!({"name": "Label", "unit": "TEXT", "expression": "'TAG-B'"}));
    assert_eq!(s.doc.text_param("Label").unwrap().text, "TAG-B");
    let r = run(&mut s, "expr.evaluate", json!({"unit": " tExT ", "expression": "\"TAG-C\""}));
    assert_eq!(r["ok"], true);
    assert_eq!(r["kind"], "text");
    assert_eq!(r["text"], "TAG-C");
}

/// #26038: a text typed quoted whole that reads like one built from parameters (`"A" + k`, with
/// either kind of quote in it) stays that text through `parameters.export` and `parameters.import`,
/// CSV and JSON, as a built text stays built.
#[test]
fn a_text_that_reads_like_a_built_one_exports_so_an_import_gives_it_back() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "4", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "code", "expression": "'STRIP-' + number(k, 0)", "unit": "text"}));
    run(&mut s, "parameters.add", json!({"name": "lit", "expression": "'\"A\" + k'", "unit": "text"}));
    run(&mut s, "parameters.add", json!({"name": "both", "expression": "'\"it''s\" + k'", "unit": "text"}));
    let texts = |s: &Session| ["code", "lit", "both"].map(|n| s.doc.text_param(n).map(|p| (p.text.clone(), p.built)));
    let before = texts(&s);
    assert_eq!(before[1], Some(("\"A\" + k".to_string(), false)));
    assert_eq!(before[2], Some(("\"it's\" + k".to_string(), false)));
    assert_eq!(before[0].as_ref().map(|p| p.1), Some(true));
    for format in ["csv", "json"] {
        let text = run(&mut s, "parameters.export", json!({"format": format}))["text"].as_str().unwrap_or_default().to_string();
        let mut t = Session::default();
        run(&mut t, "parameters.import", json!({"text": text}));
        assert_eq!(texts(&t), before, "{format}: {text}");
    }
}

/// A text as typed with a space at an end, or in quotes itself, stays that text through
/// `parameters.export` and `parameters.import`, CSV and JSON: the import takes one pair of quotes
/// and the outer spaces off what it reads, so the export writes such a text quoted.
#[test]
fn a_text_with_its_own_quotes_or_a_space_at_an_end_exports_so_an_import_gives_it_back() {
    let mut s = Session::default();
    let typed = [("prefix", "'Part '"), ("dash", "' - '"), ("quoted", "'\"A\"'"), ("single", "'''tis'''"), ("formula", "' =x '")];
    for (name, expression) in typed {
        run(&mut s, "parameters.add", json!({"name": name, "expression": expression, "unit": "text"}));
    }
    let texts = |s: &Session| typed.map(|(name, _)| s.doc.text_param(name).map(|p| (p.text.clone(), p.built)));
    let before = texts(&s);
    assert_eq!(before, ["Part ", " - ", "\"A\"", "'tis'", " =x "].map(|text| Some((text.to_string(), false))));
    for format in ["csv", "json"] {
        let text = run(&mut s, "parameters.export", json!({"format": format}))["text"].as_str().unwrap_or_default().to_string();
        let mut t = Session::default();
        run(&mut t, "parameters.import", json!({"text": text}));
        assert_eq!(texts(&t), before, "{format}: {text}");
    }
}

/// A comment keeps the spaces at its ends through `parameters.export` and `parameters.import`, in
/// the default table and in the one with the model's own values (#41986).
#[test]
fn a_comment_keeps_the_spaces_at_its_ends_through_an_export_and_import() {
    let comments = ["  indented ", " start", "end ", "   ", "\u{a0}no-break\u{a0}", " a, b ", " =x ", "plain"];
    let mut s = Session::default();
    for (i, comment) in comments.iter().enumerate() {
        run(&mut s, "parameters.add", json!({"name": format!("p{i}"), "expression": "1", "comment": comment}));
    }
    let of = |s: &Session| s.doc.param_rows().into_iter().map(|r| r.comment).collect::<Vec<_>>();
    assert_eq!(of(&s), comments);
    for export in [json!({"format": "csv"}), json!({"format": "csv", "include_model": true}), json!({"format": "json"})] {
        let text = run(&mut s, "parameters.export", export.clone())["text"].as_str().unwrap_or_default().to_string();
        let mut t = Session::default();
        run(&mut t, "parameters.import", json!({"text": text}));
        assert_eq!(of(&t), comments, "{export}: {text}");
    }
}

/// A long text with many apostrophes and a space at its end, typed inside double quotes, is
/// exported inside double quotes too. Exported inside single quotes, each apostrophe would be
/// doubled, and the import would refuse the export as longer than 4096 bytes.
#[test]
fn a_long_text_full_of_apostrophes_exports_no_longer_than_it_was_typed() {
    let mut s = Session::default();
    let text = "it's ".repeat(818);
    let typed = format!("\"{text}\"");
    run(&mut s, "parameters.add", json!({"name": "note", "expression": typed, "unit": "text"}));
    assert_eq!(s.doc.text_param("note").map(|p| p.text.as_str()), Some(text.as_str()));
    for format in ["csv", "json"] {
        let exported = run(&mut s, "parameters.export", json!({"format": format}))["text"].as_str().unwrap_or_default().to_string();
        let mut t = Session::default();
        let reply = t.execute("parameters.import", &json!({"text": exported}));
        assert!(reply.is_ok(), "{format}: {reply:?}");
        assert_eq!(t.doc.text_param("note").map(|p| p.text.as_str()), Some(text.as_str()), "{format}");
    }
}

/// #26038: a text parameter typed as a words expression that reads a count (`"STRIP-" + k`) keeps
/// the expression and follows the count. `parameters.add`, `parameters.change`, `parameters.list`
/// and `expr.evaluate` show what it comes to now; a rename follows into it, deleting the count is
/// refused, and it saves, exports and imports as an expression. A name it can't read is refused
/// and adds nothing, and other text stays as typed.
#[test]
fn a_text_parameter_built_from_a_count_follows_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "4", "unit": ""}));
    let r = run(&mut s, "parameters.add", json!({"name": "code", "expression": "\"STRIP-\" + k", "unit": "text"}));
    assert_eq!((r["unit"].as_str(), r["text"].as_str()), (Some("text"), Some("STRIP-4")), "{r}");
    let r = run(&mut s, "parameters.add", json!({"name": "padded", "expression": "'STRIP-' + number(k, 1)", "unit": "text"}));
    assert_eq!(r["text"], "STRIP-4.0", "{r}");

    run(&mut s, "parameters.change", json!({"name": "k", "expression": "5"}));
    let list = run(&mut s, "parameters.list", json!({}));
    let code = row(&list, "code");
    assert_eq!((code["expression"].as_str(), code["text"].as_str()), (Some("\"STRIP-\" + k"), Some("STRIP-5")), "{code}");
    assert_eq!(code["uses"], json!(["k"]), "{code}");
    assert!(code.get("error").is_none_or(Value::is_null), "{code}");
    assert_eq!(row(&list, "padded")["text"], "STRIP-5.0", "{list}");
    let k_users = row(&list, "k")["used_by"].clone();
    assert!(k_users.as_array().is_some_and(|u| u.iter().any(|n| n == "code") && u.iter().any(|n| n == "padded")), "{k_users}");

    // Changing the text parameter itself replies with what it comes to; if() and the
    // comparisons work inside number().
    let r = run(&mut s, "parameters.change", json!({"name": "code", "expression": "'STRIP-' + number(if(gt(k, 3), k * 2, k), 0)"}));
    assert_eq!(r["text"], "STRIP-10", "{r}");
    let r = run(&mut s, "expr.evaluate", json!({"unit": "text", "expression": "'STRIP-' + number(k + 1, 0)"}));
    assert_eq!((r["ok"].as_bool(), r["kind"].as_str(), r["text"].as_str()), (Some(true), Some("text"), Some("STRIP-6")), "{r}");
    assert_eq!(r["references"], json!(["k"]), "{r}");
    let r = run(&mut s, "expr.evaluate", json!({"unit": "text", "expression": "'STRIP-' + nope"}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().is_some_and(|e| e.contains("nope")), "{r}");

    // A rename follows into the expression; deleting the count is refused while texts read it.
    run(&mut s, "parameters.rename", json!({"name": "k", "new_name": "n"}));
    assert_eq!(s.doc.text_param("code").unwrap().text, "'STRIP-' + number(if(gt(n, 3), n * 2, n), 0)");
    let e = err(&mut s, "parameters.delete", json!({"name": "n"}));
    assert!(e.contains("parameter code") && e.contains("parameter padded"), "{e}");

    // A name it can't read is refused and adds nothing.
    let e = err(&mut s, "parameters.add", json!({"name": "bad", "expression": "'STRIP-' + nope", "unit": "text"}));
    assert!(e.contains("nope"), "{e}");
    assert!(s.doc.text_param("bad").is_none());
    // Text that is not such an expression stays as typed, as before.
    for (name, typed) in [("t1", "STRIP-4"), ("t2", "n"), ("t3", "concat(\"STRIP-\", n)"), ("t4", "'n + 1'")] {
        let r = run(&mut s, "parameters.add", json!({"name": name, "expression": typed, "unit": "text"}));
        assert_eq!(r["text"], solidcraft_doc::text_params::unquote(typed), "{typed}: {r}");
        assert!(!s.doc.text_param(name).unwrap().built, "{typed}");
    }

    // Saved and reopened, or exported and imported, it is still built from the count.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let r = row(&run(&mut reopened, "parameters.list", json!({})), "code").clone();
    assert_eq!(r["text"], "STRIP-10", "{r}");
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}))["text"].as_str().unwrap_or_default().to_string();
    let mut fresh = Session::default();
    run(&mut fresh, "parameters.import", json!({"text": csv}));
    run(&mut fresh, "parameters.change", json!({"name": "n", "expression": "2"}));
    assert_eq!(row(&run(&mut fresh, "parameters.list", json!({})), "code")["text"], "STRIP-2");
}

/// Two triangles joined by three links (a b c, d e f; links a–d, b–e, c–f), a on the origin,
/// a–b horizontal, every distance a dimension: the construction leaves it to the iteration.
/// Returns the session, the sketch feature and the nine dimensions' parameters.
fn linkage_session() -> (Session, u64, Vec<String>) {
    let layout = [[0.0, 0.0], [40.0, 0.0], [18.0, 30.0], [8.0, 55.0], [52.0, 48.0], [30.0, 80.0]];
    let pairs = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];
    let ids = ["a", "b", "c", "d", "e", "f"];
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Linkage"}));
    for (id, at) in ids.iter().zip(layout) {
        run(&mut s, "sketch.point", json!({"point": at, "id": id}));
    }
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["a", "b"], "mode": "horizontal"}));
    let params = pairs
        .iter()
        .map(|&(i, j)| run(&mut s, "sketch.dimension", json!({"entities": [ids[i], ids[j]]}))["param"].as_str().unwrap_or_default().to_string())
        .collect();
    let feature = s.doc.find_feature("Linkage").map(|f| f.id).unwrap_or_default();
    (s, feature, params)
}

/// Edited values the iteration cannot reach in one jump from the layout.
const REACHED_BY_CONTINUATION: [f64; 9] = [
    49.75798473660107,
    44.249179252138724,
    28.66332553713371,
    49.725624597008775,
    45.81086166277159,
    35.887660702567544,
    45.64700450204954,
    50.756441510188495,
    63.72063313963373,
];

/// Turn of both triangles in the evaluated sketch.
fn linkage_turns(s: &Session, feature: u64) -> [bool; 2] {
    let state = s.model.state();
    let sk = &state.sketch(feature).unwrap().sketch;
    let p = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
    [(p("b") - p("a")).cross(p("c") - p("a")) > 0.0, (p("e") - p("d")).cross(p("f") - p("d")) > 0.0]
}

/// Set the parameters in the document only (as an edit that does not store the sketch).
fn set_params(s: &mut Session, params: &[String], values: &[f64]) {
    let changes: Vec<(String, String)> = params.iter().zip(values).map(|(name, value)| (name.clone(), format!("{value} mm"))).collect();
    s.doc_mut().change_params_atomic(&changes).unwrap();
}

#[test]
fn dimension_edits_of_a_triconnected_linkage_continue_and_store_the_solved_sketch() {
    // The edit steps to the new values from the stored sketch, keeping both triangles' turn,
    // and stores what it reached: evaluating the document afresh needs no continuation.
    let (mut s, feature, params) = linkage_session();
    run(&mut s, "sketch.finish", json!({}));
    let before = linkage_turns(&s, feature);
    // All nine at once: one at a time, some intermediate values have no solution.
    let batch: Vec<_> = params.iter().zip(REACHED_BY_CONTINUATION).map(|(n, v)| json!({"name": n, "expression": format!("{v} mm")})).collect();
    run(&mut s, "parameters.import", json!({"text": serde_json::to_string(&batch).unwrap()}));
    let solved = s.model.state().sketch(feature).unwrap().report.clone();
    assert!(solved.ok(), "{solved:?}");
    assert_eq!(linkage_turns(&s, feature), before);
    let mut fresh = solidcraft_doc::Model::default();
    fresh.evaluate(&s.doc);
    let again = fresh.state().sketch(feature).unwrap().report.clone();
    assert!(again.ok() && again.continuations == 0, "{again:?}");
    // The kept results are what evaluating the stored document gives.
    let (kept, afresh) = (s.model.state(), fresh.state());
    let pairs = kept.sketch(feature).unwrap().sketch.points.iter().zip(&afresh.sketch(feature).unwrap().sketch.points);
    assert!(pairs.into_iter().all(|(a, b)| a.pos.dist(b.pos) < 1e-9));
    // In one go (one evaluation from the layout) it needs continuation.
    let (mut t, feature, params) = linkage_session();
    run(&mut t, "sketch.finish", json!({}));
    set_params(&mut t, &params, &REACHED_BY_CONTINUATION);
    t.refresh();
    let once = t.model.state().sketch(feature).unwrap().report.clone();
    assert!(once.ok() && once.continuations > 0, "{once:?}");
}

#[test]
fn extending_after_a_parameter_edit_continues_from_the_stored_sketch() {
    let (mut s, feature, params) = linkage_session();
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [110, 0]], "ids": ["ext"]}));
    run(&mut s, "sketch.line", json!({"points": [[130, -20], [130, 20]], "ids": ["wall"]}));
    let before = linkage_turns(&s, feature);
    set_params(&mut s, &params, &REACHED_BY_CONTINUATION);
    run(&mut s, "sketch.extend", json!({"curve": "ext", "at": [110, 0]}));
    let solved = s.model.state().sketch(feature).unwrap().report.clone();
    assert!(solved.ok(), "{solved:?}");
    assert_eq!(linkage_turns(&s, feature), before);
}

#[test]
fn a_failed_edit_keeps_the_stored_sketch_solved_for_its_values() {
    // Parameters no geometry satisfies, then an edit that does not insist on a solution: the
    // stored dimensions keep the values its geometry is solved for.
    let (mut s, feature, params) = linkage_session();
    let mut values = REACHED_BY_CONTINUATION;
    values[7] = 500.0;
    set_params(&mut s, &params, &values);
    run(&mut s, "sketch.point", json!({"point": [200, 200]}));
    let stored = s.doc.sketch(feature).unwrap();
    for c in stored.constraints.iter().filter(|c| c.param.is_some()) {
        let measured = solidcraft_sketch::measure_dimension(stored, &c.kind).unwrap();
        assert!((measured - c.kind.value().unwrap()).abs() < 1e-6, "{}: {measured} vs {:?}", c.id, c.kind.value());
    }
}

/// Values the linkage reaches only with its top triangle mirrored.
const FLIPPING: [f64; 9] = [
    26.483003374917082,
    90.0253808040292,
    84.67215428223084,
    54.580784880976275,
    68.12871394439186,
    30.98508537669166,
    116.94895853350752,
    103.75535113133466,
    32.83103173640168,
];

/// All nine parameters set by one command.
fn import_values(params: &[String], values: &[f64]) -> Value {
    let batch: Vec<_> = params.iter().zip(values).map(|(n, v)| json!({"name": n, "expression": format!("{v} mm")})).collect();
    json!({"text": serde_json::to_string(&batch).unwrap()})
}

#[test]
fn an_edit_that_would_flip_the_sketch_is_refused_and_named() {
    let (mut s, feature, params) = linkage_session();
    run(&mut s, "sketch.finish", json!({}));
    let (points, before) = (stored_points(&s, feature), params.iter().map(|n| s.doc.param(n).map(|p| p.expr.clone())).collect::<Vec<_>>());
    let why = err(&mut s, "parameters.import", import_values(&params, &FLIPPING));
    assert!(why.contains("Linkage") && why.contains("flip the sketch over"), "{why}");
    assert_eq!(params.iter().map(|n| s.doc.param(n).map(|p| p.expr.clone())).collect::<Vec<_>>(), before);
    assert_eq!(stored_points(&s, feature), points);
    assert!(s.model.state().sketch(feature).unwrap().report.keeps_orientation());
}

#[test]
fn a_design_stored_with_other_values_still_rebuilds() {
    // A design whose stored sketch is not solved for its parameters (saved before value edits
    // stored their solve): evaluating it never refuses. The flipped solve is kept, with a
    // warning, the flipped constraints listed as conflicts, and the solid built from it.
    let (mut s, feature, params) = linkage_session();
    for line in [[[8.0, 55.0], [52.0, 48.0]], [[52.0, 48.0], [30.0, 80.0]], [[30.0, 80.0], [8.0, 55.0]]] {
        run(&mut s, "sketch.line", json!({"points": line}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Linkage", "distance": 5}));
    set_params(&mut s, &params, &FLIPPING);
    let s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let state = s.model.state();
    let solved = state.sketch(feature).unwrap();
    assert!(solved.report.ok() && !solved.report.folded.is_empty(), "{:?}", solved.report);
    let warning = s.model.result(feature).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning.contains("flip the sketch over") && solved.report.folded.iter().all(|id| warning.contains(id.as_str())), "{warning}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert_eq!(state.bodies.len(), 1);
    // Listed as conflicts wherever conflicts are shown.
    let mut s = s;
    s.active_sketch = Some(feature);
    let si = run(&mut s, "sketch.inspect", json!({}));
    let glyphs = run(&mut s, "sketch.glyphs", json!({}));
    for id in &solved.report.folded {
        assert!(si["failing"].as_array().unwrap().contains(&json!(id)), "{si}");
        assert!(glyphs["conflicts"].as_array().unwrap().contains(&json!(id)), "{glyphs}");
    }
}

#[test]
fn an_edit_that_breaks_a_projecting_sketch_downstream_applies_with_a_warning() {
    // `w` places a guide line; a second sketch projects it and ends a 12 mm line on it. Moving
    // the guide out of reach is the guide sketch's edit, not a value edit of the projecting
    // sketch: it applies, and the projecting sketch carries a warning.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Guide"}));
    run(&mut s, "sketch.line", json!({"points": [[10, -30], [10, 30]], "ids": ["guide"], "connect": false}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "guide", "mode": "vertical"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "guide.start"], "type": "horizontal", "value": "w"}));
    run(&mut s, "sketch.finish", json!({}));
    let id = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Reach"}))["sketch"].as_u64().unwrap();
    let projected = run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Guide", "curve": "guide"}]}))["links"][0]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, -(44.0_f64).sqrt()]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.dimension", json!({"entities": [line], "value": 12}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.end"), "b": projected}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.model.state().sketch(id).unwrap().report.ok());
    let r = run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    assert_eq!(r["value"], json!(20.0), "the edit applies: {r}");
    assert!(!s.model.state().sketch(id).unwrap().report.ok());
    assert!(s.model.result(id).and_then(|r| r.warning.clone()).is_some_and(|w| w.contains("conflict")));
}

#[test]
fn a_failed_auto_constrain_keeps_the_stored_sketch_consistent() {
    // Auto-constrain works on the current values: reached by continuation, its result is
    // stored solved for them; values no geometry satisfies refuse it and change nothing.
    let consistent = |s: &Session, feature: u64| {
        let stored = s.doc.sketch(feature).unwrap();
        stored.constraints.iter().filter(|c| c.param.is_some()).all(|c| {
            let measured = solidcraft_sketch::measure_dimension(stored, &c.kind).unwrap();
            (measured - c.kind.value().unwrap()).abs() < 1e-6
        })
    };
    let (mut s, feature, params) = linkage_session();
    let mut values = REACHED_BY_CONTINUATION;
    values[7] = 500.0;
    set_params(&mut s, &params, &values);
    let before = s.doc.sketch(feature).unwrap().clone();
    let why = err(&mut s, "sketch.auto_constrain", json!({}));
    assert!(why.contains("conflict"), "{why}");
    assert_eq!(*s.doc.sketch(feature).unwrap(), before);
    assert!(consistent(&s, feature));
    set_params(&mut s, &params, &REACHED_BY_CONTINUATION);
    run(&mut s, "sketch.auto_constrain", json!({}));
    assert!(consistent(&s, feature));
    let stored = s.doc.sketch(feature).unwrap();
    for (c, v) in stored.constraints.iter().filter(|c| c.param.is_some()).zip(REACHED_BY_CONTINUATION) {
        assert!((c.kind.value().unwrap() - v).abs() < 1e-9, "{}", c.id);
    }
}

/// The stored sketch's points, by id.
fn stored_points(s: &Session, feature: u64) -> Vec<cad_values::Vec2> {
    s.doc.sketch(feature).unwrap().points.iter().map(|p| p.pos).collect()
}

/// Where the circle's centre is in the stored sketch `feature`.
fn circle_centre(s: &Session, feature: u64) -> cad_values::Vec2 {
    let sk = s.doc.sketch(feature).unwrap();
    match sk.curves.iter().map(|c| &c.kind).find(|k| matches!(k, solidcraft_sketch::CurveKind::Circle { .. })) {
        Some(solidcraft_sketch::CurveKind::Circle { c, .. }) => sk.points[*c].pos,
        _ => cad_values::Vec2::new(f64::NAN, f64::NAN),
    }
}

#[test]
fn a_dimension_driven_to_zero_and_back_keeps_its_side() {
    // #15766: a pin drawn at (-10, -5), dimensioned from the origin by `x` and `y`. At 0 its
    // centre is on the axis; a value after that puts it back on the side it was drawn on.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "x", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "y", "expression": "5 mm"}));
    let feature = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pin sketch"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [-10, -5], "radius": 2}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "c1.center"], "type": "horizontal", "value": "x"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "c1.center"], "type": "vertical", "value": "y"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": "2 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pin sketch", "distance": "1 mm"}));
    for (name, value, want) in [
        ("y", "0 mm", (-10.0, 0.0)),
        ("y", "5 mm", (-10.0, -5.0)),
        ("y", "0 mm", (-10.0, 0.0)),
        ("y", "3 mm", (-10.0, -3.0)),
        ("x", "0 mm", (0.0, -3.0)),
        ("x", "4 mm", (-4.0, -3.0)),
    ] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
        let c = circle_centre(&s, feature);
        assert!((c.x - want.0).abs() < 1e-9 && (c.y - want.1).abs() < 1e-9, "{name} = {value}: centre {c:?}, want {want:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{name} = {value}");
    }
}

/// Where the line's two ends are in the stored sketch `feature`: `(start, end)`.
fn line_ends(s: &Session, feature: u64) -> (cad_values::Vec2, cad_values::Vec2) {
    let sk = s.doc.sketch(feature).unwrap();
    match sk.curves.iter().map(|c| &c.kind).find(|k| matches!(k, solidcraft_sketch::CurveKind::Line { .. })) {
        Some(solidcraft_sketch::CurveKind::Line { a, b }) => (sk.points[*a].pos, sk.points[*b].pos),
        _ => (cad_values::Vec2::new(f64::NAN, f64::NAN), cad_values::Vec2::new(f64::NAN, f64::NAN)),
    }
}

#[test]
fn a_dimension_between_two_free_points_driven_to_zero_and_back_keeps_its_sides() {
    // #15766 with neither end fixed: a line from (20, 5) back to (10, 0), its horizontal length
    // `w`. Both ends share the change; at 0 they are level, and a value after that puts the end
    // back on the side it was drawn on instead of mirroring the line.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    let feature = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Free sketch"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[20, 5], [10, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l.start", "l.end"], "type": "horizontal", "value": "w"}));
    run(&mut s, "sketch.finish", json!({}));
    for (value, want) in [("6 mm", (18.0, 12.0)), ("0 mm", (15.0, 15.0)), ("10 mm", (20.0, 10.0)), ("0 mm", (15.0, 15.0)), ("4 mm", (17.0, 13.0))] {
        run(&mut s, "parameters.change", json!({"name": "w", "expression": value}));
        let (start, end) = line_ends(&s, feature);
        assert!((start.x - want.0).abs() < 1e-6 && (end.x - want.1).abs() < 1e-6, "w = {value}: start {start:?}, end {end:?}, want x {want:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "w = {value}");
    }
}

/// #39568: a sketch's driven angle between a base and a slanted edge, `right` tall at one end and
/// 60 mm at the other, reads the angle between them whichever way the edge leans: in the solved
/// sketch, in the stored one and by its parameter, after each edit and after undoing them.
#[test]
fn a_driven_angle_keeps_its_angle_when_a_parameter_leans_its_edge_the_other_way() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "right", "expression": "100 mm"}));
    let feature = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 100], [0, 60]], "closed": true}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    for (line, length) in [("l2", json!("right")), ("l4", json!(60))] {
        run(&mut s, "sketch.constraint.vertical", json!({"line": line}));
        run(&mut s, "sketch.dimension", json!({"entities": [line], "value": length}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 60}));
    let made = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l3"], "type": "angle", "driven": true, "name": "tilt"}));
    run(&mut s, "sketch.finish", json!({}));
    let slope = |right: f64| ((right - 60.0).abs() / 60.0).det_atan().to_degrees();
    assert!((made["measured"].as_f64().unwrap() - slope(100.0)).abs() < 1e-6, "{made}");
    let reads = |s: &Session, right: f64| {
        let solved = s.model.state().sketch(feature).unwrap().sketch.clone();
        for sk in [&solved, s.doc.sketch(feature).unwrap()] {
            let c = sk.constraints.iter().find(|c| c.driven).unwrap();
            for angle in [c.kind.value(), solidcraft_sketch::measure_dimension(sk, &c.kind)] {
                assert!((angle.unwrap().to_degrees() - slope(right)).abs() < 1e-6, "right {right}: {c:?}");
            }
        }
        let tilt = s.model.state().driven_params()["tilt"].to_kind(solidcraft_doc::expr::Kind::Angle).unwrap();
        assert!((tilt.to_degrees() - slope(right)).abs() < 1e-6, "right {right}: tilt {tilt}");
    };
    let edits = [20.0, 100.0, 60.0, 20.0, 140.0, 30.0];
    for right in edits {
        run(&mut s, "parameters.change", json!({"name": "right", "expression": format!("{right} mm")}));
        reads(&s, right);
    }
    for right in edits.into_iter().rev().skip(1).chain([100.0]) {
        run(&mut s, "edit.undo", json!({}));
        reads(&s, right);
    }
}

#[test]
fn an_unsolvable_value_edit_is_refused_and_changes_nothing() {
    let (mut s, feature, params) = linkage_session();
    run(&mut s, "sketch.finish", json!({}));
    let (expr, points) = (s.doc.param(&params[7]).map(|p| p.expr.clone()), stored_points(&s, feature));
    let why = err(&mut s, "parameters.change", json!({"name": params[7], "expression": "500 mm"}));
    assert!(why.contains("Linkage") && why.contains("conflict"), "{why}");
    assert_eq!(s.doc.param(&params[7]).map(|p| p.expr.clone()), expr);
    assert_eq!(stored_points(&s, feature), points);
    assert!(s.model.state().sketch(feature).unwrap().report.ok());
    // A batch with one such value: none of it.
    let before: Vec<_> = params.iter().map(|n| s.doc.param(n).map(|p| p.expr.clone())).collect();
    let batch: Vec<_> = params
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"name": n, "expression": if i == 7 { "500 mm".to_string() } else { format!("{} mm", REACHED_BY_CONTINUATION[i]) }}))
        .collect();
    let why = err(&mut s, "parameters.import", json!({"text": serde_json::to_string(&batch).unwrap()}));
    assert!(why.contains("Linkage"), "{why}");
    assert_eq!(params.iter().map(|n| s.doc.param(n).map(|p| p.expr.clone())).collect::<Vec<_>>(), before);
    assert_eq!(stored_points(&s, feature), points);
}

#[test]
fn value_edits_continue_from_the_last_solved_state() {
    // A → B → C, each a small edit solved in one jump; C is solved from B (the stored state),
    // and setting both values back reproduces A (the linkage is fully constrained).
    let close = |a: &[cad_values::Vec2], b: &[cad_values::Vec2], tol: f64| a.iter().zip(b).all(|(p, q)| p.dist(*q) < tol);
    let (mut s, feature, params) = linkage_session();
    run(&mut s, "sketch.finish", json!({}));
    let a = stored_points(&s, feature);
    let (p7, p8) = (s.doc.param(&params[7]).unwrap().expr.clone(), s.doc.param(&params[8]).unwrap().expr.clone());
    run(&mut s, "parameters.change", json!({"name": params[8], "expression": "53 mm"}));
    let b_sketch = s.doc.sketch(feature).unwrap().clone();
    let b = stored_points(&s, feature);
    assert!(!close(&a, &b, 1e-3) && s.model.state().sketch(feature).unwrap().report.continuations == 0);
    run(&mut s, "parameters.change", json!({"name": params[7], "expression": "50 mm"}));
    let c = stored_points(&s, feature);
    // The same edit solved from B directly.
    let mut from_b = b_sketch.clone();
    let stored = from_b.driving_values();
    let (vals, _) = s.doc.param_values();
    s.doc.apply_dimension_values(&vals, &mut from_b).unwrap();
    assert!(solidcraft_sketch::solve_after_value_edit(&mut from_b, &stored).ok());
    assert!(close(&c, &from_b.points.iter().map(|p| p.pos).collect::<Vec<_>>(), 1e-6) && !close(&c, &b, 1e-3));
    run(&mut s, "parameters.change", json!({"name": params[7], "expression": p7}));
    run(&mut s, "parameters.change", json!({"name": params[8], "expression": p8}));
    assert!(close(&stored_points(&s, feature), &a, 1e-6));
}

#[test]
fn switching_configurations_back_reuses_the_later_features() {
    // Rows A and B of `len`: back on A, the sketch solves again from B's state to A's
    // geometry, and the extrude after it is restored from the cache.
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "config.configure", json!({"params": ["len"]}));
    run(&mut s, "config.row", json!({"name": "A", "values": {"len": "60 mm"}}));
    run(&mut s, "config.row", json!({"name": "B", "values": {"len": "100 mm"}}));
    run(&mut s, "config.activate", json!({"row": "B"}));
    assert!(rel(volume(&mut s), 40.0 * 50.0 * 10.0) < 1e-9);
    let hits = |s: &Session| s.model.cache.lock().map(|c| c.hits).unwrap_or(0);
    let before = hits(&s);
    let r = run(&mut s, "config.activate", json!({"row": "A"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 10.0) < 1e-9);
    assert!(hits(&s) > before, "{r}");
}

/// The user parameters' names in the order the Parameters dialog lists them.
fn user_order(s: &mut Session) -> Vec<String> {
    let v = run(s, "parameters.list", json!({"filter": "user"}));
    v["parameters"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect()
}

#[test]
fn user_parameters_reorder_with_undo() {
    // #1187: move a user parameter before or after another; nothing else changes.
    let mut s = Session::default();
    for (n, e) in [("a", "1 mm"), ("b", "2 mm"), ("c", "a + b")] {
        run(&mut s, "parameters.add", json!({"name": n, "expression": e}));
    }
    assert_eq!(user_order(&mut s), ["a", "b", "c"]);
    let r = run(&mut s, "parameters.move", json!({"name": "c", "before": "a"}));
    assert_eq!(r["order"], json!(["c", "a", "b"]));
    assert_eq!(user_order(&mut s), ["c", "a", "b"]);
    run(&mut s, "parameters.move", json!({"name": "c", "after": "a"}));
    assert_eq!(user_order(&mut s), ["a", "c", "b"]);
    // Values and references are untouched; the order is kept in the design file.
    let list = run(&mut s, "parameters.list", json!({"filter": "user"}));
    let c = list["parameters"].as_array().unwrap().iter().find(|r| r["name"] == "c").unwrap().clone();
    assert_eq!(c["expression"], "a + b");
    assert!((c["value"].as_f64().unwrap() - 3.0).abs() < 1e-9, "{c}");
    let back = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let names: Vec<&str> = back.doc.params.iter().filter(|p| !p.model).map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["a", "c", "b"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(user_order(&mut s), ["c", "a", "b"]);
}

#[test]
fn moving_a_parameter_refuses_bad_targets() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "1 mm"}));
    run(&mut s, "parameters.add", json!({"name": "b", "expression": "2 mm"}));
    let before = s.doc.to_json();
    for p in [
        json!({"name": "a", "before": "a"}),
        json!({"name": "a", "before": "nope"}),
        json!({"name": "nope", "before": "a"}),
        json!({"name": "a"}),
        json!({"name": "a", "before": "b", "after": "b"}),
    ] {
        err(&mut s, "parameters.move", p);
    }
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_large_import_is_checked_once_and_keeps_each_rows_unit() {
    // 3000 parameters, each the one before plus a millimetre, then an angle, a unit-less
    // ratio and a row that names a parameter defined further down: all new, in one import.
    let mut csv = String::from("name,expression\n");
    csv.push_str("a,later * 2\np0,1 mm\n");
    for i in 1..3000 {
        csv.push_str(&format!("p{i},p{} + 1 mm\n", i - 1));
    }
    csv.push_str("turn,30 deg\nratio,p10 / p4\nlater,5\n");
    let mut s = Session::default();
    let t = std::time::Instant::now();
    run(&mut s, "parameters.import", json!({"text": csv}));
    println!("import of {} rows: {:.2} s", 3005, t.elapsed().as_secs_f64());
    let (vals, errors) = s.doc.param_values();
    assert!(errors.is_empty(), "{errors:?}");
    let unit = |n: &str| s.doc.param(n).map(|p| p.unit.clone()).unwrap_or_default();
    assert_eq!((unit("p2999"), unit("turn"), unit("ratio"), unit("later")), ("mm".into(), "deg".into(), String::new(), "mm".into()));
    assert!(
        vals.get("p2999").is_some_and(|v| (v.to_kind(solidcraft_doc::expr::Kind::Length).unwrap_or(f64::NAN) - 3000.0).abs() < 1e-9),
        "{:?}",
        vals.get("p2999")
    );
    assert!(
        vals.get("a").is_some_and(|v| (v.to_kind(solidcraft_doc::expr::Kind::Length).unwrap_or(f64::NAN) - 10.0).abs() < 1e-9),
        "{:?}",
        vals.get("a")
    );
    // Changing the first moves the whole chain; a row that breaks changes nothing.
    run(&mut s, "parameters.import", json!({"text": "name,expression\np0,101 mm\n"}));
    assert!(
        s.doc
            .param_values()
            .0
            .get("p2999")
            .is_some_and(|v| (v.to_kind(solidcraft_doc::expr::Kind::Length).unwrap_or(f64::NAN) - 3100.0).abs() < 1e-9)
    );
    assert!(s.execute("parameters.import", &json!({"text": "name,expression\np0,2 mm\np5,p0 + 1 deg\n"})).is_err());
    assert_eq!(s.doc.param("p0").map(|p| p.expr.as_str()), Some("101 mm"));
}

#[test]
fn several_parameters_change_in_one_rebuild_and_one_undo() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    block(&mut s);
    let d = run(&mut s, "parameters.list", json!({"filter": "feature"}))["parameters"][0]["name"].as_str().unwrap_or_default().to_string();
    run(&mut s, "parameters.change", json!({"name": d, "expression": "h"}));
    let r = run(&mut s, "parameters.change", json!({"changes": {"len": "100 mm", "h": 20}}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    assert_eq!(r["changed"]["len"], 100.0, "{r}");
    assert!(rel(volume(&mut s), 40.0 * 50.0 * 20.0) < 1e-9);
    // All or nothing: an unknown name or a broken expression changes nothing.
    assert!(err(&mut s, "parameters.change", json!({"changes": {"len": "60 mm", "nope": "1 mm"}})).contains("nope"));
    assert!(s.execute("parameters.change", &json!({"changes": {"len": "60 mm", "h": "1 / 0"}})).is_err());
    assert!(s.execute("parameters.change", &json!({"changes": {}})).is_err());
    assert_eq!(expr_of(&mut s, "len"), "100 mm");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((expr_of(&mut s, "len"), expr_of(&mut s, "h")), ("60 mm".to_string(), "10 mm".to_string()));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 10.0) < 1e-9);
}

/// A sketch made with `flip` on an offset plane follows the offset's parameter (the parameter
/// walk stopped at the flipped plane, so a change rebuilt nothing).
#[test]
fn flipped_offset_sketch_plane_follows_its_parameter() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "30 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Near"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": "d", "flip": "x", "name": "Far"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Near"}, {"sketch": "Far"}]}));
    assert!((volume(&mut s) - 400.0 * 30.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "50 mm"}));
    assert!((volume(&mut s) - 400.0 * 50.0).abs() < 1e-6, "{}", volume(&mut s));
}

/// A value typed as `name = expression` in any value input defines the user parameter `name`
/// and leaves the input using it (#4071): a feature's distance, an angle, a count, a sheet metal
/// rule and a canvas offset. The parameter takes the input's unit, the design's for a bare length.
#[test]
fn any_value_input_can_define_a_parameter() {
    let mut s = Session::default();
    block(&mut s);
    let r = run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": "depth = 15", "operation": "new", "body_name": "Second"}));
    assert_eq!(r["defined"], "depth", "{r}");
    assert_eq!(r["definitions"], json!([{"name": "depth", "expression": "15", "unit": "mm"}]), "{r}");
    let l = run(&mut s, "parameters.list", json!({}));
    assert_eq!((row(&l, "depth")["source"].as_str(), row(&l, "depth")["expression"].as_str()), (Some("user"), Some("15")), "{l}");
    // The input shows the name afterwards, and follows the parameter.
    let input = l["parameters"].as_array().unwrap().iter().find(|r| r["feature"] == "Extrude2" && r["input"] == "Distance").unwrap().clone();
    assert_eq!(input["expression"], "depth", "{input}");
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 10.0 + 40.0 * 30.0 * 15.0) < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "depth", "expression": "20 mm"}));
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 10.0 + 40.0 * 30.0 * 20.0) < 1e-9);
    // One undo removes the feature and its parameter together.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.param("depth").is_none());
    assert!(s.doc.features.iter().all(|f| f.name != "Extrude2"));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.param("depth").is_some());

    // An angle input's parameter is in degrees; `#name` works as in a dimension.
    let r = run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 5, "taper": "#draft = 2", "operation": "new"}));
    assert_eq!(r["definitions"][0], json!({"name": "draft", "expression": "2", "unit": "deg"}), "{r}");

    // Sheet metal rules and a canvas offset take one too.
    run(&mut s, "sheet.manage_rules", json!({"name": "Steel", "thickness": "gauge = 2", "active": true}));
    assert_eq!((s.doc.sheet.rules[0].thickness.as_str(), s.doc.param("gauge").map(|p| p.expr.as_str())), ("gauge", Some("2")));
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 0, 4, 0, 0, 0, 2, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png), "plane": "XY", "offset": "lift = 15"}));
    match &s.doc.canvases[0].plane {
        solidcraft_doc::PlaneRef::Offset { distance, .. } => assert_eq!(distance.as_ref(), "lift"),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.doc.param("lift").map(|p| (p.expr.as_str(), p.unit.as_str())), Some(("15", "mm")));
}

/// In an inch design a bare number defines a parameter in inches, as the bare value would read;
/// a value with a unit keeps it.
#[test]
fn a_defined_length_takes_the_design_unit() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    let r = run(&mut s, "solid.box", json!({"length": "l = 2", "width": "w = 25.4 mm", "height": 1}));
    assert_eq!(
        r["definitions"],
        json!([{"name": "l", "expression": "2 in", "unit": "in"}, {"name": "w", "expression": "25.4 mm", "unit": "in"}]),
        "{r}"
    );
    assert!(rel(volume(&mut s), 50.8 * 25.4 * 25.4) < 1e-9);
}

/// A parameter added without a unit takes the unit of its value, a length in the design's units
/// as a typed length would be (#8865): `40/2` in an inch design is 20 in, as the Parameters
/// dialog makes it. A unit given, an angle and a unit-less value keep their own.
#[test]
fn a_parameter_added_without_a_unit_takes_the_design_unit() {
    let added = |s: &mut Session, p: Value| {
        let r = run(s, "parameters.add", p);
        (r["unit"].as_str().unwrap_or("?").to_string(), r["value"].as_f64().unwrap_or(f64::NAN), r["display_value"].as_f64().unwrap_or(f64::NAN))
    };
    let close = |got: (String, f64, f64), unit: &str, val: f64, shown: f64| {
        assert!(got.0 == unit && rel(got.1, val) < 1e-9 && rel(got.2, shown) < 1e-9, "{got:?}, expected {unit} {val} ({shown})");
    };
    // A millimetre design is as it was.
    let mut s = Session::default();
    close(added(&mut s, json!({"name": "v", "expression": "40/2"})), "mm", 20.0, 20.0);
    close(added(&mut s, json!({"name": "w", "expression": "v + 1"})), "mm", 21.0, 21.0);

    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    close(added(&mut s, json!({"name": "v", "expression": "40/2"})), "in", 508.0, 20.0);
    close(added(&mut s, json!({"name": "given", "expression": "40/2", "unit": "in"})), "in", 508.0, 20.0);
    close(added(&mut s, json!({"name": "metric", "expression": "40/2", "unit": "mm"})), "mm", 20.0, 20.0);
    // A value with a unit keeps its size and shows in the design's units.
    close(added(&mut s, json!({"name": "plate", "expression": "25.4 mm"})), "in", 25.4, 1.0);
    // One that refers to another parameter: its bare number is an inch too.
    close(added(&mut s, json!({"name": "more", "expression": "v + 1"})), "in", 533.4, 21.0);
    close(added(&mut s, json!({"name": "half", "expression": "v / 2"})), "in", 254.0, 10.0);
    // An angle reports degrees like every other reply, a unit-less count stays unit-less.
    close(added(&mut s, json!({"name": "turn", "expression": "30 deg"})), "deg", 30.0, 30.0);
    close(added(&mut s, json!({"name": "n", "expression": "4", "unit": ""})), "", 4.0, 4.0);
    close(added(&mut s, json!({"name": "twice", "expression": "n * 2"})), "", 8.0, 8.0);
    // parameters.change and parameters.import make a new parameter the same way.
    run(&mut s, "parameters.change", json!({"name": "c", "expression": "3"}));
    assert_eq!(s.doc.param("c").map(|p| p.unit.as_str()), Some("in"));
    run(&mut s, "parameters.import", json!({"text": "name,expression\nimported,2\n"}));
    assert_eq!(s.doc.param("imported").map(|p| p.unit.as_str()), Some("in"));
    let (vals, _) = s.doc.param_values();
    assert!(vals.get("imported").is_some_and(|v| rel(v.v, 50.8) < 1e-9), "{:?}", vals.get("imported"));
    // An existing parameter changed without a unit keeps its own.
    run(&mut s, "parameters.change", json!({"name": "metric", "expression": "30"}));
    assert_eq!(s.doc.param("metric").map(|p| p.unit.as_str()), Some("mm"));
    // A centimetre design works the same way.
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "cm"}));
    close(added(&mut s, json!({"name": "v", "expression": "3"})), "cm", 30.0, 3.0);
}

/// Areas and volumes follow the design's length unit as lengths do: in an inch design an area
/// reads in in² and a volume in in³, a bare number in such a parameter is one of those, and a unit
/// given keeps its own.
#[test]
fn areas_and_volumes_take_the_design_unit() {
    let added = |s: &mut Session, p: Value| {
        let r = run(s, "parameters.add", p);
        (r["unit"].as_str().unwrap_or("?").to_string(), r["value"].as_f64().unwrap_or(f64::NAN), r["display_value"].as_f64().unwrap_or(f64::NAN))
    };
    let close = |got: (String, f64, f64), unit: &str, val: f64, shown: f64| {
        assert!(got.0 == unit && rel(got.1, val) < 1e-9 && rel(got.2, shown) < 1e-9, "{got:?}, expected {unit} {val} ({shown})");
    };
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    close(added(&mut s, json!({"name": "face", "expression": "645.16 mm²"})), "in²", 645.16, 1.0);
    close(added(&mut s, json!({"name": "pocket", "expression": "1 in * 2 in * 3 in"})), "in³", 6.0 * 16_387.064, 6.0);
    close(added(&mut s, json!({"name": "more", "expression": "face + 1"})), "in²", 2.0 * 645.16, 2.0);
    close(added(&mut s, json!({"name": "metric", "expression": "1 cm²", "unit": "cm²"})), "cm²", 100.0, 1.0);
    close(added(&mut s, json!({"name": "deck", "expression": "1 ft²"})), "in²", 92_903.04, 144.0);
    close(added(&mut s, json!({"name": "tank", "expression": "1 ft³"})), "in³", 28_316_846.592, 1728.0);
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "ft"}));
    close(added(&mut s, json!({"name": "deck", "expression": "2 ft * 3 ft"})), "ft²", 6.0 * 92_903.04, 6.0);
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "m"}));
    close(added(&mut s, json!({"name": "sheet", "expression": "2.5 m²"})), "m²", 2.5e6, 2.5);
}

/// Hostile parameters.add input in an inch design is refused with a reason and adds nothing.
#[test]
fn a_hostile_parameter_in_an_inch_design_is_refused() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    // 1e308 inches is past any finite millimetre value.
    for (name, e) in [("huge", "1e308"), ("inf", "1e308 * 1e308"), ("nan", "0/0"), ("bad", "2 furlong"), ("empty", " "), ("self_ref", "self_ref + 1")]
    {
        let why = err(&mut s, "parameters.add", json!({"name": name, "expression": e}));
        assert!(!why.is_empty() && s.doc.param(name).is_none(), "{name}: {why}");
    }
    let why = err(&mut s, "parameters.add", json!({"name": "u", "expression": "1", "unit": "furlong"}));
    assert!(why.contains("unknown unit"), "{why}");
    assert!(s.doc.params.is_empty());
}

/// A definition that cannot be made fails the command and leaves the design as it was: a taken,
/// reserved or malformed name, no value, a value that names itself, two different values for one
/// name, and a parameter's or configuration cell's own expression.
#[test]
fn a_refused_definition_changes_nothing() {
    let mut s = Session::default();
    block(&mut s);
    let undo = s.undo.len();
    let features = s.doc.features.len();
    let refused = [
        (json!({"distance": "len = 5"}), "there is already a parameter `len`: type `len` to use it"),
        (json!({"distance": "mm = 5"}), "`mm` is a unit name"),
        (json!({"distance": "pi = 5"}), "`pi` is a constant"),
        (json!({"distance": "w ="}), "`w =` needs a value after the `=`"),
        (json!({"distance": "w = "}), "needs a value"),
        (json!({"distance": "w = w + 1"}), "w"),
        (json!({"distance": "w = = 3"}), "unexpected `=`"),
        (json!({"distance": "= 5 ="}), ""),
        (json!({"distance": "w = 5", "distance2": "w = 6"}), "`w` is defined twice"),
    ];
    for (p, message) in refused {
        let mut q = json!({"sketch": "Base", "operation": "new"});
        for (k, v) in p.as_object().unwrap() {
            q[k] = v.clone();
        }
        let e = err(&mut s, "solid.extrude", q.clone());
        assert!(e.contains(message), "{q}: {e}");
        assert_eq!((s.undo.len(), s.doc.features.len()), (undo, features), "{q}: a refused definition changed the design");
        assert!(s.doc.param("w").is_none(), "{q}");
    }
    // The same definition twice is one parameter.
    let r = run(&mut s, "solid.extrude", json!({"sketch": "Base", "operation": "new", "distance": "w = 5", "distance2": "w = 5"}));
    assert_eq!(r["definitions"].as_array().map(Vec::len), Some(1), "{r}");
    run(&mut s, "edit.undo", json!({}));
    // A parameter's own expression or a configuration cell defines nothing.
    let e = err(&mut s, "parameters.add", json!({"name": "a", "expression": "b = 5"}));
    assert!(e.contains("cannot define another parameter `b`"), "{e}");
    assert!(s.doc.param("a").is_none() && s.doc.param("b").is_none());
    let e = err(&mut s, "parameters.change", json!({"changes": {"len": "b = 5"}}));
    assert!(e.contains("change it on its own to rename it"), "{e}");
    // Text that only looks like a definition, where no value is read, is left alone.
    let r = run(&mut s, "parameters.add", json!({"name": "label", "expression": "a = b", "unit": "text"}));
    assert!(r.get("defined").is_none(), "{r}");
}

/// Several holes made one command at a time, each with its depth typed as `ScrewDepth = 5`: the
/// first defines `ScrewDepth`, the later ones name it instead of being refused because it
/// already exists. Typed again with another value, it is still refused and changes nothing.
#[test]
fn the_same_definition_typed_again_uses_the_parameter() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 12}));
    let r = run(&mut s, "solid.hole", json!({"position": [15, 20, 12], "diameter": 5, "depth": "ScrewDepth = 5"}));
    assert_eq!(r["definitions"].as_array().map(Vec::len), Some(1), "{r}");
    let r = run(&mut s, "solid.hole", json!({"position": [45, 20, 12], "diameter": 5, "depth": "ScrewDepth = 5"}));
    assert!(r.get("definitions").is_none_or(|d| d.as_array().is_some_and(Vec::is_empty)), "nothing new is defined: {r}");
    assert_eq!(s.doc.params.iter().filter(|p| p.name == "ScrewDepth").count(), 1);
    assert_eq!(expr_of(&mut s, "ScrewDepth"), "5");
    let depths: Vec<&str> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Hole { depth, .. } => depth.as_ref().map(|d| d.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(depths, ["ScrewDepth", "ScrewDepth"]);
    run(&mut s, "parameters.change", json!({"changes": {"ScrewDepth": "8"}}));
    // Another value for the name is still a parameter that already exists.
    let undo = s.undo.len();
    let e = err(&mut s, "solid.hole", json!({"position": [30, 30, 12], "diameter": 5, "depth": "ScrewDepth = 6"}));
    assert!(e.contains("there is already a parameter `ScrewDepth`"), "{e}");
    assert_eq!(s.undo.len(), undo);
    assert_eq!(expr_of(&mut s, "ScrewDepth"), "8");
}

/// Changing a parameter to `name = expression` names it (#4071): the dimension's or feature
/// input's own parameter is renamed, references follow, and it takes the expression; no other
/// parameter is made. One undo takes both back.
#[test]
fn changing_a_parameter_to_a_definition_renames_it() {
    let mut s = Session::default();
    block(&mut s);
    let l = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let d = l["parameters"].as_array().unwrap().iter().find(|r| r["input"] == "Distance").unwrap()["name"].as_str().unwrap().to_string();
    let count = run(&mut s, "parameters.list", json!({}))["count"].clone();
    let r = run(&mut s, "parameters.change", json!({"name": d, "expression": "height = 12"}));
    assert_eq!((r["name"].as_str(), r["renamed"]["from"].as_str()), (Some("height"), Some(d.as_str())), "{r}");
    assert_eq!(expr_of(&mut s, "height"), "12");
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 12.0) < 1e-9);
    assert_eq!(run(&mut s, "parameters.list", json!({}))["count"], count, "no extra parameter");
    // A dimension's parameter too; whatever refers to it follows.
    let width =
        s.doc.sketch(s.doc.features[0].id).unwrap().constraints.iter().find_map(|c| c.param.clone().filter(|p| expr_of_now(&s, p) == "40")).unwrap();
    run(&mut s, "solid.box", json!({"length": width.clone(), "width": 5, "height": 5, "corner": [100, 0, 0]}));
    run(&mut s, "parameters.change", json!({"name": width, "expression": "wide = 50"}));
    assert_eq!(expr_of(&mut s, "wide"), "50");
    assert!(rel(volume(&mut s), 50.0 * 30.0 * 12.0 + 50.0 * 25.0) < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.param("wide").is_none());
    assert_eq!(expr_of_now(&s, &width), "40");
    // Its own name is just a change; a taken name is refused.
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "height = 14"}));
    assert_eq!(expr_of(&mut s, "height"), "14");
    let e = err(&mut s, "parameters.change", json!({"name": "height", "expression": "len = 3"}));
    assert!(e.contains("there is already a parameter `len`"), "{e}");
    let e = err(&mut s, "parameters.change", json!({"name": "height", "new_name": "h", "expression": "x = 3"}));
    assert!(e.contains("not both"), "{e}");
}

fn expr_of_now(s: &Session, name: &str) -> String {
    s.doc.param(name).map(|p| p.expr.clone()).unwrap_or_default()
}

/// #9015: `expr.evaluate` of a length with a bare offset uses the design's units.
#[test]
fn expr_evaluate_bare_offsets_follow_design_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "baseLength", "expression": "76"}));
    let r = run(&mut s, "expr.evaluate", json!({"expression": "baseLength - 1", "kind": "length"}));
    assert_eq!(r["ok"], true, "{r}");
    // 75 in in millimetres (without the fix this was 76 in − 1 mm).
    assert!((r["value"].as_f64().unwrap_or(0.0) - 75.0 * 25.4).abs() < 1e-9, "{r}");
}

/// A dimension made as `w = 20` shows `w`; typing `w = 30` over it sets `w` rather than being
/// refused as a taken name (#4071).
#[test]
fn a_definition_of_the_parameter_a_value_names_changes_it() {
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "solid.box", json!({"length": "w = 20", "width": 5, "height": 5, "corner": [100, 0, 0]}));
    let l = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let d = l["parameters"].as_array().unwrap().iter().find(|r| r["expression"] == "w").unwrap()["name"].as_str().unwrap().to_string();
    let r = run(&mut s, "parameters.change", json!({"name": d, "expression": "w = 30"}));
    assert_eq!((r["name"].as_str(), r["changed_through"].as_str()), (Some("w"), Some(d.as_str())), "{r}");
    assert_eq!((expr_of(&mut s, "w"), expr_of(&mut s, &d)), ("30".to_string(), "w".to_string()));
    let r = run(&mut s, "expr.evaluate", json!({"expression": "q = w * 2", "kind": "length"}));
    assert_eq!((r["ok"].as_bool(), r["value"].as_f64(), r["defines"].as_str()), (Some(true), Some(60.0), Some("q")), "{r}");
}

/// A diameter typed as `name = expression` into Cylinder, Sphere or Cone defines the parameter
/// as Height and Radius do, and the size follows it, also when the feature is redefined
/// (#34233). The diameter is kept as the radius `(name) / 2`, which the dialog shows as `name`.
#[test]
fn a_diameter_typed_as_a_definition_defines_the_parameter() {
    use std::f64::consts::PI;
    let radius_of = |s: &Session, name: &str| -> String {
        match s.doc.features.iter().find(|f| f.name == name).map(|f| &f.kind) {
            Some(solidcraft_doc::FeatureKind::Cylinder { radius, .. } | solidcraft_doc::FeatureKind::Sphere { radius, .. }) => radius.to_string(),
            other => panic!("{name}: {other:?}"),
        }
    };
    let mut s = Session::default();
    let r = run(&mut s, "solid.cylinder", json!({"diameter": "D1 = 8", "height": 20, "name": "Post"}));
    assert_eq!(r["defined"], "D1", "{r}");
    assert_eq!(r["definitions"], json!([{"name": "D1", "expression": "8", "unit": "mm"}]), "{r}");
    assert_eq!(radius_of(&s, "Post"), "(D1) / 2");
    assert!(rel(volume(&mut s), PI * 16.0 * 20.0) < 1e-6, "{}", volume(&mut s));
    run(&mut s, "parameters.change", json!({"name": "D1", "expression": "10 mm"}));
    assert!(rel(volume(&mut s), PI * 25.0 * 20.0) < 1e-6, "{}", volume(&mut s));

    // Redefining the cylinder with a new diameter definition makes that parameter too.
    let r =
        run(&mut s, "timeline.redefine", json!({"feature": "Post", "command": "solid.cylinder", "params": {"diameter": "D2 = 12", "height": 20}}));
    assert_eq!(r["defined"], "D2", "{r}");
    assert_eq!(radius_of(&s, "Post"), "(D2) / 2");
    assert!(rel(volume(&mut s), PI * 36.0 * 20.0) < 1e-6, "{}", volume(&mut s));

    // A sphere's diameter, and a cone's top diameter, likewise.
    let r = run(&mut s, "solid.sphere", json!({"diameter": "Ball = 6", "center": [50, 0, 0], "operation": "new", "name": "B"}));
    assert_eq!(r["defined"], "Ball", "{r}");
    assert_eq!(radius_of(&s, "B"), "(Ball) / 2");
    let r = run(&mut s, "solid.cone", json!({"diameter": 10, "top_diameter": "Tip = 4", "height": 10, "base": [100, 0, 0], "operation": "new"}));
    assert_eq!(r["defined"], "Tip", "{r}");
    assert_eq!(expr_of(&mut s, "Tip"), "4");

    // A taken name is refused as in any other field, and the design stays as it was.
    let before = s.doc.features.len();
    let e = err(&mut s, "solid.cylinder", json!({"diameter": "D1 = 3", "height": 5, "base": [0, 50, 0], "operation": "new"}));
    assert!(e.contains("already a parameter `D1`"), "{e}");
    assert_eq!(s.doc.features.len(), before);
}

/// The error of the feature named `name` in the last evaluation.
fn feature_error(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).and_then(|r| r.error.clone())
}

/// A horizontal distance from the origin to a point that is 0 (the point on the y axis) can be
/// changed to a positive value through its parameter, and back: the point moves along x and the
/// circle centred on it with it, instead of the sketch failing as a conflict.
#[test]
fn a_horizontal_distance_from_the_origin_changed_from_zero_moves_the_point() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Offset", "expression": "0 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 5], [30, 5]], "ids": ["floor"], "construction": true, "connect": false}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "floor", "mode": "horizontal"}));
    for (entities, kind, value) in [
        (json!(["origin", "floor.start"]), "vertical", json!(5)),
        (json!(["origin", "floor.start"]), "horizontal", json!(30)),
        (json!(["floor.start", "floor.end"]), "horizontal", json!(60)),
    ] {
        run(&mut s, "sketch.dimension", json!({"entities": entities, "type": kind, "value": value}));
    }
    run(&mut s, "sketch.point", json!({"point": [3, 20], "id": "hole", "construction": true, "connect": false}));
    run(&mut s, "sketch.circle.center", json!({"center": "hole", "diameter": 8}));
    run(&mut s, "sketch.dimension", json!({"entities": ["floor.start", "hole"], "type": "vertical", "value": 15}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "hole"], "type": "horizontal", "value": "Offset"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let disc = std::f64::consts::PI * 16.0 * 5.0;
    for (value, x) in [("0.5 mm", 0.5), ("0 mm", 0.0), ("0.5 mm", 0.5), ("-0 mm", 0.0)] {
        let r = run(&mut s, "parameters.change", json!({"name": "Offset", "expression": value}));
        assert_eq!(r["errors"], json!([]), "{value}: {r}");
        assert!(rel(volume(&mut s), disc) < 1e-3, "{value}");
        // The disc is centred on the point, so its box's middle in x is where the point went.
        let m = run(&mut s, "inspect.measure", json!({}));
        let b = &m["bodies"][0]["bbox"];
        let middle = (b["min"][0].as_f64().unwrap_or(f64::NAN) + b["max"][0].as_f64().unwrap_or(f64::NAN)) / 2.0;
        assert!((middle - x).abs() < 1e-3, "{value}: the point is at x = {middle}, want {x}: {m}");
    }
}

/// A sketch dimension set negative fails its sketch; the features built from it fail naming that
/// sketch, not as a sketch that must come earlier in the timeline (#9075). Their errors follow
/// the sketch's own (never an earlier one from the cache) and clear when the value is set back.
#[test]
fn a_feature_on_a_failed_sketch_names_the_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.rectangle.center", "params": {"center": [0, 0], "corner": [20, 10]}, "dimensions": {"width": 40, "height": 20}}),
    );
    let width = out["dimensions"]["width"]["param"].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    // A healthy sketch and its extrude after them.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [60, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch2", "distance": 5, "operation": "new"}));
    assert!(rel(volume(&mut s), 40.0 * 20.0 * 5.0 + 500.0) < 1e-9);

    let typed = expr_of(&mut s, &width);
    // Typed as a parameter, the value is refused (#23248). A configuration row still opens on it.
    let refused = err(&mut s, "parameters.change", json!({"name": width, "expression": "-10"}));
    assert!(refused.contains("dimension value -10") && refused.contains("the values were not changed"), "{refused}");
    assert_eq!(expr_of(&mut s, &width), typed);
    run(&mut s, "config.configure", json!({"params": [width]}));
    for value in ["-10", "-5"] {
        run(&mut s, "config.row", json!({"name": value, "values": {format!("param:{width}"): value}}));
    }
    let r = run(&mut s, "config.activate", json!({"row": "-10"}));
    let sketch = feature_error(&s, "Sketch1").unwrap_or_default();
    assert!(sketch.contains("dimension value -10"), "{sketch}");
    let extrude = feature_error(&s, "Extrude1").unwrap_or_default();
    assert!(extrude.contains("`Sketch1`") && extrude.contains("dimension value -10"), "{extrude}");
    assert!(!extrude.contains("earlier in the timeline"), "{extrude}");
    assert_eq!((feature_error(&s, "Sketch2"), feature_error(&s, "Extrude2")), (None, None), "{r}");
    // Another failing value: its own error, not the earlier one from the cache.
    run(&mut s, "config.activate", json!({"row": "-5"}));
    let extrude = feature_error(&s, "Extrude1").unwrap_or_default();
    assert!(extrude.contains("dimension value -5"), "{extrude}");
    // The failed sketch renamed: its new name.
    run(&mut s, "timeline.rename", json!({"feature": "Sketch1", "name": "Outline"}));
    let extrude = feature_error(&s, "Extrude1").unwrap_or_default();
    assert!(extrude.contains("`Outline`") && !extrude.contains("Sketch1"), "{extrude}");
    // Set back: both build again.
    let r = run(&mut s, "parameters.change", json!({"name": width, "expression": "40"}));
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(rel(volume(&mut s), 40.0 * 20.0 * 5.0 + 500.0) < 1e-9);
}

/// A value a sketch cannot take is refused naming the dimensions it changes and the constraints
/// they conflict with, not every constraint the solve gave up on. Line `c` makes 30° with `a`
/// and with `b`, which are parallel: 40° to `a` alone was refused naming the join of `a` to the
/// origin as well, which has nothing to do with it.
#[test]
fn a_value_that_over_constrains_a_sketch_names_what_it_conflicts_with() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Angles"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["a"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [30, 11]], "ids": ["b"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [60, 15]], "ids": ["c"], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c", "a"], "type": "angle", "value": "A = 30 deg"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c", "b"], "type": "angle", "value": "B = 30 deg"}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": "a", "b": "b"}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let ids = |f: &dyn Fn(&solidcraft_sketch::ConstraintKind) -> bool| -> Vec<String> {
        sk.constraints.iter().filter(|c| f(&c.kind)).map(|c| c.id.clone()).collect()
    };
    let origin_join = ids(&|k| matches!(k, solidcraft_sketch::ConstraintKind::Coincident { .. }));
    let mut want = ids(&|k| matches!(k, solidcraft_sketch::ConstraintKind::Angle { .. } | solidcraft_sketch::ConstraintKind::Parallel { .. }));
    assert_eq!((origin_join.len(), want.len()), (1, 3));
    run(&mut s, "sketch.finish", json!({}));
    let e = err(&mut s, "parameters.change", json!({"name": "A", "expression": "40 deg"}));
    assert!(e.contains("the values were not changed"), "{e}");
    let mut named: Vec<String> =
        e.split("would conflict (").nth(1).unwrap_or_default().split(')').next().unwrap_or_default().split(", ").map(str::to_string).collect();
    named.sort();
    want.sort();
    assert_eq!(named, want, "{e}: the two angles and the Parallel, not the join to the origin");
    assert!(e.contains("(`A`) is already set by `d") && e.contains("(`B`) through"), "{e}: the angles by the names the person set");
}

/// Two lengths that vertical lines tie to one size (#34270): changing one of them alone is
/// refused naming the other's parameter and what to do, not only constraint ids. Setting the
/// other to the expression the message gives lets the change through.
#[test]
fn a_value_held_by_another_dimension_names_that_dimension() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [60, 20]], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0]], "infer": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "60", "text_at": [30, 30]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "60", "text_at": [30, -10]}));
    run(&mut s, "sketch.line", json!({"points": ["l1.start", "l2.start"], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["l1.end", "l2.end"], "infer": true}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let params: Vec<String> = sk.constraints.iter().filter_map(|c| c.param.clone()).collect();
    let [a, b] = params.as_slice() else { panic!("two dimensions: {params:?}") };
    run(&mut s, "sketch.finish", json!({}));
    let e = err(&mut s, "parameters.change", json!({"name": a, "expression": "65"}));
    assert!(e.contains("would conflict (") && e.contains("the values were not changed"), "{e}");
    assert!(e.contains(&format!("`{a}` is already set by `{b}`")), "{e}: names the other dimension");
    assert!(e.contains(&format!("set `{b}` to the expression `{a}`")), "{e}: says how to keep them equal");
    run(&mut s, "parameters.change", json!({"name": b, "expression": a}));
    let r = run(&mut s, "parameters.change", json!({"name": a, "expression": "65"}));
    assert_eq!(r["errors"], json!([]), "{r}");
}

/// A circle of diameter 36 centred on the origin, with line `rim` from (18,0) out to (40,10)
/// starting on it, and line `far` that has nothing to do with either.
fn line_from_a_dimensioned_circle() -> (Session, String) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 18, "id": "c1"}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": 36}));
    run(&mut s, "sketch.line", json!({"points": [[18, 0], [40, 10]], "ids": ["rim"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[60, 0], [80, 10]], "ids": ["far"], "infer": false}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    if !sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::PointOnCurve { .. })) {
        run(&mut s, "sketch.constraint.coincident", json!({"a": "rim.start", "b": "c1"}));
    }
    (s, d["param"].as_str().unwrap().to_string())
}

/// #36177: Fix on a line is a flag, not a constraint, so the ids in the refusal could not lead
/// to it. The fixed line starts 18 from the circle's centre: 26 asks for 13. Only the fixed line
/// in the way is named, not another one.
#[test]
fn a_dimension_change_a_fixed_line_blocks_names_the_line() {
    let (mut s, d) = line_from_a_dimensioned_circle();
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["rim", "far"], "fixed": true}));
    let before = s.doc.to_json();
    let e = err(&mut s, "parameters.change", json!({"name": d, "expression": "26"}));
    assert!(e.contains("its constraints would conflict (k"), "{e}");
    assert!(e.contains("; `rim` (a line) is fixed, so it cannot move: Fix/Unfix releases it; the values were not changed"), "{e}");
    assert!(!e.contains("`far`"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    // Released, the same value is taken: the line's start follows the circle to 13 from its centre.
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["rim"], "fixed": false}));
    run(&mut s, "parameters.change", json!({"name": d, "expression": "26"}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let start = sk.point(sk.resolve_point("rim.start").unwrap()).unwrap();
    assert!(((start.x * start.x + start.y * start.y).sqrt() - 13.0).abs() < 1e-6, "{start:?}");
}

/// #17289: a rectangle's corners snapped to the origin and to a projected corner of a body hold
/// its width, and the refusal listed bare ids that did not say so. Both joins are named, with
/// what they join; deleting one of them lets the value be taken.
#[test]
fn a_width_held_by_the_origin_and_a_projected_corner_names_both() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 8, "height": 5, "center": [30, 4, 2.5]}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [30, 4, 5]}, "name": "Lid"}));
    let of = |s: &Session| s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    // The face's outline comes in projected: its corner at (60, 8) from the origin.
    let sk = of(&s);
    let at = |x: f64, y: f64| {
        let near = |p: &&solidcraft_sketch::SPoint| p.link.is_some() && (p.pos.x - x).abs() < 1e-9 && (p.pos.y - y).abs() < 1e-9;
        sk.points.iter().find(near).unwrap().id.clone()
    };
    let (near, far) = (at(0.0, 0.0), at(60.0, 8.0));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [1, 1], "p1": [50, 7]}));
    let (bottom, low, high) = (r["sides"]["bottom"].clone(), r["corners"]["bottom_left"].clone(), r["corners"]["top_right"].clone());
    let width = run(&mut s, "sketch.dimension", json!({"entities": [bottom], "value": 60}));
    let join = |s: &mut Session, a: &Value, b: &str| {
        run(s, "sketch.constraint.coincident", json!({"a": a, "b": b}))["created"]["constraints"][0].as_str().unwrap().to_string()
    };
    let (first, second) = (join(&mut s, &low, "origin"), join(&mut s, &high, &far));
    let change = json!({"name": width["param"], "expression": "30"});
    let e = err(&mut s, "parameters.change", change.clone());
    let (low, high) = (low.as_str().unwrap(), high.as_str().unwrap());
    let want = format!(
        "; {first} joins `{low}` to the sketch origin and {second} joins `{high}` to projected `{far}`, which cannot move: \
         delete one of them to free its point; the values were not changed"
    );
    assert!(e.contains("its constraints would conflict (k") && e.contains(&want), "{e}");
    assert!(!e.contains(&format!("`{near}`")), "{e}: the outline's other corner holds nothing");
    run(&mut s, "sketch.delete", json!({"entities": [second]}));
    run(&mut s, "parameters.change", change);
}

/// A length held by both another dimension and a fixed line gets both causes in one refusal. The
/// 40 and 20 long lines run end to end to `wall` at x = 60: with `wall` fixed, 50 for the first
/// needs the second to be 10 while its dimension says 20.
#[test]
fn a_length_held_by_a_dimension_and_a_fixed_line_names_both() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["l1.end", [60, 0]], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["l2.end", [60, 30]], "ids": ["wall"], "infer": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "40", "text_at": [20, 10]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "20", "text_at": [50, 10]}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let params: Vec<String> = sk.constraints.iter().filter_map(|c| c.param.clone()).collect();
    let [a, b] = params.as_slice() else { panic!("two dimensions: {params:?}") };
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["wall"], "fixed": true}));
    let before = s.doc.to_json();
    let e = err(&mut s, "parameters.change", json!({"name": a, "expression": "50"}));
    assert!(e.contains(&format!("`{a}` is already set by `{b}`")), "{e}: names the other dimension");
    assert!(e.contains("`wall` (a line) is fixed, so it cannot move"), "{e}: names the fixed line");
    assert_eq!(s.doc.to_json(), before);
}

/// Two lines of 25 end to end, up to a line fixed at x = 50 (#34371 review): they were equal,
/// but setting one to the other would still be refused, since together they must make 50. The
/// message names both reasons and does not tell the person to keep them equal.
#[test]
fn a_length_held_by_an_equal_dimension_and_a_fixed_line_is_not_told_to_equal_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [25, 0]], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["l1.end", [50, 0]], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["l2.end", [50, 30]], "ids": ["wall"], "infer": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "25", "text_at": [12, 10]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "25", "text_at": [38, 10]}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let params: Vec<String> = sk.constraints.iter().filter_map(|c| c.param.clone()).collect();
    let [a, b] = params.as_slice() else { panic!("two dimensions: {params:?}") };
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["wall"], "fixed": true}));
    let e = err(&mut s, "parameters.change", json!({"name": a, "expression": "35"}));
    assert!(e.contains(&format!("`{a}` is already set by `{b}`")), "{e}: names the other dimension");
    assert!(e.contains("`wall` (a line) is fixed, so it cannot move"), "{e}: names the fixed line");
    assert!(!e.contains("to keep them equal"), "{e}: 35 and 35 do not make 50");
}

/// The same two lines of 25 up to a projected edge at x = 50 (#34371 review): an edge that stays
/// with its source holds the ends as a fixed line does, but Fix/Unfix cannot release it, so it is
/// named with the join that can be deleted instead (#17289). Setting one length to the other is refused there too, so it is not suggested.
#[test]
fn a_length_held_by_an_equal_dimension_and_a_projected_edge_is_not_told_to_equal_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [25, 0]], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["l1.end", [50, 0]], "infer": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "25", "text_at": [12, 10]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "25", "text_at": [38, 10]}));
    // Last, as the lengths already end there: with the edge first, the second would be refused as
    // already determined.
    let edge = run(&mut s, "sketch.project", json!({"refs": [{"body": "Block", "edge": [50, 15, 0]}]}))["links"][0]["curves"][0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l2.end", "b": &edge}));
    let e = refusal_naming_the_other(&mut s, "35");
    assert!(!e.contains("to keep them equal"), "{e}: 35 and 35 do not make 50");
    assert!(!e.contains("Fix/Unfix"), "{e}: nothing here can be released");
    assert!(e.contains(&format!("joins `l2.end` to projected `{}`, which cannot move", edge.as_str().unwrap())), "{e}: names what holds the end");
}

/// A conflict that is there without the fixed line does not blame it: the parallel lines' angles
/// to a third line disagree whether or not an unrelated line is fixed.
#[test]
fn a_fixed_line_that_takes_no_part_in_a_conflict_is_not_named() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["a"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [30, 11]], "ids": ["b"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [60, 15]], "ids": ["c"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[80, 0], [90, 5]], "ids": ["far"], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c", "a"], "type": "angle", "value": "A = 30 deg"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c", "b"], "type": "angle", "value": "B = 30 deg"}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": "a", "b": "b"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["far"], "fixed": true}));
    let e = err(&mut s, "parameters.change", json!({"name": "A", "expression": "40 deg"}));
    assert!(e.contains("would conflict (") && !e.contains("fixed"), "{e}");
}

/// A finished sketch with one line (0,0)-(30,0) whose length is dimensioned to parameter `L`.
fn line_dimensioned_by_a_parameter() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "30"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "L"}));
    run(&mut s, "sketch.finish", json!({}));
    let feature = s.doc.find_feature("Sketch1").map(|f| f.id).unwrap_or_default();
    (s, feature)
}

/// #9729: `sketch.dimension` refuses 0 ("that would shrink l1 to a point") but a value edit
/// let it through: the line collapsed to a point and every later value counted as a conflict,
/// so only Undo recovered — and after a save and reopen there is no Undo. A value edit now
/// runs the same shrink/fling checks `settle` runs, so the zero is refused where it happens.
#[test]
fn a_parameter_that_shrinks_a_dimensioned_line_to_a_point_is_refused() {
    let (mut s, feature) = line_dimensioned_by_a_parameter();
    let e = err(&mut s, "parameters.change", json!({"name": "L", "expression": "0"}));
    assert!(e.contains("shrink l1 to a point") && e.contains("the values were not changed"), "{e}");
    // The line is where it was and the sketch still solves.
    assert!((far_x(&s, feature) - 30.0).abs() < 1e-6);
    assert!(s.model.state().sketch(feature).unwrap().report.keeps_orientation());
    // Other values still work, in both directions: the sketch was never stored collapsed.
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "20"}));
    assert!((far_x(&s, feature) - 20.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "30"}));
    assert!((far_x(&s, feature) - 30.0).abs() < 1e-6);
}

/// The largest x among the stored sketch's points: the line's far end.
fn far_x(s: &Session, feature: u64) -> f64 {
    stored_points(s, feature).iter().map(|p| p.x).fold(f64::MIN, f64::max)
}

/// The same through a configuration row: the strict switch (`refuse_failures`) refuses a row
/// whose value collapses the line; the plain switch opens it, keeps the line's stored shape and
/// lists the sketch; the Default row can still be activated afterwards.
#[test]
fn a_configuration_row_that_shrinks_a_dimensioned_line_to_a_point_is_refused() {
    let (mut s, feature) = line_dimensioned_by_a_parameter();
    run(&mut s, "config.configure", json!({"params": ["L"]}));
    run(&mut s, "config.row", json!({"name": "Zero", "values": {"param:L": "0"}}));
    let e = err(&mut s, "config.activate", json!({"row": "Zero", "refuse_failures": true}));
    assert!(e.contains("shrink l1 to a point"), "{e}");
    let opened = run(&mut s, "config.activate", json!({"row": "Zero"}));
    assert_eq!(opened["active"], "Zero", "{opened}");
    assert!(opened.to_string().contains("shrink l1 to a point"), "{opened}");
    assert!((far_x(&s, feature) - 30.0).abs() < 1e-6, "the line keeps its stored shape");
    // The Default row still activates and the line is untouched.
    run(&mut s, "config.activate", json!({"row": "Default"}));
    assert!((far_x(&s, feature) - 30.0).abs() < 1e-6);
}

/// #29573: two fillets side by side whose radius is a parameter. At half the width they would
/// make a full round, which the Fillet tool makes by removing the line between them; a value
/// change cannot remove a curve, so it squeezes that line to a point and is refused. The
/// refusal says so and names the full round's radius, so the user knows what to do instead.
#[test]
fn a_parameter_fillet_radius_at_a_full_round_is_refused_with_its_radius() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "20"}));
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "4"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 30]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut s, "sketch.fillet", json!({"points": ["l3.start", "l3.end"], "radius": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    // Just under half the width the line between the arcs is short but still there.
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "w/2 - 0.01"}));
    let e = err(&mut s, "parameters.change", json!({"name": "r", "expression": "w/2"}));
    assert!(e.contains("shrink l3 to a point") && e.contains("the values were not changed"), "{e}");
    assert!(e.contains("full round") && e.contains("10 mm") && e.contains("Fillet"), "{e}");
    // The refused value was not stored, and the sketch still follows other values.
    let r = run(&mut s, "parameters.change", json!({"name": "r", "expression": "5"}));
    assert_eq!(r["value"].as_f64(), Some(5.0), "{r}");
}

/// The far x of a sketch's stored points, after `width` is changed to each of `ok` in turn.
fn assert_width_follows(s: &mut Session, feature: u64, ok: &[f64]) {
    for width in ok {
        run(s, "parameters.change", json!({"name": "width", "expression": format!("{width} mm")}));
        let far = far_x(s, feature);
        assert!((far - width).abs() < 1e-6, "{width}: {far}");
    }
}

/// #39654: a line runs smoothly into a curve 10 mm wide, 40 mm wide together. At 5 mm the line
/// would have to be 5 - 10 = -5 mm long: it turned round and ran back over the curve, reported
/// solved. The change is refused, as it was for an arc without a sweep dimension.
#[test]
fn a_width_that_would_fold_a_line_back_over_the_curve_it_runs_into_is_refused() {
    let arc = |s: &mut Session| {
        run(s, "sketch.arc.center_point", json!({"center": [30, 10], "start": [30, 0], "end": [40, 10]}));
        run(s, "sketch.constraint.tangent", json!({"a": "l1", "b": "a1"}));
        run(s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": "10 mm"}));
        run(s, "sketch.dimension", json!({"entities": ["a1"], "type": "sweep", "value": "90 deg"}));
        "a1.end".to_string()
    };
    let spline = |s: &mut Session, joint: &str, points: &[[f64; 2]]| {
        run(s, "sketch.spline.control_point", json!({"points": points}));
        run(s, "sketch.constraint.coincident", json!({"a": "l1.end", "b": "p1"}));
        run(s, joint, json!({"a": "l1", "b": "s1"}));
        for (i, [x, y]) in points.iter().enumerate().skip(1) {
            let entities = json!(["l1.end", format!("p{}", i + 1)]);
            run(s, "sketch.dimension", json!({"entities": entities, "type": "distance_x", "value": x - 30.0}));
            if *y > 0.0 {
                run(s, "sketch.dimension", json!({"entities": entities, "type": "distance_y", "value": y}));
            }
        }
        format!("p{}", points.len())
    };
    // Measured from the origin, the change is first solved with the origin held, and that result
    // is stored; measured to it, the origin is not held and the evaluation solves alone.
    let cases = ["arc", "tangent spline", "curvature spline"].into_iter().flat_map(|case| [(case, true), (case, false)]);
    for (case, from_origin) in cases {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "width", "expression": "40 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
        run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
        let end = match case {
            "arc" => arc(&mut s),
            "tangent spline" => spline(&mut s, "sketch.constraint.tangent", &[[30.0, 0.0], [34.0, 0.0], [40.0, 4.0], [40.0, 10.0]]),
            _ => spline(&mut s, "sketch.constraint.curvature", &[[30.0, 0.0], [33.0, 0.0], [36.0, 0.0], [40.0, 4.0], [40.0, 10.0]]),
        };
        let entities = if from_origin { json!(["origin", end]) } else { json!([end, "origin"]) };
        run(&mut s, "sketch.dimension", json!({"entities": entities, "type": "distance_x", "value": "width"}));
        run(&mut s, "sketch.finish", json!({}));
        let feature = s.doc.find_feature("Sketch1").map(|f| f.id).unwrap_or_default();
        let e = err(&mut s, "parameters.change", json!({"name": "width", "expression": "5 mm"}));
        assert!(e.contains("flip the sketch over") || e.contains("shrink l1 to a point"), "{case}, from the origin {from_origin}: {e}");
        assert!(e.contains("the values were not changed"), "{case}, from the origin {from_origin}: {e}");
        assert!((far_x(&s, feature) - 40.0).abs() < 1e-6, "{case}, from the origin {from_origin}: the sketch is where it was");
        // Widths that leave the line a length still work, both ways.
        assert_width_follows(&mut s, feature, &[12.0, 40.0]);
    }
}

/// #39654: the same with an offset curve in the sketch, whose second solve, with the offset in
/// place, started from the folded line and reported it solved.
#[test]
fn a_width_that_would_fold_a_line_back_is_refused_beside_an_offset_curve() {
    for from_origin in [true, false] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "width", "expression": "40 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
        run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [30, 10], "start": [30, 0], "end": [40, 10]}));
        run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "a1"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": "10 mm"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "sweep", "value": "90 deg"}));
        let entities = if from_origin { json!(["origin", "a1.end"]) } else { json!(["a1.end", "origin"]) };
        run(&mut s, "sketch.dimension", json!({"entities": entities, "type": "distance_x", "value": "width"}));
        // Left of the origin, so the arc's end stays the farthest point.
        run(&mut s, "sketch.line", json!({"points": [[-30, 30], [-10, 30]]}));
        run(&mut s, "sketch.offset", json!({"curves": ["l2"], "distance": 2, "side": [-20, 40]}));
        run(&mut s, "sketch.finish", json!({}));
        let feature = s.doc.find_feature("Sketch1").map(|f| f.id).unwrap_or_default();
        assert_eq!(s.doc.sketch(feature).unwrap().offsets.len(), 1);
        let e = err(&mut s, "parameters.change", json!({"name": "width", "expression": "5 mm"}));
        assert!(e.contains("flip the sketch over") && e.contains("the values were not changed"), "from the origin {from_origin}: {e}");
        assert!((far_x(&s, feature) - 40.0).abs() < 1e-6, "from the origin {from_origin}: the sketch is where it was");
        assert_width_follows(&mut s, feature, &[12.0, 40.0]);
    }
}

/// #39654: a line's length keeps the line's start (#6070) where one solve with the start held
/// folds a joint back and only steps keep it smooth. Nothing else holds this sketch in place: a
/// line into an arc of radius 10, and that into one of radius 30 turning the same way, whose
/// centres are 30 - 10 = 20 apart where the joint is smooth and 30 + 10 = 40 where it folds.
#[test]
fn a_length_solved_in_steps_keeps_the_start_of_its_line() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[50, 20], [80, 20]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [80, 30], "start": [80, 20], "end": [90, 30]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [60, 30], "start": [90, 30], "end": [76.2091, 55.2441]}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "a1"}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "a1", "b": "a2"}));
    let length = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "30 mm"}));
    let length = length["param"].as_str().unwrap().to_string();
    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": "10 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["a2"], "type": "radius", "value": "30 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1.start", "a2.end"], "type": "distance_x", "value": "30 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1.start", "a2.end"], "type": "distance_y", "value": "35 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    let feature = s.doc.find_feature("Sketch1").map(|f| f.id).unwrap_or_default();
    let at = |s: &Session, id: &str| s.doc.sketch(feature).unwrap().point_by_ref(id).map(|p| p.pos).unwrap();
    let start = at(&s, "l1.start");
    for value in [12.0, 30.0, 8.0] {
        run(&mut s, "parameters.change", json!({"name": length, "expression": format!("{value} mm")}));
        assert!(at(&s, "l1.start").dist(start) < 1e-6, "{value}: the start moved from {start:?} to {:?}", at(&s, "l1.start"));
        assert!((at(&s, "l1.end").dist(start) - value).abs() < 1e-6, "{value}: {:?}", at(&s, "l1.end"));
        let apart = at(&s, "a1.center").dist(at(&s, "a2.center"));
        assert!((apart - 20.0).abs() < 1e-5, "{value}: the centres are {apart} apart");
    }
}

/// #39654: a joint that already doubles back, as a design saved so has it, is not kept so: a
/// width that gives the line a length again is taken, and makes the joint smooth.
#[test]
fn a_line_stored_folded_back_over_its_arc_unfolds_with_the_width() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "5 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [-5, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-5, 10], "start": [-5, 0], "end": [5, 10]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "a1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": "10 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "sweep", "value": "90 deg"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "a1.end"], "type": "distance_x", "value": "width"}));
    run(&mut s, "sketch.finish", json!({}));
    let feature = s.doc.find_feature("Sketch1").map(|f| f.id).unwrap_or_default();
    let line_end = |s: &Session| s.doc.sketch(feature).unwrap().point_by_ref("l1.end").map(|p| p.pos.x).unwrap();
    assert!((line_end(&s) + 5.0).abs() < 1e-6, "{}", line_end(&s));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "12 mm"}));
    assert!((line_end(&s) - 2.0).abs() < 1e-6, "{}", line_end(&s));
}

/// #39656: a level line runs into an arc of a given sweep that ends at (16, 40). The line is
/// 16 - 40 / tan(sweep / 2) long: 0.2436 at 137 degrees, nothing at 136.4 and less below. There
/// the solve squeezed it to 0.00002 mm, where a level within the solver's tolerance is no
/// direction, and reported it solved; going back was then refused.
#[test]
fn a_sweep_that_would_squeeze_a_level_line_away_is_refused() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "sweep", "expression": "150 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5.282, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [5.282, 21.4359], "start": [5.282, 0], "end": [16, 40]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "a1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "sweep", "value": "sweep"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "a1.end"], "type": "distance_x", "value": "16 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "a1.end"], "type": "distance_y", "value": "40 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    let feature = s.doc.find_feature("Sketch1").map(|f| f.id).unwrap_or_default();
    for sweep in [136, 135, 134, 132] {
        let e = err(&mut s, "parameters.change", json!({"name": "sweep", "expression": format!("{sweep} deg")}));
        assert!(e.contains("shrink l1 to a point") && e.contains("the values were not changed"), "{sweep}: {e}");
    }
    for sweep in [137.0_f64, 150.0] {
        run(&mut s, "parameters.change", json!({"name": "sweep", "expression": format!("{sweep} deg")}));
        let sk = s.doc.sketch(feature).unwrap();
        let end = sk.point_by_ref("l1.end").map(|p| p.pos).unwrap();
        let long = 16.0 - 40.0 / (sweep.to_radians() / 2.0).det_tan();
        assert!((end.x - long).abs() < 1e-5, "{sweep}: {end:?}, {long}");
    }
}

/// #10747: `value` means millimetres (and degrees) in every reply — add, change and list —
/// with the parameter's own unit in `display_value`. Reported numbers carry no float noise;
/// stored values keep full precision.
#[test]
fn value_means_the_same_unit_in_every_reply() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    let a = run(&mut s, "parameters.add", json!({"name": "L", "expression": "2"}));
    assert_eq!((a["value"].as_f64(), a["display_value"].as_f64()), (Some(50.8), Some(2.0)), "{a}");
    // The change reply is rounded too: 3 in is 76.2, not 76.19999999999999.
    let c = run(&mut s, "parameters.change", json!({"name": "L", "expression": "3"}));
    assert_eq!((c["value"].as_f64(), c["display_value"].as_f64()), (Some(76.2), Some(3.0)), "{c}");
    run(&mut s, "parameters.add", json!({"name": "d1", "expression": "L"}));
    run(&mut s, "parameters.add", json!({"name": "d2", "expression": "1 in"}));
    let l = run(&mut s, "parameters.list", json!({}));
    // Every row's `value` is mm, whatever the parameter's own unit (#10747).
    for (name, mm) in [("L", 76.2), ("d1", 76.2), ("d2", 25.4)] {
        assert_eq!(row(&l, name)["value"], mm, "{name}: {l}");
    }
    assert_eq!(row(&l, "L")["display_value"], 3.0, "{l}");
    assert_eq!(row(&l, "d2")["display_value"], 1.0, "{l}");
    // An angle reports degrees like every other reply, without the noise.
    let a = run(&mut s, "parameters.add", json!({"name": "ang", "expression": "30 deg"}));
    assert_eq!((a["value"].as_f64(), a["display_value"].as_f64()), (Some(30.0), Some(30.0)), "{a}");
    // Only what is reported is rounded: the stored value keeps full precision — the raw
    // own-unit conversion still says 29.999999999999996.
    let (vals, _) = s.doc.param_values();
    assert_eq!(s.doc.param_display_value(&vals, "ang"), Some(29.999999999999996), "the stored angle keeps its bits");
}

/// #10747: exports carry the numbers a person would read, not float noise. The `value`
/// column keeps the number in the parameter's own unit, as it always did.
#[test]
fn exports_round_reported_numbers() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "ang", "expression": "30 deg"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "1.2 in"}));
    run(&mut s, "parameters.add", json!({"name": "s", "expression": "0.1 + 0.2"}));
    let csv = run(&mut s, "parameters.export", json!({"format": "csv"}))["text"].as_str().unwrap_or_default().to_string();
    assert!(csv.contains("ang,deg,30 deg,30,,false"), "{csv}");
    assert!(csv.contains("w,mm,1.2 in,30.48,,false"), "{csv}");
    assert!(csv.contains("s,mm,0.1 + 0.2,0.3,,false"), "{csv}");
    let json_text = run(&mut s, "parameters.export", json!({"format": "json"}))["text"].as_str().unwrap_or_default().to_string();
    let rows: Vec<Value> = serde_json::from_str(&json_text).unwrap_or_default();
    let vals: Vec<f64> = rows.iter().filter_map(|r| r["value"].as_f64()).collect();
    assert_eq!(vals, vec![30.0, 30.48, 0.3], "{json_text}");
}

#[test]
fn rebuild_diagnostics_include_failed_sketch_solves() {
    use crate::schema::parameters::FailedFeature;
    use std::sync::Arc;

    let mut s = Session::default();
    block(&mut s);
    let mut results = s.model.results.clone();
    let r = results.iter_mut().find(|r| r.state.sketch(r.id).is_some()).unwrap();
    r.warning = Some("sketch solve failed".into());
    r.error = None;
    assert!(FailedFeature::message(r).is_none(), "a warning alone is not a failed rebuild");
    let state = Arc::make_mut(&mut r.state);
    let sketch = state.sketches.iter_mut().find(|sk| sk.feature == r.id).unwrap();
    Arc::make_mut(sketch).report.status = solidcraft_sketch::SolveStatus::Failed;
    assert_eq!(FailedFeature::message(r).as_deref(), Some("sketch solve failed"));
    let name = r.name.clone();
    assert!(FailedFeature::of(&results).iter().any(|f| f.feature == name && f.error == "sketch solve failed"));
}

/// #25214: a driven dimension placed without a name is named later, outside sketch editing. The
/// name then lists it, reads like one given at placement, and one undo takes it back.
#[test]
fn an_unnamed_driven_dimension_is_named_later_with_parameters_name_driven() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 40}));
    let driven = run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true}));
    assert!(driven["param"].is_null(), "no name yet: {driven}");
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.find_feature("Sketch1").map(|f| f.id).unwrap_or_default();
    let ids = |driven: bool| -> Vec<String> {
        let sk = s.doc.sketch(sketch).expect("the sketch");
        sk.constraints.iter().filter(|c| c.kind.is_dimension() && c.driven == driven).map(|c| c.id.clone()).collect()
    };
    let (constraint, driving) = (ids(true).remove(0), ids(false).remove(0));
    assert!(run(&mut s, "parameters.list", json!({"filter": "driven"}))["parameters"].as_array().is_some_and(Vec::is_empty));
    let before = s.doc.to_json();

    // Refused: blank, invalid, a name in use, an unknown sketch or dimension, and a driving dimension.
    for name in ["", "  ", "1bad", "sin"] {
        err(&mut s, "parameters.name_driven", json!({"sketch": sketch, "constraint": constraint, "name": name}));
    }
    err(&mut s, "parameters.name_driven", json!({"sketch": 9999, "constraint": constraint, "name": "diag"}));
    err(&mut s, "parameters.name_driven", json!({"sketch": sketch, "constraint": "nope", "name": "diag"}));
    err(&mut s, "parameters.name_driven", json!({"sketch": sketch, "constraint": driving, "name": "diag"}));
    assert_eq!(s.doc.to_json(), before, "refused calls change nothing");

    let named = run(&mut s, "parameters.name_driven", json!({"sketch": sketch, "constraint": constraint, "name": " diag "}));
    assert_eq!(named["name"], "diag", "{named}");
    let all = run(&mut s, "parameters.list", json!({}));
    let diag = row(&all, "diag");
    assert_eq!(diag["source"], "driven", "{all}");
    assert_eq!(diag["read_only"], true, "{all}");
    assert!((diag["value"].as_f64().unwrap_or_default() - 50.0).abs() < 1e-6, "{diag}");
    assert!(err(&mut s, "parameters.name_driven", json!({"sketch": sketch, "constraint": constraint, "name": "other"})).contains("already named"));
    let ev = run(&mut s, "expr.evaluate", json!({"expression": "diag * 2"}));
    assert!((ev["value"].as_f64().unwrap_or_default() - 100.0).abs() < 1e-6, "{ev}");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #14426: a named driven sketch dimension appears as a read-only parameter in `parameters.list`,
/// drives downstream features and later sketches, updates automatically when upstream geometry
/// changes, and follows `parameters.rename`. #7040 asked for this: a name of one's own on a driven
/// dimension (here `diag`, the 30 x 40 rectangle's diagonal, 50 mm).
#[test]
fn driven_dimension_as_read_only_parameter_drives_extrude_and_later_sketch() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "30 mm"}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "h"}));
    let driven = run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
    assert_eq!(driven["driven"], true, "{driven}");
    assert_eq!(driven["param"], "diag", "{driven}");
    assert!((driven["measured"].as_f64().unwrap_or_default() - 50.0).abs() < 1e-6, "{driven}");
    run(&mut s, "sketch.finish", json!({}));

    let all = run(&mut s, "parameters.list", json!({}));
    let diag = row(&all, "diag");
    assert_eq!(diag["source"], "driven", "{all}");
    assert_eq!(diag["read_only"], true, "{all}");
    assert_eq!(diag["feature"], "Sketch1", "{all}");
    assert!((diag["value"].as_f64().unwrap_or_default() - 50.0).abs() < 1e-6, "{diag}");
    let only_driven = run(&mut s, "parameters.list", json!({"filter": "driven"}));
    assert_eq!(only_driven["parameters"].as_array().map(Vec::len), Some(1), "{only_driven}");

    let ev = run(&mut s, "expr.evaluate", json!({"expression": "diag * 2"}));
    assert!((ev["value"].as_f64().unwrap_or_default() - 100.0).abs() < 1e-6, "{ev}");

    run(&mut s, "solid.extrude", json!({"distance": "diag / 2", "body_name": "Block"}));
    assert!(rel(volume(&mut s), 30.0 * 40.0 * 25.0) < 1e-6);

    // A later sketch's driving dimension can also reference `diag`.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [150, 0]]}));
    let d2 = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "diag"}));
    assert!((d2["measured"].as_f64().unwrap_or_default() - 50.0).abs() < 1e-6, "{d2}");
    run(&mut s, "sketch.finish", json!({}));
    let sketch2_id = s.doc.find_feature("Sketch2").map(|f| f.id).unwrap_or_default();

    // Editing upstream `w` updates `diag`, recomputes the extrude and updates `Sketch2`.
    let ch = run(&mut s, "parameters.change", json!({"name": "w", "expression": "60 mm"}));
    assert_eq!(ch["errors"], json!([]), "{ch}");
    let expected_diag = (60.0_f64.det_powi(2) + 40.0_f64.det_powi(2)).sqrt();
    let updated = run(&mut s, "parameters.list", json!({"filter": "driven"}));
    assert!((row(&updated, "diag")["value"].as_f64().unwrap_or_default() - expected_diag).abs() < 1e-3, "{updated}");
    assert!(rel(volume(&mut s), 60.0 * 40.0 * (expected_diag / 2.0)) < 1e-6);
    let state = s.model.state();
    let ss2 = state.sketch(sketch2_id).unwrap();
    let (a, b) = (ss2.sketch.points[1].pos, ss2.sketch.points[2].pos);
    assert!(((a.x - b.x).det_hypot(a.y - b.y) - expected_diag).abs() < 1e-5);

    // Renaming the driven parameter updates downstream references without breaking geometry.
    let ren = run(&mut s, "parameters.rename", json!({"name": "diag", "new_name": "hyp"}));
    assert!(ren["references_updated"].as_u64().unwrap_or_default() >= 2, "{ren}");
    let users = run(&mut s, "parameters.users", json!({"name": "hyp"}));
    assert!(!users["users"].as_array().unwrap_or(&Vec::new()).is_empty(), "{users}");
    assert!(rel(volume(&mut s), 60.0 * 40.0 * (expected_diag / 2.0)) < 1e-6);
}

/// A driven dimension named like a generated name (`d1`) keeps it to itself: a feature made
/// after it names its inputs past it, as a new dimension and the file reader do, so each input
/// can be changed by its name.
#[test]
fn a_new_features_inputs_do_not_take_a_driven_dimensions_name() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "d1"}));
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}))["feature"].as_u64().unwrap_or_default();
    let names = s.doc.feature(made).map(|f| f.param_names.clone()).unwrap_or_default();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(!names.iter().any(|n| n == "d1"), "the box took the driven dimension's name: {names:?}");
    run(&mut s, "parameters.change", json!({"name": names[0], "expression": "4 mm"}));
    assert!(rel(volume(&mut s), 16.0) < 1e-9, "the box's length changes by its name");
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).map(|d| d.to_json()).unwrap_or_default();
    assert_eq!(reopened, saved, "the design opens as it was saved");
}

/// #14426: self-references, forward-references and attempts to overwrite or delete a read-only
/// driven dimension parameter are cleanly rejected, and `sketch.toggle_driven` can name a driven
/// dimension.
#[test]
fn driven_dimension_parameter_rejects_cycles_forward_refs_and_mutations() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "30 mm"}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "h"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));

    // Another dimension of the same sketch may use it when it doesn't move what `diag` measures
    // (#11138): a line apart from the rectangle takes its 50 mm diagonal.
    let extra = run(&mut s, "sketch.line", json!({"points": [[80, 0], [100, 0]]}));
    let extra_line = extra["curve"].as_str().unwrap_or("l5").to_string();
    let span = run(&mut s, "sketch.dimension", json!({"entities": [extra_line], "value": "diag"}))["param"].as_str().unwrap().to_string();
    let list = run(&mut s, "parameters.list", json!({}));
    assert!((row(&list, &span)["value"].as_f64().unwrap_or_default() - 50.0).abs() < 1e-6, "{list}");
    // One that moves it is refused: the rectangle's height would depend on itself.
    let height = run(&mut s, "parameters.list", json!({}))["parameters"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["expression"] == "h"))
        .and_then(|r| r["name"].as_str())
        .map(str::to_string)
        .expect("the height's dimension parameter");
    let loop_err = err(&mut s, "parameters.change", json!({"name": height, "expression": "diag * 0.8"}));
    assert!(loop_err.contains("circular reference"), "{loop_err}");
    run(&mut s, "sketch.finish", json!({}));
    // `w` follows: 60 makes the diagonal 72.11, and the line takes it in the same rebuild.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "60 mm"}));
    let list = run(&mut s, "parameters.list", json!({}));
    let diag = (60.0_f64.det_powi(2) + 40.0_f64.det_powi(2)).sqrt();
    assert!((row(&list, &span)["value"].as_f64().unwrap_or_default() - diag).abs() < 1e-6, "{list}");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "30 mm"}));

    // Indirect self-reference via an upstream driving parameter is rejected.
    let cycle_err = err(&mut s, "parameters.change", json!({"name": "w", "expression": "diag"}));
    assert!(cycle_err.contains("circular reference"), "{cycle_err}");

    // Read-only driven parameter cannot be edited, overwritten, deleted or imported over.
    assert!(err(&mut s, "parameters.change", json!({"name": "diag", "expression": "100"})).contains("read-only"));
    assert!(err(&mut s, "parameters.change", json!({"changes": {"diag": "100"}})).contains("read-only"));
    assert!(err(&mut s, "parameters.add", json!({"name": "diag", "expression": "100"})).contains("already a parameter"));
    assert!(err(&mut s, "parameters.delete", json!({"name": "diag"})).contains("driven dimension"));
    assert!(err(&mut s, "parameters.import", json!({"text": "name,expression\ndiag,100 mm\n"})).contains("read-only"));

    // An unnamed driven dimension in a later sketch can be named via `sketch.toggle_driven`.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [25, 0]]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "driven": true}));
    let sketch2_id = s.doc.find_feature("Sketch2").map(|f| f.id).unwrap_or_default();
    let driven_cid = s.doc.sketch(sketch2_id).unwrap().constraints.iter().find(|c| c.driven).map(|c| c.id.clone()).unwrap();
    let named = run(&mut s, "sketch.toggle_driven", json!({"constraint": driven_cid, "driven": true, "name": "late_dim"}));
    assert_eq!(named["param"], "late_dim", "{named}");
    run(&mut s, "sketch.finish", json!({}));

    let list = run(&mut s, "parameters.list", json!({"filter": "driven"}));
    assert_eq!(row(&list, "late_dim")["feature"], "Sketch2", "{list}");
    assert!((row(&list, "late_dim")["value"].as_f64().unwrap_or_default() - 25.0).abs() < 1e-6, "{list}");

    // Forward-reference from an earlier sketch's driving parameter to `late_dim` is rejected.
    let fwd_err = err(&mut s, "parameters.change", json!({"name": "w", "expression": "late_dim"}));
    assert!(fwd_err.contains("forward reference"), "{fwd_err}");
}

thread_local! {
    static PARAM_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One parameter row read while looking up dimension parameters (#28857).
pub(super) fn count_param_row() {
    PARAM_ROWS.with(|n| n.set(n.get() + 1));
}

/// A parameter change reads the parameter table once, not once per dimension (#28857).
mod param_lookup {
    use super::super::{construction_offset_hold, dimension_held_points, held_for_parameter, param_exprs};
    use super::*;
    use solidcraft_doc::{Document, FeatureKind, expr};
    use solidcraft_sketch::Sketch;

    /// The lookup before #28857, a `Document::param` scan per dimension, and the rows it read.
    fn held_before(sketch: &Sketch, doc: &Document, name: &str) -> (Option<Vec<usize>>, usize) {
        let (mut offset, mut rows) = (None, 0);
        for c in sketch.constraints.iter().filter(|c| !c.driven) {
            let Some(param) = c.param.as_deref() else { continue };
            if param == name {
                let points = dimension_held_points(sketch, &c.kind);
                return ((!points.is_empty()).then_some(points), rows);
            }
            let found = doc.params.iter().position(|p| p.name == param);
            rows += found.map_or(doc.params.len(), |i| i + 1);
            if !found.is_some_and(|i| expr::references(&doc.params[i].expr).iter().any(|r| r == name)) {
                continue;
            }
            let points = construction_offset_hold(sketch, &c.kind);
            if !points.is_empty() && offset.is_none() {
                offset = Some(points);
            }
        }
        (offset, rows)
    }

    /// `k` pockets, each its own sketch: a rectangle placed from the origin by `gap` (a
    /// construction offset that mentions it) and sized by `w<i>` and a plain number.
    fn pockets(k: usize) -> Session {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
        for i in 0..k {
            let x = 30.0 * i as f64;
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x + 5.0, 5], "p1": [x + 25.0, 20]}));
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": format!("gap + {x}")}));
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "vertical", "value": "gap"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": format!("w{i} = 20")}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 15}));
            run(&mut s, "sketch.finish", json!({}));
        }
        s
    }

    fn sketches(doc: &Document) -> impl Iterator<Item = &Sketch> {
        doc.features.iter().filter_map(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => Some(sketch),
            _ => None,
        })
    }

    #[test]
    fn a_parameter_change_reads_the_table_once_and_holds_the_same_points() {
        let mut s = pockets(12);
        // The last width's dimension has its own parameter, whose expression is `w11`: that
        // one drives it directly and holds the side's start; `w11` only mentions it.
        let side = s.doc.params.iter().find(|p| p.expr == "w11").map(|p| p.name.clone()).unwrap();
        let exprs = param_exprs(&s.doc);
        for name in [side.as_str(), "w11", "gap"] {
            let before: Vec<_> = sketches(&s.doc).map(|sk| held_before(sk, &s.doc, name).0).collect();
            let now: Vec<_> = sketches(&s.doc).map(|sk| held_for_parameter(sk, &exprs, name)).collect();
            assert_eq!(now, before, "{name}");
            assert_eq!(before.iter().any(Option::is_some), name != "w11", "{name} holds points: {before:?}");
        }
        let name = side.as_str();
        let rows_before: usize = sketches(&s.doc).map(|sk| held_before(sk, &s.doc, name).1).sum();
        PARAM_ROWS.with(|n| n.set(0));
        run(&mut s, "parameters.change", json!({"name": name, "expression": "22 mm"}));
        let rows = PARAM_ROWS.with(|n| n.get());
        println!("rows read: {rows_before} before, {rows} now");
        assert_eq!(rows, s.doc.params.len());
        assert!(rows_before >= 10 * rows, "rows read: {rows_before} before, {rows} now");
    }

    /// Random parameters, expressions, duplicate names (the first wins), missing parameters and
    /// driven dimensions give the same held points as the scan.
    #[test]
    fn held_points_match_the_scan_on_random_tables() {
        let session = pockets(4);
        let base: &Document = &session.doc;
        let mut seed = 28857u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n.max(1)
        };
        for _ in 0..40 {
            let mut doc = base.clone();
            let mut pool: Vec<String> = doc.params.iter().map(|p| p.name.clone()).collect();
            pool.push("ghost".into());
            for p in doc.params.iter_mut() {
                p.expr = match next(3) {
                    0 => format!("{} * 2 + {}", pool[next(pool.len())], pool[next(pool.len())]),
                    1 => pool[next(pool.len())].clone(),
                    _ => "7 mm".into(),
                };
            }
            for _ in 0..next(4) {
                let mut dup = doc.params[next(doc.params.len())].clone();
                dup.expr = pool[next(pool.len())].clone();
                let at = next(doc.params.len() + 1);
                doc.params.insert(at, dup);
            }
            for f in doc.features.iter_mut() {
                let FeatureKind::Sketch { sketch, .. } = &mut f.kind else { continue };
                for c in sketch.constraints.iter_mut() {
                    if next(3) == 0 {
                        c.param = (next(5) > 0).then(|| pool[next(pool.len())].clone());
                    }
                    c.driven = next(8) == 0;
                }
            }
            let exprs = param_exprs(&doc);
            for name in &pool {
                for sk in sketches(&doc) {
                    assert_eq!(held_for_parameter(sk, &exprs, name), held_before(sk, &doc, name).0, "{name}");
                }
            }
        }
    }
}

/// A length that adds a bare number to a parameter (`w + 1`) keeps its size through a change of
/// the design's units, as a plain `w` and `10/2` do: the bare number is 1 mm in a millimetre
/// design and was 1 in once the design read inches, so the part grew.
#[test]
fn a_length_that_adds_a_bare_number_keeps_its_size_through_a_unit_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "8 mm"}));
    run(&mut s, "solid.box", json!({"length": "w + 2", "width": "w * 2 - 1", "height": "(w + 1) / 2"}));
    let before = volume(&mut s);
    assert!(rel(before, 10.0 * 15.0 * 4.5) < 1e-9, "{before}");
    for unit in ["in", "cm", "mm"] {
        run(&mut s, "document.units", json!({"units": unit}));
        assert!(rel(volume(&mut s), before) < 1e-9, "{unit}: {}", volume(&mut s));
        let reopened = &mut Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(rel(volume(reopened), before) < 1e-9, "{unit} reopened");
    }
    // A number that scales is not given a unit: it would make an area.
    let lengths: Vec<String> = s.doc.features.iter().flat_map(|f| f.kind.inputs().into_iter().map(|(_, e, _)| e.to_string())).collect();
    assert!(lengths.iter().any(|e| e.contains("w * 2")), "{lengths:?}");
}

/// The rewrite holds in every unit a design can be in, not only mm and in: a bare number left in
/// a call (`max(30 mm, 1)`) reads 1 m in a metre design, so such a length is left as typed. A
/// signed multiplier (`w * -2`) is a multiplier, so the number added beside it gets its unit.
#[test]
fn a_unit_change_writes_a_length_only_when_it_reads_the_same_in_every_unit() {
    let w = |name: &str| match name {
        "w" => Ok(solidcraft_doc::expr::Value::length(8.0)),
        _ => Err(solidcraft_doc::DocError::Expr(format!("unknown parameter `{name}`"))),
    };
    let rewritten = |e: &str| solidcraft_doc::expr::with_unit_on_added_numbers(e, "mm", 1.0, &w);
    assert_eq!(rewritten("w + 1 + max(30 mm, 1)"), None);
    assert_eq!(rewritten("max(w, 1) + 2"), None);
    assert_eq!(rewritten("w + 2*3"), None);
    assert_eq!(rewritten("w + 1/8*3"), None);
    assert_eq!(rewritten("w * -2 + 20").as_deref(), Some("w * -2 + 20 mm"));
    // A fraction is one number (#43694), where it is added and not where it scales.
    assert_eq!(rewritten("w + 1/8").as_deref(), Some("w + 1/8 mm"));
    assert_eq!(rewritten("1/8 + w * 1/2 - 3 / 4").as_deref(), Some("1/8 mm + w * 1/2 - 3 / 4 mm"));
    assert_eq!(rewritten("(w + 2 1/8) * 2").as_deref(), Some("(w + 2 1/8 mm) * 2"));
    assert_eq!(rewritten("w + max(30 mm, w * 2) + 1").as_deref(), Some("w + max(30 mm, w * 2) + 1 mm"));

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "8 mm"}));
    run(&mut s, "solid.box", json!({"length": "w * -2 + 20", "width": "w + 2", "height": "w + max(30 mm, w * 2) + 1"}));
    let before = volume(&mut s);
    assert!(rel(before, 4.0 * 10.0 * 39.0) < 1e-9, "{before}");
    for unit in ["m", "ft", "cm", "in", "mm"] {
        run(&mut s, "document.units", json!({"units": unit}));
        assert!(rel(volume(&mut s), before) < 1e-9, "{unit}: {}", volume(&mut s));
    }

    // From an inch design, where `w + 1/8` is 0.44 in: it was 8.125 mm after the change.
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "8 mm"}));
    run(&mut s, "solid.box", json!({"length": "w + 1/8", "width": 1, "height": 1}));
    let before = volume(&mut s);
    assert!(rel(before, 11.175 * 25.4 * 25.4) < 1e-9, "{before}");
    run(&mut s, "document.units", json!({"units": "mm"}));
    assert!(rel(volume(&mut s), before) < 1e-9, "{}", volume(&mut s));
}

/// #9015: a feature command checks a size as the rebuild reads it. In an inch design with `w`
/// at 0.2 in, `1 - w` is 0.8 in, not 1 mm less 5.08 mm.
#[test]
fn feature_commands_read_bare_numbers_beside_a_parameter_as_the_rebuild_does() {
    let boxed = || {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
        run(&mut s, "parameters.add", json!({"name": "v", "expression": "1 mm"}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 1, "corner": [0, 0, 0]}));
        s
    };
    for (command, params) in [
        // A 0.1965 in (4.99 mm) drill for an M6 thread.
        ("solid.hole", json!({"position": [50, 50, 25.4], "thread": "M6", "depth": 22, "diameter": "w - 0.0035"})),
        ("solid.vertex_chamfer", json!({"vertices": [[101.6, 101.6, 25.4]], "distance": "1 - w"})),
        ("solid.hole", json!({"position": [50, 50, 25.4], "thread": "M6", "depth": 22, "thread_depth": "1 - w"})),
        // A formula naming no parameter reads its bare numbers in inches too: 0.1965 in again.
        ("solid.hole", json!({"position": [50, 50, 25.4], "thread": "M6", "depth": 22, "diameter": "0.1965 + 0"})),
        // The size is checked as the rebuild reads it: 1 in less 1 mm, not 1 mm less 1 mm (division by zero).
        ("solid.vertex_chamfer", json!({"vertices": [[101.6, 101.6, 25.4]], "distance": "1 mm + 1 mm * 1 mm / (1 - v)"})),
    ] {
        let mut s = boxed();
        run(&mut s, command, params.clone());
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command} {params}");
    }
}

/// A part whose early base sketch has width `w` capped at 50 mm by two 25 mm construction legs,
/// followed by an extrude and four boolean holes downstream.
fn part_with_conflicting_base_sketch() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 15]], "ids": ["leg_a"], "construction": true, "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[20, 15], [40, 0]], "ids": ["leg_b"], "construction": true, "connect": false}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "leg_a.start", "b": "l1.start"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "leg_a.end", "b": "leg_b.start"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "leg_b.end", "b": "l1.end"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["leg_a"], "value": 25}));
    run(&mut s, "sketch.dimension", json!({"entities": ["leg_b"], "value": 25}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Block"}));
    for x in [6.0, 14.0, 22.0, 30.0] {
        run(&mut s, "solid.hole", json!({"position": [x, 10, 10], "diameter": 4, "depth": 10}));
    }
    s
}

/// Refusing a parameter change that makes an early self-contained sketch conflict must happen
/// before rebuilding downstream 3D features (0 recomputed, 0 restored, 0 kernel booleans).
#[test]
fn conflicting_parameter_change_refuses_before_rebuilding_downstream_3d_features() {
    let mut s = part_with_conflicting_base_sketch();
    let doc_before = s.doc.clone();
    let undo_before = s.undo.len();
    let redo_before = s.redo.len();
    let vol_before = volume(&mut s);

    // Single parameter change.
    let (res, work) = crate::kernel::profile::capture(|| s.execute("parameters.change", &json!({"name": "w", "expression": "60 mm"})));
    let e = res.unwrap_err().to_string();
    assert!(e.contains("sketch `Base`:") && e.contains("its constraints would conflict") && e.contains("the values were not changed"), "{e}");
    assert_eq!(s.doc.as_ref(), doc_before.as_ref());
    assert_eq!(s.undo.len(), undo_before);
    assert_eq!(s.redo.len(), redo_before);
    assert_eq!(s.model.last_recomputed, 0, "refused edit should recompute 0 features");
    assert_eq!(s.model.last_restored, 0, "refused edit should not disturb or restore downstream results");
    assert_eq!(work.boolean_ms, 0.0, "refused edit must run 0 downstream booleans, got {} ms", work.boolean_ms);
    assert!(rel(volume(&mut s), vol_before) < 1e-9);

    // Batch parameter change.
    let (res, work) = crate::kernel::profile::capture(|| s.execute("parameters.change", &json!({"changes": {"w": "60 mm"}})));
    let e = res.unwrap_err().to_string();
    assert!(e.contains("sketch `Base`:") && e.contains("its constraints would conflict") && e.contains("the values were not changed"), "{e}");
    assert_eq!(s.model.last_recomputed, 0);
    assert_eq!(s.model.last_restored, 0);
    assert_eq!(work.boolean_ms, 0.0);

    // Direct settle_value_edit check without execute's rollback refresh: 0 features evaluated.
    let mut direct = part_with_conflicting_base_sketch();
    let solved = direct.solved_sketches();
    direct.model.last_recomputed = 0;
    direct.doc_mut().change_param("w", "60 mm", None, None).unwrap();
    let e = direct.settle_value_edit(&solved).unwrap_err().to_string();
    assert!(e.contains("sketch `Base`:") && e.contains("its constraints would conflict"), "{e}");
    assert_eq!(direct.model.last_recomputed, 0, "settle_value_edit rebuilt {} features before refusing", direct.model.last_recomputed);
}

/// The pre-check preserves valid edits, pre-existing sketch conflicts, and sketches placed on
/// upstream faces or projecting upstream geometry.
#[test]
fn conflicting_parameter_precheck_preserves_valid_edits_preexisting_conflicts_and_projected_sketches() {
    // 1. Valid edit of the same parameter still rebuilds downstream 3D geometry normally.
    let mut s = part_with_conflicting_base_sketch();
    let vol_before = volume(&mut s);
    let r = run(&mut s, "parameters.change", json!({"name": "w", "expression": "45 mm"}));
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    assert!(s.model.last_recomputed > 0);
    assert!(rel(volume(&mut s), vol_before + 1000.0) < 1e-4, "before={vol_before} after={}", volume(&mut s));

    // 2. A sketch already in conflict before the edit does not block an unrelated parameter edit.
    let mut pre = Session::default();
    run(&mut pre, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut pre, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut pre, "sketch.create", json!({"plane": "XY", "name": "Guide"}));
    run(&mut pre, "sketch.line", json!({"points": [[10, -30], [10, 30]], "ids": ["guide"], "connect": false}));
    run(&mut pre, "sketch.constraint.horizontal_vertical", json!({"line": "guide", "mode": "vertical"}));
    run(&mut pre, "sketch.dimension", json!({"entities": ["origin", "guide.start"], "type": "horizontal", "value": "w"}));
    run(&mut pre, "sketch.finish", json!({}));
    let reach_id = run(&mut pre, "sketch.create", json!({"plane": "XY", "name": "Reach"}))["sketch"].as_u64().unwrap();
    let projected = run(&mut pre, "sketch.project", json!({"refs": [{"sketch": "Guide", "curve": "guide"}]}))["links"][0]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    let line = run(&mut pre, "sketch.line", json!({"points": [[0, 0], [10, -6.6332495807108]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut pre, "sketch.dimension", json!({"entities": [line], "value": 12}));
    run(&mut pre, "sketch.constraint.coincident", json!({"a": format!("{line}.end"), "b": projected}));
    run(&mut pre, "sketch.finish", json!({}));
    run(&mut pre, "solid.box", json!({"length": 10, "width": 10, "height": "h"}));
    // Put `Reach` into conflict via upstream `Guide` movement (applies with warning).
    run(&mut pre, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    assert!(!pre.model.state().sketch(reach_id).unwrap().report.ok());
    // Editing `h` succeeds even though `Reach` is already in conflict.
    let vol_pre = volume(&mut pre);
    run(&mut pre, "parameters.change", json!({"name": "h", "expression": "15 mm"}));
    assert!(rel(volume(&mut pre), vol_pre * 1.5) < 1e-6);

    // 3. A sketch on an upstream face with a projected curve still refuses its own conflict.
    let mut face = Session::default();
    run(&mut face, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
    run(&mut face, "parameters.add", json!({"name": "slot", "expression": "16 mm"}));
    run(&mut face, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut face, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut face, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut face, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut face, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    run(&mut face, "sketch.finish", json!({}));
    run(&mut face, "solid.extrude", json!({"distance": 10, "body_name": "Block"}));
    let top_id = run(&mut face, "sketch.create", json!({"plane": {"face": [20, 10, 10]}, "name": "Top"}))["sketch"].as_u64().unwrap();
    let has_projected_links =
        matches!(face.doc.feature(top_id).map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::Sketch { sketch, .. }) if !sketch.links.is_empty());
    assert!(has_projected_links, "sketch `Top` on extruded face must auto-project upstream face edges");
    run(&mut face, "sketch.line", json!({"points": [[4, 4], [20, 4]], "ids": ["span"], "connect": false}));
    run(&mut face, "sketch.line", json!({"points": [[4, 4], [12, 10]], "ids": ["a"], "construction": true, "connect": false}));
    run(&mut face, "sketch.line", json!({"points": [[12, 10], [20, 4]], "ids": ["b"], "construction": true, "connect": false}));
    run(&mut face, "sketch.constraint.coincident", json!({"a": "a.start", "b": "span.start"}));
    run(&mut face, "sketch.constraint.coincident", json!({"a": "a.end", "b": "b.start"}));
    run(&mut face, "sketch.constraint.coincident", json!({"a": "b.end", "b": "span.end"}));
    run(&mut face, "sketch.dimension", json!({"entities": ["span"], "value": "slot"}));
    run(&mut face, "sketch.dimension", json!({"entities": ["a"], "value": 10}));
    run(&mut face, "sketch.dimension", json!({"entities": ["b"], "value": 10}));
    run(&mut face, "sketch.finish", json!({}));
    run(&mut face, "parameters.change", json!({"name": "w", "expression": "46 mm"}));
    let e = err(&mut face, "parameters.change", json!({"name": "slot", "expression": "30 mm"}));
    assert!(e.contains("sketch `Top`:") && e.contains("its constraints would conflict") && e.contains("the values were not changed"), "{e}");
}

/// #gel-paramconflict A/B benchmark (`--release --ignored --nocapture`):
/// 1. Refused conflicting edit (`w = 60 mm`) with 30 and 100 downstream 3D features (holes, fillets, pattern).
/// 2. Accepted edit (`w = 45 mm`) on those same 30/100-feature parts, plus a 20-sketch part where
///    all 20 self-contained sketches depend on `w`.
#[test]
#[ignore = "bench: refused vs accepted parameter edits with 30/100 features and 20 sketches"]
fn bench_param_conflict_precheck() {
    let build_part = |hole_cols: usize, hole_rows: usize| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 80]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 80}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 15]], "ids": ["leg_a"], "construction": true, "connect": false}));
        run(&mut s, "sketch.line", json!({"points": [[20, 15], [40, 0]], "ids": ["leg_b"], "construction": true, "connect": false}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "leg_a.start", "b": "l1.start"}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "leg_a.end", "b": "leg_b.start"}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "leg_b.end", "b": "l1.end"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["leg_a"], "value": 25}));
        run(&mut s, "sketch.dimension", json!({"entities": ["leg_b"], "value": 25}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Block"}));
        run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 0.5, "body": "Block"}));
        for r in 0..hole_rows {
            for c in 0..hole_cols {
                let x = 4.0 + (c as f64) * (32.0 / (hole_cols.max(2) - 1) as f64);
                let y = 6.0 + (r as f64) * (66.0 / (hole_rows.max(2) - 1) as f64);
                run(&mut s, "solid.hole", json!({"position": [x, y, 10], "diameter": 1.0, "depth": 10}));
            }
        }
        // Extra boss + rectangular pattern so holes, fillets, and pattern are all represented.
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 4, "corner": [2, 74, 10], "operation": "new_body", "body_name": "Boss"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Boss"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 6, "dir2": [0, 1, 0], "count2": 1, "spacing2": 1}),
        );
        s
    };

    let build_20_sketches = || {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
        for k in 0..20 {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": format!("S{k:02}")}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
            run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "solid.box", json!({"length": "w", "width": 10, "height": 10}));
        s
    };

    let measure_edit = |label: &str, mut s: Session, expr: &str, expect_ok: bool| {
        let features = s.doc.features.len();
        s.model.last_recomputed = 0;
        let evals_before = s.evaluation_count();
        let t0 = std::time::Instant::now();
        let res = s.execute("parameters.change", &json!({"name": "w", "expression": expr}));
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(res.is_ok(), expect_ok, "{label}: {res:?}");
        let recomputed = s.model.last_recomputed;
        let evals = s.evaluation_count() - evals_before;
        println!("PARAMCONFLICT_BENCH case={label} features={features} ok={expect_ok} recomputed={recomputed} evals={evals} ms={ms:.2}");
    };

    let p30_ref = build_part(5, 5);
    assert!(p30_ref.doc.features.len() >= 30, "expected >= 30 features, got {}", p30_ref.doc.features.len());
    measure_edit("refused_30", p30_ref, "60 mm", false);
    measure_edit("accepted_30", build_part(5, 5), "45 mm", true);

    let p100_ref = build_part(8, 12);
    assert!(p100_ref.doc.features.len() >= 100, "expected >= 100 features, got {}", p100_ref.doc.features.len());
    measure_edit("refused_100", p100_ref, "60 mm", false);
    measure_edit("accepted_100", build_part(8, 12), "45 mm", true);

    let p20sk = build_20_sketches();
    measure_edit("accepted_20sketches", p20sk, "45 mm", true);
}

#[test]
fn parameter_group_paths_drive_geometry_and_survive_history() {
    let mut s = Session::default();
    let root = run(&mut s, "parameters.group.create", json!({"name":"servo","namespace":true}))["group"]["id"].clone();
    let mount = run(&mut s, "parameters.group.create", json!({"name":"mounting","parent":root}))["group"]["id"].clone();
    run(&mut s, "parameters.add", json!({"name":"servo.width", "expression":"25 mm","favorite":true}));
    assert_eq!(s.doc.user_parameter_groups.membership("servo.width"), root.as_u64());
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.param("servo.width").is_none());
    assert_eq!(s.doc.user_parameter_groups.membership("servo.width"), None);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.user_parameter_groups.membership("servo.width"), root.as_u64());
    run(&mut s, "parameters.add", json!({"name":"servo.clearance","expression":"1 mm"}));
    let formula = "servo.width + 2 * servo.clearance";
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,27]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a":"p1","b":"origin"}));
    run(&mut s, "sketch.dimension", json!({"entities":["l1"],"value":40}));
    run(&mut s, "sketch.dimension", json!({"entities":["l2"],"value":formula}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 * servo.clearance","body_name":"Gauge"}));
    let span = |s: &mut Session| volume(s) / (40.0 * 10.0);
    assert!((span(&mut s) - 27.).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name":"servo.width","expression":"30 mm"}));
    assert!((span(&mut s) - 32.).abs() < 1e-6);
    s.evaluations = 0;
    run(&mut s, "parameters.group.rename", json!({"group":mount,"name":"empty","parent":null}));
    assert_eq!(s.evaluations, 0);
    run(&mut s, "config.configure", json!({"params":["servo.width"]}));
    run(&mut s, "config.row", json!({"name":"small","values":{"servo.width":"25 mm"}}));
    s.evaluations = 0;
    run(&mut s, "parameters.group.rename", json!({"group":root,"name":"motor","parent":mount}));
    assert!(s.evaluations > 0, "renaming a populated namespace triggers a normal rebuild");
    assert!(s.doc.favorites.contains("empty.motor.width"));
    assert!((span(&mut s) - 32.).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.param("servo.width").is_some());
    run(&mut s, "edit.redo", json!({}));
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let mut s = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    assert!((span(&mut s) - 32.).abs() < 1e-6);
    run(&mut s, "config.activate", json!({"row":"small"}));
    assert!((span(&mut s) - 27.).abs() < 1e-6);
    err(&mut s, "parameters.delete", json!({"name":"empty.motor.width"}));
    err(&mut s, "parameters.group.delete", json!({"group":root}));
}

#[test]
fn parameter_group_conversion_and_interchange_are_explicit() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"servo_width","expression":"25 mm"}));
    run(&mut s, "parameters.add", json!({"name":"twice","expression":"2 * servo_width"}));
    run(&mut s, "parameters.group.create", json!({"name":"servo","namespace":true}));
    assert_eq!(expr_of(&mut s, "twice"), "2 * servo_width");
    run(&mut s, "parameters.rename", json!({"name":"servo_width","new_name":"servo.width"}));
    assert_eq!(expr_of(&mut s, "twice"), "2 * servo.width");
    for format in ["csv", "json"] {
        let text = run(&mut s, "parameters.export", json!({"format":format}))["text"].clone();
        let mut other = Session::default();
        err(&mut other, "parameters.import", json!({"text":text}));
        assert!(other.doc.params.is_empty());
        run(&mut other, "parameters.group.create", json!({"name":"servo","namespace":true}));
        run(&mut other, "parameters.import", json!({"text":text}));
        assert_eq!(expr_of(&mut other, "twice"), "2 * servo.width");
    }
    let before = s.doc.clone();
    err(&mut s, "parameters.change", json!({"name":"servo.width","expression":"twice"}));
    err(&mut s, "parameters.add", json!({"name":"servo.bad","expression":"unknown.path"}));
    assert_eq!(s.doc, before);
}

#[test]
fn parameter_groups_keep_values_and_geometry_through_history() {
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "len / 2"}));
    run(&mut s, "parameters.add", json!({"name": "label", "unit": "text", "expression": "'W-' + number(width, 0)"}));
    let before = run(&mut s, "parameters.list", json!({}));
    let expected_volume = volume(&mut s);
    s.evaluations = 0;
    let servo = run(&mut s, "parameters.group.create", json!({"name": "Servo"}))["group"]["id"].clone();
    let pcb = run(&mut s, "parameters.group.create", json!({"name": "PCB"}))["group"]["id"].clone();
    for (name, group) in [("len", &servo), ("width", &pcb), ("label", &pcb)] {
        run(&mut s, "parameters.group.assign", json!({"name": name, "group": group}));
    }
    let grouped = run(&mut s, "parameters.list", json!({"include_user_groups": true}));
    assert_eq!(grouped["user_groups"].as_array().unwrap().len(), 2);
    assert_eq!(row(&grouped, "label")["user_group"], pcb);
    assert_eq!(row(&grouped, "len")["user_group"], servo);
    assert_eq!(run(&mut s, "parameters.list", json!({})), before);

    let no_change = s.doc.as_ref().clone();
    for input in [json!({"name": "label"}), json!({"name": "label", "group": u64::MAX}), json!({"name": "no_such_parameter", "group": pcb})] {
        err(&mut s, "parameters.group.assign", input);
        assert_eq!(*s.doc, no_change);
    }
    run(&mut s, "parameters.group.rename", json!({"group": pcb, "name": "Board"}));
    let removed = run(&mut s, "parameters.group.delete", json!({"group": pcb}));
    assert_eq!(removed["unassigned"], 2);
    assert!(s.doc.text_param("label").is_some());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.user_parameter_groups.membership("label"), pcb.as_u64());
    run(&mut s, "parameters.group.assign", json!({"name": "label", "group": pcb}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.user_parameter_groups.membership("label"), None);
    assert_eq!(s.evaluations, 0);
    assert!(rel(volume(&mut s), expected_volume) < 1e-9);
}

#[test]
fn parameter_groups_survive_reopening_and_follow_parameter_lifecycle() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "20 mm"}));
    run(&mut s, "parameters.add", json!({"name": "tag", "unit": "text", "expression": "servo"}));
    let group = run(&mut s, "parameters.group.create", json!({"name": "Mount"}))["group"]["id"].clone();
    run(&mut s, "parameters.group.create", json!({"name": "Empty"}));
    for name in ["width", "tag"] {
        run(&mut s, "parameters.group.assign", json!({"name": name, "group": group}));
    }
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let reopened = solidcraft_io::read_design(&bytes).unwrap();
    assert_eq!(reopened.user_parameter_groups, s.doc.user_parameter_groups);
    assert_eq!(reopened.user_parameter_groups.groups()[1].name, "Empty");
    let json = s.doc.to_json_checked().unwrap();
    assert_eq!(solidcraft_doc::Document::from_json(&json).unwrap().user_parameter_groups, s.doc.user_parameter_groups);

    run(&mut s, "parameters.change", json!({"name": "width", "new_name": "span"}));
    run(&mut s, "parameters.rename", json!({"name": "tag", "new_name": "label"}));
    for name in ["span", "label"] {
        assert_eq!(s.doc.user_parameter_groups.membership(name), group.as_u64());
    }
    run(&mut s, "parameters.change", json!({"delete": "span"}));
    run(&mut s, "parameters.delete", json!({"name": "label"}));
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "10 mm"}));
    for name in ["span", "label", "width", "tag"] {
        assert_eq!(s.doc.user_parameter_groups.membership(name), None);
    }
}

#[test]
fn namespace_dimensions_define_qualified_users_and_reserve_roots_for_driven_names() {
    let mut s = Session::default();
    let group = run(&mut s, "parameters.group.create", json!({"name":"servo","namespace":true}))["group"]["id"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let error = err(&mut s, "sketch.dimension", json!({"entities":["p1","p3"],"driven":true,"name":"servo"}));
    assert!(error.contains("namespace"), "{error}");
    run(&mut s, "sketch.dimension", json!({"entities":["l1"],"value":"servo.width = 40 mm"}));
    assert_eq!(s.doc.user_parameter_groups.membership("servo.width"), Some(group));
    let opened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(opened.user_parameter_groups.membership("servo.width"), Some(group));
}

/// `parameters.list {name}` lists the parameters whose name contains the text, ignoring case, on
/// top of `filter`. A `filter` it doesn't know is refused, naming the values it takes and `name`:
/// before, `filter: "tip"` listed every parameter (S-43: 294 of them, 108 KB, for one name).
#[test]
fn list_finds_parameters_by_name_and_refuses_an_unknown_filter() {
    let mut s = Session::default();
    for (name, expression) in [("tip_len", "30 mm"), ("Tip_d", "4 mm"), ("wall", "2 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": expression}));
    }
    let names = |l: &Value| -> Vec<String> {
        let mut n: Vec<String> = l["parameters"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect();
        n.sort();
        n
    };
    let tip = run(&mut s, "parameters.list", json!({"name": "TIP"}));
    assert_eq!(names(&tip), ["Tip_d", "tip_len"], "{tip}");
    assert_eq!(tip["count"], 2, "{tip}");
    let user_tip = run(&mut s, "parameters.list", json!({"filter": "user", "name": "len"}));
    assert_eq!(names(&user_tip), ["tip_len"], "{user_tip}");
    let all = run(&mut s, "parameters.list", json!({}));
    assert!(all["count"].as_u64().unwrap() >= 3, "{all}");
    assert_eq!(run(&mut s, "parameters.list", json!({"name": ""}))["count"], all["count"]);
    assert_eq!(run(&mut s, "parameters.list", json!({"filter": ""}))["count"], all["count"]);
    assert_eq!(run(&mut s, "parameters.list", json!({"name": "nothing like it"}))["count"], 0);
    // A capital sigma at the end of the text finds the one inside a name.
    run(&mut s, "parameters.add", json!({"name": "ΟΔΟΣΑ", "expression": "1 mm"}));
    let greek = run(&mut s, "parameters.list", json!({"name": "ΟΔΟΣ"}));
    assert_eq!(names(&greek), ["ΟΔΟΣΑ"], "{greek}");

    let e = err(&mut s, "parameters.list", json!({"filter": "tip"}));
    assert!(e.contains("unknown `filter` `tip`") && e.contains("favorites") && e.contains("`name`"), "{e}");
    // Every value the filter takes, in any case and with a space beside it, still lists.
    for filter in ["all", "ALL ", "USER", " user", "sketch", "driven", "feature", "model", "favorites", "Favourites", "favorite"] {
        run(&mut s, "parameters.list", json!({"filter": filter}));
    }
    // `favorites: true` doesn't read `filter`, as before.
    run(&mut s, "parameters.list", json!({"favorites": true, "filter": "tip"}));
}

/// The JSON path of every negative zero in `v`.
fn negative_zeros(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Number(n) => {
            if n.as_f64().is_some_and(|f| f == 0.0 && f.is_sign_negative()) {
                out.push(at.to_string());
            }
        }
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| negative_zeros(x, &format!("{at}[{i}]"), out)),
        Value::Object(m) => m.iter().for_each(|(k, x)| negative_zeros(x, &format!("{at}.{k}"), out)),
        _ => {}
    }
}

/// A value that works out to negative zero (`-0`, `0 * -3`, the negative of a zero parameter) is reported as 0, not
/// `-0.0`, by the commands that report parameters and expressions, and in the exported table. Other values read as before.
#[test]
fn a_value_that_works_out_to_negative_zero_is_reported_as_zero() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "0 mm"}));
    let mut found = Vec::new();
    for expression in ["-0", "-0 mm", "0 * -3", "-(5 mm - 5 mm)", "-gap"] {
        let reply = run(&mut s, "expr.evaluate", json!({"expression": expression}));
        assert_eq!((reply["ok"].as_bool(), reply["value"].as_f64()), (Some(true), Some(0.0)), "{expression}: {reply}");
        negative_zeros(&reply, expression, &mut found);
    }
    negative_zeros(&run(&mut s, "expr.evaluate", json!({"expression": "-0 deg", "kind": "angle"})), "-0 deg", &mut found);
    negative_zeros(&run(&mut s, "parameters.add", json!({"name": "back", "expression": "-gap"})), "parameters.add", &mut found);
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "-0 deg"}));
    negative_zeros(&run(&mut s, "parameters.list", json!({})), "parameters.list", &mut found);
    assert!(found.is_empty(), "negative zero in: {found:?}");
    let exported = run(&mut s, "parameters.export", json!({}));
    let text = exported["text"].as_str().unwrap_or_default();
    assert!(text.lines().any(|l| l.starts_with("back,") && l.ends_with(",0,,false")), "{text}");
    assert!(text.lines().any(|l| l.starts_with("turn,") && l.ends_with(",0,,false")), "{text}");
    // Nothing else changes: a value that is not zero reads as it did, and the zero still adds up.
    assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "-gap + 5 mm"}))["value"], json!(5.0));
    assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "-0.1 - 0.2"}))["value"], json!(-0.3));
}

/// A turned part's profile in the XY plane: a wall of radius 12.5 up from the axis, a top line of
/// length 100, a 0.5 chamfer at its end and an end face of length 12 down to the axis. Returns the
/// session, the sketch feature, the references of the profile's five corners and the name of the
/// end face's parameter.
fn chamfered_profile() -> (Session, u64, Vec<String>, String) {
    let (r, c, l) = (12.5, 0.5, 100.0);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    let drawn = run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, r], [l, r], [l + c, r - c], [l + c, 0]], "closed": true}));
    // The lines, in the order drawn: wall, top, chamfer, end face, bottom.
    let lines: Vec<String> = drawn["created"]["curves"].as_array().into_iter().flatten().filter_map(|id| id.as_str().map(str::to_string)).collect();
    assert_eq!(lines.len(), 5, "{drawn}");
    let mut corners = vec![format!("{}.start", lines[0])];
    corners.extend(lines.iter().take(4).map(|line| format!("{line}.end")));
    run(&mut s, "sketch.constraint.coincident", json!({"a": corners[0].as_str(), "b": "origin"}));
    for (line, mode) in [(0, "vertical"), (1, "horizontal"), (3, "vertical"), (4, "horizontal")] {
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": lines[line].as_str(), "mode": mode}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": [lines[0].as_str()], "value": r}));
    run(&mut s, "sketch.dimension", json!({"entities": [lines[1].as_str()], "value": l}));
    run(&mut s, "sketch.dimension", json!({"entities": [lines[2].as_str()], "value": c * 2f64.sqrt()}));
    let face = run(&mut s, "sketch.dimension", json!({"entities": [lines[3].as_str()], "value": r - c}));
    let face = face["param"].as_str().expect("the end face's dimension").to_string();
    run(&mut s, "sketch.finish", json!({}));
    let feature = s.doc.find_feature("Profile").expect("Profile").id;
    (s, feature, corners, face)
}

/// The profile's corners as the evaluated sketch has them now.
fn profile_points(s: &Session, feature: u64, corners: &[String]) -> Vec<[f64; 2]> {
    let state = s.model.state();
    let Some(solved) = state.sketch(feature) else { return Vec::new() };
    let sk = &solved.sketch;
    corners.iter().filter_map(|c| sk.resolve_point(c).and_then(|p| sk.point(p))).map(|p| [p.x, p.y]).collect()
}

/// A turned part's profile with a bevel of size `c` at the end of its top line, whose length `L` and
/// height `r` are user parameters, extruded 5 mm. Changing both in one go keeps the bevel on its
/// side, in either order of the names, and so does typing the old values back one by one. The
/// volumes are those of the rectangle `L + c` by `r` less the bevel's triangle, 5 mm thick.
#[test]
fn two_values_changed_together_keep_a_bevel_on_its_side_there_and_back() {
    let c = 1.683;
    let expected = |l: f64, r: f64| 5.0 * ((l + c) * r - c * c / 2.0);
    for ((l0, r0), (l1, r1)) in [((20.902, 9.677), (45.984, 14.515)), ((45.984, 14.515), (20.902, 9.677))] {
        let mut s = Session::default();
        for (name, value) in [("r", r0), ("L", l0), ("c", c)] {
            run(&mut s, "parameters.add", json!({"name": name, "expression": format!("{value} mm")}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        let corners = [[0.0, 0.0], [0.0, r0], [l0, r0], [l0 + c, r0 - c], [l0 + c, 0.0]];
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true, "infer": false}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
        for (line, mode) in [("l1", "vertical"), ("l2", "horizontal"), ("l4", "vertical"), ("l5", "horizontal")] {
            run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": mode}));
        }
        for (line, value) in [("l1", "r"), ("l2", "L"), ("l3", "c*sqrt(2)"), ("l4", "r-c")] {
            run(&mut s, "sketch.dimension", json!({"entities": [line], "value": value}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": 5, "operation": "new", "body_name": "Q"}));
        let mm = |v: f64| format!("{v} mm");
        let is = |s: &mut Session, l: f64, r: f64, when: &str| {
            let (now, want) = (volume(s), expected(l, r));
            assert!((now - want).abs() < 1e-6 * want, "L {l0} r {r0} to L {l1} r {r1}, {when}: {now}, not {want}");
        };
        is(&mut s, l0, r0, "as drawn");
        let both = run(&mut s, "parameters.change", json!({"changes": {"L": mm(l1), "r": mm(r1)}}));
        is(&mut s, l1, r1, "both changed");
        assert!(both.get("sketch_notes").is_none(), "no corner turned: {both}");
        run(&mut s, "parameters.change", json!({"name": "L", "expression": mm(l0)}));
        run(&mut s, "parameters.change", json!({"name": "r", "expression": mm(r0)}));
        is(&mut s, l0, r0, "typed back");
    }
}

/// An end face made longer than the wall's top turns the chamfer's corner over on purpose (the
/// bevel becomes a bump): the solve keeps the only solution there is, and says so in `sketch_notes`,
/// naming the sketch, the dimension and where, and asking to check it, without warning on the
/// sketch feature or saying it is wrong. (The face's first point cannot be held there: the wall
/// and the axis place the other end.)
#[test]
fn a_corner_a_value_turns_over_on_purpose_is_told_neutrally() {
    let (mut s, feature, corners, face) = chamfered_profile();
    let reply = run(&mut s, "parameters.change", json!({"name": face.as_str(), "expression": "13 mm"}));
    let warning = s.model.result(feature).and_then(|r| r.warning.clone());
    assert_eq!(warning, None, "a turned corner is no sketch warning: {reply}");
    assert!(reply.get("warnings").is_none(), "{reply}");
    let notes: Vec<String> = reply["sketch_notes"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_string)).collect();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("Profile") && n.contains("turned") && n.contains(&format!("`{face}`")) && n.contains("check that this is intended")),
        "{reply}"
    );
    assert!(!notes.iter().any(|n| n.contains("allow both sides")), "{notes:?}");
    // The chamfer's end is above the top line now, as the new value gives it.
    let points = profile_points(&s, feature, &corners);
    assert!(points.get(3).is_some_and(|p| (p[1] - 13.0).abs() < 1e-6), "{points:?}");
}

/// When a sketch also rebuilds a text whose expression gives it different words in the same
/// evaluation that turns a corner of two lines over, `parameters.change` pairs the stored sketch
/// with the rebuilt text entities so `sketch_notes` still names the sketch, dimension and corner,
/// without warning on the sketch feature.
#[test]
fn a_turned_corner_is_still_told_when_a_text_rebuilds_in_the_same_change() {
    let (r, l, c) = (12.5, 100.0, 0.5);
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "face_len", "expression": format!("{} mm", r - c)}));
    run(&mut s, "parameters.add", json!({"name": "Label", "expression": "I", "unit": "text"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    let drawn = run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, r], [l, r], [l + c, r - c], [l + c, 0]], "closed": true}));
    let lines: Vec<String> = drawn["created"]["curves"].as_array().into_iter().flatten().filter_map(|id| id.as_str().map(str::to_string)).collect();
    assert_eq!(lines.len(), 5, "{drawn}");
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", lines[0]), "b": "origin"}));
    for (line, mode) in [(0, "vertical"), (1, "horizontal"), (3, "vertical"), (4, "horizontal")] {
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": lines[line].as_str(), "mode": mode}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": [lines[0].as_str()], "value": r}));
    run(&mut s, "sketch.dimension", json!({"entities": [lines[1].as_str()], "value": l}));
    run(&mut s, "sketch.dimension", json!({"entities": [lines[2].as_str()], "value": c * 2f64.sqrt()}));
    let face = run(&mut s, "sketch.dimension", json!({"entities": [lines[3].as_str()], "value": "face_len"}));
    let face_param = face["param"].as_str().expect("the end face's dimension parameter").to_string();
    run(&mut s, "sketch.text", json!({"text_expression": "Label", "at": [20, 20], "height": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let feature = s.doc.find_feature("Profile").expect("Profile").id;
    let reply = run(&mut s, "parameters.change", json!({"changes": {"Label": "WWM", "face_len": "13 mm"}}));
    assert_eq!(s.model.result(feature).and_then(|res| res.warning.as_deref()), None, "a turned corner is no sketch warning: {reply}");
    let notes = reply["sketch_notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().filter_map(|n| n.as_str()).any(|n| n.contains("Profile")
            && n.contains("turned")
            && n.contains(&format!("`{face_param}`"))
            && n.contains("check that this is intended")),
        "reply {reply}"
    );
}

/// The notched block from #29849: a 40 × 30 block with a 20 × 20 notch whose wall `l4` is driven
/// by user parameter `D` (20 mm), extruded 10 mm with every profile.
fn notched_block_for_notes() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [20, 30], [20, 10], [0, 10]], "closed": true, "infer": true}));
    for (line, value) in [("l1", "40 mm"), ("l2", "30 mm"), ("l3", "20 mm"), ("l4", "D")] {
        run(&mut s, "sketch.dimension", json!({"entities": [line], "value": value}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    let profile = s.doc.find_feature("Profile").expect("Profile").id;
    (s, profile)
}

/// Setting `D` on the notched block (#29849) from 35 mm back to 20 mm repairs the outline:
/// `warnings` lists only `Block` ending its self-crossing warning (`null`) with no turned-corner
/// warning on `Profile`, while `sketch_notes` reports the 2 corners of `Profile` that turned back.
#[test]
fn notched_block_d_from_35_to_20_tells_turned_corners_only_in_sketch_notes() {
    for many in [false, true] {
        let (mut s, profile) = notched_block_for_notes();
        let change = |s: &mut Session, expr: &str| {
            let p = if many { json!({"changes": {"D": expr}}) } else { json!({"name": "D", "expression": expr}) };
            run(s, "parameters.change", p)
        };
        let to_35 = change(&mut s, "35 mm");
        assert_eq!(s.model.result(profile).and_then(|r| r.warning.as_deref()), None, "{to_35}");
        assert!(to_35["sketch_notes"].as_array().is_some_and(|n| n.len() == 1), "{to_35}");

        let back = change(&mut s, "20 mm");
        assert_eq!(s.model.result(profile).and_then(|r| r.warning.as_deref()), None, "{back}");
        let warnings = back["warnings"].as_array().cloned().unwrap_or_default();
        assert_eq!(warnings, vec![json!({"feature": "Block", "warning": null})], "{back}");
        let notes = back["sketch_notes"].as_array().cloned().unwrap_or_default();
        assert_eq!(notes.len(), 1, "{back}");
        let note = notes[0].as_str().unwrap_or_default();
        assert!(note.contains("`Profile`") && note.contains("turned 2 corner(s)") && note.contains("check that this is intended"), "{back}");
    }
}

/// A run of edits left to its last step: the height of a box, which the notched block's wall reads,
/// goes from 20 to 35 mm and turns the block's corners, and a `parameters.change` of another
/// parameter evaluates it. Its reply has the note, once, whether it renames, comments or changes a
/// value, and where a driven dimension has the run evaluated before the change is made.
#[test]
fn the_change_that_evaluates_a_run_tells_the_corners_the_run_turned() {
    let last = [json!({"name": "Other", "new_name": "Else"}), json!({"name": "Other", "comment": "c"}), json!({"changes": {"Other": "6 mm"}})];
    for driven in [false, true] {
        for p in &last {
            let (mut s, _) = notched_block_for_notes();
            run(&mut s, "parameters.add", json!({"name": "Other", "expression": "5 mm"}));
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 20, "corner": [100, 0, 0], "operation": "new_body", "body_name": "Gauge"}),
            );
            let gauge = s.doc.features.last().expect("the box").id;
            let height = s.doc.feature(gauge).and_then(|f| f.param_names.last().cloned()).expect("the height's name");
            run(&mut s, "parameters.change", json!({"name": "D", "expression": height}));
            if driven {
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Measured"}));
                run(&mut s, "sketch.line", json!({"points": [[0, 50], [10, 50]], "ids": ["measured"], "connect": false}));
                run(&mut s, "sketch.dimension", json!({"entities": ["measured"], "driven": true, "name": "gauge"}));
                run(&mut s, "sketch.finish", json!({}));
            }
            s.set_defer_edit_refreshes(true);
            let left = run(&mut s, "timeline.edit", json!({"feature": gauge, "set": {"height": "35"}}));
            assert_eq!(left["recomputed"], 0, "left for the change: {left}");
            s.set_defer_edit_refreshes(false);
            let told = run(&mut s, "parameters.change", p.clone());
            let notes = told["sketch_notes"].as_array().cloned().unwrap_or_default();
            assert!(notes.len() == 1 && notes[0].as_str().is_some_and(|n| n.contains("`Profile`")), "driven {driven}, {p}: {told}");
            let after = run(&mut s, "parameters.change", json!({"name": "D", "comment": "the wall"}));
            assert!(after.get("sketch_notes").is_none(), "driven {driven}, {p}: told once: {after}");
        }
    }
}

/// Setting `D` on the notched block (#29849) from 35 mm to 40 mm turns no corner and changes no
/// warning: neither `warnings` nor `sketch_notes` reports anything.
#[test]
fn notched_block_d_from_35_to_40_leaves_warnings_and_sketch_notes_empty() {
    for many in [false, true] {
        let (mut s, profile) = notched_block_for_notes();
        let change = |s: &mut Session, expr: &str| {
            let p = if many { json!({"changes": {"D": expr}}) } else { json!({"name": "D", "expression": expr}) };
            run(s, "parameters.change", p)
        };
        change(&mut s, "35 mm");
        let to_40 = change(&mut s, "40 mm");
        assert_eq!(s.model.result(profile).and_then(|r| r.warning.as_deref()), None, "{to_40}");
        assert!(to_40.get("warnings").is_none(), "{to_40}");
        assert!(to_40.get("sketch_notes").is_none(), "{to_40}");
    }
}

/// #23248: a 10 x `E` rectangle with its two top corners rounded r 1. `E` from 3 to 2 would turn
/// the rounds' corners over, and from 2 to 2.2 the sketch conflicts. Either change, one value or
/// in `changes`, is refused with the values as they were, so the solid still matches `E`: the
/// parameter is never left at the new value beside the old solid.
#[test]
fn a_change_its_sketch_cannot_take_keeps_the_values_and_the_solid() {
    for (from, to, many) in [("3 mm", "2 mm", false), ("3 mm", "2 mm", true), ("2 mm", "2.2 mm", false), ("2 mm", "2.2 mm", true)] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "E", "expression": from, "unit": "mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, "E"]}));
        run(&mut s, "sketch.fillet", json!({"points": ["p2", "p3"], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate", "body_name": "Plate"}));
        let built = volume(&mut s);
        let change = if many { json!({"changes": {"E": to}}) } else { json!({"name": "E", "expression": to}) };
        let e = err(&mut s, "parameters.change", change);
        assert!(e.contains("the values were not changed"), "{from} -> {to}: {e}");
        let list = run(&mut s, "parameters.list", json!({}));
        assert_eq!(row(&list, "E")["expression"], from, "{from} -> {to}: {list}");
        assert!(rel(volume(&mut s), built) < 1e-9, "{from} -> {to}");
    }
}

/// #23248: a value the sketch cannot even take, a corner placed by `E` out of range, is refused
/// with that reason, single and batch: the parameter keeps its value and the solid stands, rather
/// than the check that could not run letting the edit through.
#[test]
fn a_change_its_sketch_cannot_apply_keeps_the_values_and_the_solid() {
    for many in [false, true] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "E", "expression": "3 mm", "unit": "mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, "E"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate", "body_name": "Plate"}));
        let built = volume(&mut s);
        let change = if many { json!({"changes": {"E": "2e9 mm"}}) } else { json!({"name": "E", "expression": "2e9 mm"}) };
        let e = err(&mut s, "parameters.change", change);
        assert!(e.contains("out of range") && e.contains("the values were not changed"), "batch {many}: {e}");
        let list = run(&mut s, "parameters.list", json!({}));
        assert_eq!(row(&list, "E")["expression"], "3 mm", "batch {many}: {list}");
        assert!(rel(volume(&mut s), built) < 1e-9, "batch {many}");
    }
}

/// #23248 (Discussion #34973): a batch that changes E past what its sketch can take and also an
/// independent parameter is refused whole. Neither value changes, the plate keeps its box (so
/// the depth did not change either, which the volume alone could hide) and the sketch is not failed.
#[test]
fn a_batch_with_one_change_its_sketch_cannot_take_changes_nothing() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "E", "expression": "3 mm", "unit": "mm"}));
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "5 mm", "unit": "mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, "E"]}));
    run(&mut s, "sketch.fillet", json!({"points": ["p2", "p3"], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "D", "name": "Plate", "body_name": "Plate"}));
    let bbox = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let b = &m["bodies"][0]["bbox"];
        (0..3).flat_map(|i| [b["min"][i].as_f64().unwrap_or(f64::NAN), b["max"][i].as_f64().unwrap_or(f64::NAN)]).collect::<Vec<_>>()
    };
    let before = bbox(&mut s);
    assert!((before[3] - 3.0).abs() < 1e-6 && (before[5] - 5.0).abs() < 1e-6, "{before:?}");
    let e = err(&mut s, "parameters.change", json!({"changes": {"E": "2 mm", "D": "8 mm"}}));
    assert!(e.contains("the values were not changed"), "{e}");
    let list = run(&mut s, "parameters.list", json!({}));
    assert_eq!(row(&list, "E")["expression"], "3 mm", "{list}");
    assert_eq!(row(&list, "D")["expression"], "5 mm", "{list}");
    let after = bbox(&mut s);
    assert!(before.iter().zip(&after).all(|(a, b)| (a - b).abs() < 1e-9), "{before:?} -> {after:?}");
    let d = run(&mut s, "document.inspect", json!({}));
    let sketch = d["sketches"].as_array().and_then(|k| k.iter().find(|k| k["name"] == "S")).cloned().unwrap_or_default();
    assert!(matches!(sketch["status"].as_str(), Some(status) if status != "failed"), "{d}");
}

/// #23248 with a configuration: a row that sets E where the rounds would turn over is refused by
/// the strict switch (`refuse_failures`), but the plain switch still opens it, as for any sketch
/// a row's values break (#28994), and the Default row comes back.
#[test]
fn a_configuration_row_its_sketch_cannot_take_opens_unless_refused() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "E", "expression": "3 mm", "unit": "mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, "E"]}));
    run(&mut s, "sketch.fillet", json!({"points": ["p2", "p3"], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate", "body_name": "Plate"}));
    run(&mut s, "config.configure", json!({"params": ["E"]}));
    run(&mut s, "config.row", json!({"name": "Thin", "values": {"param:E": "2 mm"}}));
    let e = err(&mut s, "config.activate", json!({"row": "Thin", "refuse_failures": true}));
    assert!(e.contains("the values were not changed"), "{e}");
    let opened = run(&mut s, "config.activate", json!({"row": "Thin"}));
    assert_eq!(opened["active"], "Thin", "{opened}");
    run(&mut s, "config.activate", json!({"row": "Default"}));
    let list = run(&mut s, "parameters.list", json!({}));
    assert_eq!(row(&list, "E")["expression"], "3 mm", "{list}");
}

/// Two equal circles, one sized by its radius and the other by its diameter (#34270 review):
/// the refusal names the diameter but does not tell the person to set it to the radius, which
/// would still conflict (the diameter needs twice it).
#[test]
fn a_diameter_held_by_a_radius_is_not_told_to_equal_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 10}));
    let (c1, c2) = ("c1", "c2");
    run(&mut s, "sketch.dimension", json!({"entities": [c1], "type": "radius", "value": 10}));
    run(&mut s, "sketch.dimension", json!({"entities": [c2], "type": "diameter", "value": 20}));
    run(&mut s, "sketch.constraint.equal", json!({"a": c1, "b": c2}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let params: Vec<String> = sk.constraints.iter().filter_map(|c| c.param.clone()).collect();
    let [r, d] = params.as_slice() else { panic!("two dimensions: {params:?}") };
    run(&mut s, "sketch.finish", json!({}));
    let e = err(&mut s, "parameters.change", json!({"name": r, "expression": "12"}));
    assert!(e.contains(&format!("`{r}` is already set by `{d}`")), "{e}: names the diameter");
    assert!(!e.contains("to keep them equal"), "{e}: a diameter is not kept equal to a radius");
}

fn occ_of(s: &Session, component: &str) -> u64 {
    let c = s.doc.find_component(component).unwrap_or(0);
    s.doc.occurrence_of(c).map(|o| o.id).unwrap_or(0)
}

/// A grounded 100 mm plate with a 20 mm block above it, held by one distance mate, `G` apart.
fn plate_and_block(s: &mut Session, mate_offset: &str) {
    for (name, corner, size, height) in [("Plate", [0, 0, 0], 100, 10), ("Block", [30, 40, 50], 20, 20)] {
        run(s, "component.create", json!({"name": name}));
        run(s, "solid.box", json!({"length": size, "width": size, "height": height, "corner": corner}));
        run(s, "component.activate", json!({"component": "root"}));
    }
    let plate = occ_of(s, "Plate");
    run(s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    run(s, "parameters.add", json!({"name": "G", "expression": mate_offset}));
    let made = run(
        s,
        "assembly.constraint.create",
        json!({"type": "distance", "offset": "G", "a": {"occurrence": "Plate", "face": [5, 5, 10]}, "b": {"occurrence": "Block", "face": [31, 41, 50]}, "name": "D1"}),
    );
    assert_eq!(made["conflicts"], json!([]), "{made}");
}

/// A second distance mate on the same faces, `offset` apart, with the block's face given where
/// the first mate put it.
fn second_mate(s: &mut Session, offset: &str) {
    let at = solidcraft_doc::joints::occurrence_world(&s.doc, occ_of(s, "Block"))[3];
    let made = run(
        s,
        "assembly.constraint.create",
        json!({
            "type": "distance", "offset": offset, "name": "D2",
            "a": {"occurrence": "Plate", "face": [5, 5, 10]},
            "b": {"occurrence": "Block", "face": [31.0 + at[0], 41.0 + at[1], 50.0 + at[2]]},
        }),
    );
    assert_eq!(made["conflicts"], json!([]), "{made}");
}

#[test]
fn a_parameter_change_that_leaves_a_mate_in_conflict_says_which_and_by_how_much() {
    let mut s = Session::default();
    plate_and_block(&mut s, "5 mm");
    second_mate(&mut s, "10 mm - G");
    // D1 wants the block 8 mm off the plate, D2 wants 2: they disagree by 6 mm.
    let changed = run(&mut s, "parameters.change", json!({"name": "G", "expression": "8 mm"}));
    let warnings = changed["mate_warnings"].as_array().unwrap_or_else(|| panic!("no mate_warnings in {changed}"));
    assert_eq!(warnings.len(), 1, "{changed}");
    let line = warnings[0].as_str().unwrap_or_default();
    for part in ["D2", "Plate", "Block", "6.0000 mm"] {
        assert!(line.contains(part), "`{part}` missing from: {line}");
    }
    // The change itself stays, as it always has.
    assert_eq!(expr_of(&mut s, "G"), "8 mm");
    // Setting it back puts the mates right, and the reply is silent again.
    let back = run(&mut s, "parameters.change", json!({"name": "G", "expression": "5 mm"}));
    assert!(back.get("mate_warnings").is_none(), "{back}");
    // The same through `changes`.
    let many = run(&mut s, "parameters.change", json!({"changes": {"G": "8 mm"}}));
    assert_eq!(many["mate_warnings"].as_array().map(Vec::len), Some(1), "{many}");
}

/// A mate that was saved failing or in conflict is no news of the first change after the design is
/// opened, whose joints nothing has solved yet (#43993); one that this change breaks is.
#[test]
fn the_first_change_after_opening_names_only_the_mates_it_breaks() {
    let mut s = Session::default();
    plate_and_block(&mut s, "5 mm");
    second_mate(&mut s, "10 mm - G");
    run(&mut s, "parameters.add", json!({"name": "other", "expression": "1 mm"}));
    let reopened = |s: &Session| Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let first_changes = [
        ("parameters.change", json!({"name": "other", "expression": "2 mm"})),
        ("parameters.change", json!({"changes": {"other": "2 mm"}})),
        ("parameters.import", json!({"text": "name,expression\nother,2 mm\n"})),
    ];
    let broke = run(&mut reopened(&s), "parameters.change", json!({"name": "G", "expression": "8 mm"}));
    assert_eq!(broke["mate_warnings"].as_array().map(Vec::len), Some(1), "{broke}");
    let mut in_conflict = reopened(&s);
    run(&mut in_conflict, "parameters.change", json!({"name": "G", "expression": "8 mm"}));
    assert!(!in_conflict.joint_issues().conflicts.is_empty());
    let mut failing = reopened(&s);
    let plate = failing.doc.features[0].id;
    run(&mut failing, "timeline.suppress", json!({"feature": plate, "suppressed": true}));
    assert!(!failing.joint_issues().errors.is_empty());
    for saved in [&in_conflict, &failing] {
        for (command, params) in &first_changes {
            let r = run(&mut reopened(saved), command, params.clone());
            assert!(r.get("mate_warnings").is_none(), "{command} {params}: {r}");
        }
    }
}

#[test]
fn a_parameter_change_that_keeps_every_mate_is_silent() {
    let mut s = Session::default();
    plate_and_block(&mut s, "5 mm");
    for expression in ["7 mm", "3 mm"] {
        let changed = run(&mut s, "parameters.change", json!({"name": "G", "expression": expression}));
        assert!(changed.get("mate_warnings").is_none(), "{changed}");
    }
    run(&mut s, "parameters.add", json!({"name": "unused", "expression": "1 mm"}));
    let changed = run(&mut s, "parameters.change", json!({"name": "unused", "expression": "2 mm"}));
    assert!(changed.get("mate_warnings").is_none(), "{changed}");
}

#[test]
fn a_mate_conflict_warning_gives_the_gap_in_the_designs_unit_and_undo_is_unchanged() {
    let mut s = Session::default();
    plate_and_block(&mut s, "5 mm");
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.change", json!({"name": "G", "expression": "0.2 in"}));
    second_mate(&mut s, "0.4 in - G");
    let before = s.doc.occurrences.iter().map(|o| o.transform).collect::<Vec<_>>();
    // 0.3 in against 0.1 in: 0.2 in apart.
    let changed = run(&mut s, "parameters.change", json!({"name": "G", "expression": "0.3 in"}));
    let line = changed["mate_warnings"][0].as_str().unwrap_or_default().to_string();
    assert!(line.contains("D2") && line.contains("0.2000 in"), "{changed}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(expr_of(&mut s, "G"), "0.2 in");
    assert_eq!(s.doc.occurrences.iter().map(|o| o.transform).collect::<Vec<_>>(), before);
    let redone = run(&mut s, "edit.redo", json!({}));
    assert!(redone.get("mate_warnings").is_none(), "{redone}");
    assert_eq!(expr_of(&mut s, "G"), "0.3 in");
}

#[test]
fn a_parameter_import_that_leaves_a_mate_in_conflict_says_which_and_by_how_much() {
    let mut s = Session::default();
    plate_and_block(&mut s, "5 mm");
    second_mate(&mut s, "10 mm - G");
    // Rows that keep every mate (G as it is, and a new parameter): nothing to say.
    let quiet = run(&mut s, "parameters.import", json!({"text": "name,expression\nG,5 mm\nextra,1 mm\n"}));
    assert!(quiet.get("mate_warnings").is_none(), "{quiet}");
    assert_eq!(quiet["imported"], json!(["G", "extra"]), "{quiet}");
    // D1 wants the block 8 mm off the plate, D2 wants 2: they disagree by 6 mm.
    let imported = run(&mut s, "parameters.import", json!({"text": "name,expression\nG,8 mm\n"}));
    let warnings = imported["mate_warnings"].as_array().unwrap_or_else(|| panic!("no mate_warnings in {imported}"));
    assert_eq!(warnings.len(), 1, "{imported}");
    let line = warnings[0].as_str().unwrap_or_default();
    for part in ["D2", "Plate", "Block", "6.0000 mm"] {
        assert!(line.contains(part), "`{part}` missing from: {line}");
    }
    // The import itself stays, as it always has.
    assert_eq!(expr_of(&mut s, "G"), "8 mm");
    // Importing the value back puts the mates right, and the reply is silent again.
    let back = run(&mut s, "parameters.import", json!({"text": "name,expression\nG,5 mm\n"}));
    assert!(back.get("mate_warnings").is_none(), "{back}");
}

#[test]
fn a_parameter_change_that_stops_a_mate_working_altogether_says_so() {
    let mut s = Session::default();
    plate_and_block(&mut s, "5 mm");
    // 5 mm while G is 5 mm; a division by zero, so the mate is not applied, once G is 8 mm.
    second_mate(&mut s, "10 mm / (G - 8 mm) * 1 mm + 5 mm + (10/3) * 1 mm");
    let changed = run(&mut s, "parameters.change", json!({"name": "G", "expression": "8 mm"}));
    let listed = run(&mut s, "joint.list", json!({}));
    let warnings = changed["mate_warnings"].as_array().unwrap_or_else(|| panic!("no mate_warnings in {changed}; joint.list: {listed}"));
    assert_eq!(warnings.len(), 1, "{changed}");
    let line = warnings[0].as_str().unwrap_or_default();
    for part in ["D2", "Plate", "Block", "no longer holds", "joint.list shows the error"] {
        assert!(line.contains(part), "`{part}` missing from: {line}");
    }
    // Still not applied after another change: it did not hold before that one either.
    let again = run(&mut s, "parameters.change", json!({"name": "G", "expression": "8 mm"}));
    assert!(again.get("mate_warnings").is_none(), "{again}");
}

#[test]
fn a_parameter_change_to_an_already_broken_mate_does_not_say_it_broke_again() {
    let mut s = Session::default();
    plate_and_block(&mut s, "5 mm");
    second_mate(&mut s, "10 mm - G");
    // 6 mm apart, then 4 mm: the second change brings the mates closer, it breaks nothing.
    let broke = run(&mut s, "parameters.change", json!({"name": "G", "expression": "8 mm"}));
    assert_eq!(broke["mate_warnings"].as_array().map(Vec::len), Some(1), "{broke}");
    let closer = run(&mut s, "parameters.change", json!({"name": "G", "expression": "7 mm"}));
    assert!(closer.get("mate_warnings").is_none(), "{closer}");
}

/// `1 000` read 0 and `2 500` read 1000, `1,000.5` read 0.5: a thousands separator typed in a
/// value was taken for a product, and no command said so. Each is refused, and a refusal changes nothing.
#[test]
fn a_value_typed_with_a_thousands_separator_is_refused_and_changes_nothing() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
    let before = run(&mut s, "parameters.list", json!({}));
    for typed in ["1 000", "2 500 mm", "1,000.5 mm"] {
        let added = err(&mut s, "parameters.add", json!({"name": "q", "expression": typed}));
        assert!(added.contains("write the digits without a space") || added.contains("one decimal mark"), "{typed}: {added}");
        let changed = err(&mut s, "parameters.change", json!({"name": "w", "expression": typed}));
        assert_eq!(added.replace("parameters.add", "parameters.change"), changed, "{typed}");
        err(&mut s, "solid.box", json!({"length": typed, "width": 10, "height": 10}));
    }
    assert_eq!(run(&mut s, "parameters.list", json!({})), before);
    assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "1000"}))["value"], json!(1000.0));
    assert_eq!(volume(&mut s), 0.0);
}

/// A design saved by 0.69.0 with `2 500 mm` as a box's length and `1,000.5 mm` as a parameter was
/// built as 1000 and 0.5 mm. It opens built that way, says what the two values were read as, and
/// still follows its parameters. Only giving such a value is refused.
#[test]
fn a_design_saved_with_thousands_separators_opens_as_built_and_warns() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thousands-separator-0.69.0.sc");
    let mut s = Session::default();
    let said = run(&mut s, "doc.open", json!({"path": path})).to_string();
    assert!(said.contains("d1: `2 500` multiplies 2 by 500 (1000)"), "{said}");
    assert!(said.contains("thin: bad number `1,000.5`"), "{said}");
    assert!((volume(&mut s) - 5000.0).abs() < 1e-6, "{}", volume(&mut s));
    run(&mut s, "parameters.change", json!({"name": "tall", "expression": "12 mm"}));
    assert!((volume(&mut s) - 6000.0).abs() < 1e-6, "{}", volume(&mut s));
    let again = err(&mut s, "parameters.change", json!({"name": "d1", "expression": "2 500 mm"}));
    assert!(again.contains("write the digits without a space"), "{again}");
    assert!((volume(&mut s) - 6000.0).abs() < 1e-6, "{}", volume(&mut s));
}

/// The refusal is at each place a value is given, not only at parameters and primitives.
#[test]
fn a_thousands_separator_is_refused_wherever_a_value_is_given() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": "w", "width": 10, "height": 10}));
    run(&mut s, "config.column", json!({"param": "w"}));
    run(&mut s, "sketch.create", json!({"plane": "xy"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let refused = |s: &mut Session, cmd: &str, params: Value| {
        let why = err(s, cmd, params.clone());
        assert!(why.contains("write the digits without a space"), "{cmd} {params}: {why}");
    };
    refused(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "1 000"}));
    refused(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": "1 000"}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, "config.row", json!({"name": "wide", "values": {"w": "1 000 mm"}}));
    refused(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": "1 000"}));
    refused(&mut s, "parameters.change", json!({"changes": {"w": "1 000"}}));
    let told = run(&mut s, "expr.evaluate", json!({"expression": "1 000"}));
    assert!(told["error"].as_str().is_some_and(|e| e.contains("write the digits without a space")), "{told}");
}

/// A group id is kept only up to the format's largest id. An explicit id near it left no room,
/// and a later group was accepted, then dropped when the design was reopened.
#[test]
fn a_group_that_reopening_would_drop_is_refused() {
    let top = solidcraft_doc::MAX_FEATURE_ID;
    let mut s = Session::default();
    for id in [top, top - 1, top / 2 + 1] {
        let error = err(&mut s, "parameters.group.create", json!({"name":"A","id":id}));
        assert!(error.contains("out of range"), "{id}: {error}");
    }
    run(&mut s, "parameters.group.create", json!({"name":"A","id":top / 2}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
    run(&mut s, "parameters.group.create", json!({"name":"B"}));
    let opened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(opened.user_parameter_groups.groups().len(), 2, "{:?}", opened.load_warnings);

    // A design whose ids already reach the limit refuses the group instead of losing it.
    s.doc_mut().next_id = top + 1;
    let error = err(&mut s, "parameters.group.create", json!({"name":"C"}));
    assert!(error.contains("too many items"), "{error}");
    assert_eq!(s.doc.user_parameter_groups.groups().len(), 2);
}

/// Changes the sketch's first driving dimension to `to` and returns the refusal, after checking
/// it names the second one as the one that holds it.
fn refusal_naming_the_other(s: &mut Session, to: &str) -> String {
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let params: Vec<String> = sk.constraints.iter().filter(|c| !c.driven).filter_map(|c| c.param.clone()).collect();
    let [a, b] = params.as_slice() else { panic!("two dimensions: {params:?}") };
    run(s, "sketch.finish", json!({}));
    let e = err(s, "parameters.change", json!({"name": a, "expression": to}));
    assert!(e.contains(&format!("`{a}` is already set by `{b}`")), "{e}: names the other dimension");
    e
}

/// A line of 60 and 30 from its start to its midpoint (#34371 review): the half is held by the
/// whole, but setting it to the whole would be refused again, so that is not suggested.
#[test]
fn a_half_length_held_by_the_whole_is_not_told_to_equal_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0]], "ids": ["l"], "infer": false}));
    run(&mut s, "sketch.point", json!({"point": [30, 5], "id": "m"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l"], "value": "60"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l.start", "m"], "type": "distance", "value": "30"}));
    run(&mut s, "sketch.constraint.midpoint", json!({"point": "m", "line": "l"}));
    let e = refusal_naming_the_other(&mut s, "80");
    assert!(!e.contains("to keep them equal"), "{e}: 30 is not kept equal to 60");
}

/// Two equal lines of 60 end to end, and a line of 120 above them joined at both ends by
/// vertical lines (#34371 review): the 120 holds the 60, but not at its value.
#[test]
fn a_length_held_by_twice_it_is_not_told_to_equal_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0]], "ids": ["a"], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["a.end", [120, 0]], "ids": ["b"], "infer": true}));
    run(&mut s, "sketch.constraint.equal", json!({"a": "a", "b": "b"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["a"], "value": "60", "text_at": [30, -10]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [120, 20]], "ids": ["top"], "infer": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["top"], "value": "120", "text_at": [60, 30]}));
    run(&mut s, "sketch.line", json!({"points": ["a.start", "top.start"], "infer": true}));
    run(&mut s, "sketch.line", json!({"points": ["b.end", "top.end"], "infer": true}));
    let e = refusal_naming_the_other(&mut s, "80");
    assert!(!e.contains("to keep them equal"), "{e}: 60 is not kept equal to 120");
}

/// Two parallel lines at 60 and 120 degrees to a base line (#34371 review): the second angle
/// holds the first, as its supplement, not its equal.
#[test]
fn an_angle_held_by_its_supplement_is_not_told_to_equal_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0]], "ids": ["base"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [20, 27.32]], "ids": ["p"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[50, 27.32], [40, 10]], "ids": ["q"], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["base", "p"], "type": "angle", "value": "60 deg"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["base", "q"], "type": "angle", "value": "120 deg"}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": "p", "b": "q"}));
    let e = refusal_naming_the_other(&mut s, "50 deg");
    assert!(!e.contains("to keep them equal"), "{e}: 60 degrees is not kept equal to 120");
}

/// #37974: a table typed with thousands separators is refused, naming each such row with both
/// readings, and changes nothing: `2 500 mm` came in as 1000 mm. A non-breaking, thin or narrow
/// space, as spreadsheets write them, is one too. Written without the space, the same table is read.
#[test]
fn an_imported_table_with_thousands_separators_is_refused_naming_its_rows() {
    for space in [" ", "\u{a0}", "\u{2009}", "\u{202f}"] {
        let csv = format!("name,unit,expression\nq,mm,1{space}000 mm\nok,mm,5 mm\nr,mm,2{space}500 mm\ns,mm,\"1,000.5 mm\"\n");
        let rows = json!([{"name": "q", "expression": format!("1{space}000 mm")}, {"name": "r", "expression": format!("2{space}500")}]);
        for text in [csv, rows.to_string()] {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "r", "expression": "7 mm"}));
            let why = err(&mut s, "parameters.import", json!({"text": text}));
            assert!(why.contains("`q`: `1") && why.contains("for 1000 write") && why.contains("`r`: `2") && why.contains("for 2500 write"), "{why}");
            assert!(why.contains("Nothing was imported") && !why.contains("`ok`"), "{why}");
            assert_eq!(s.doc.params.iter().map(|p| (p.name.as_str(), p.expr.as_str())).collect::<Vec<_>>(), [("r", "7 mm")]);
        }
    }
    let mut s = Session::default();
    let why = err(&mut s, "parameters.import", json!({"text": "name,unit,expression\ns,mm,\"1,000.5 mm\"\n"}));
    assert!(why.contains("`s`: bad number `1,000.5`"), "{why}");
    // Words, products and mixed numbers are no such numbers.
    run(&mut s, "parameters.import", json!({"text": "name,unit,expression\nr,mm,2500 mm\np,mm,2 * 500 mm\nmixed,in,2 1/8 in\nt,text,2 500 mm\n"}));
    let value = |name: &str| s.doc.eval(name, solidcraft_doc::expr::Kind::Length).unwrap();
    assert!((value("r") - 2500.0).abs() < 1e-9 && (value("p") - 1000.0).abs() < 1e-9 && (value("mixed") - 53.975).abs() < 1e-9);
    assert_eq!(s.doc.text_param("t").unwrap().text, "2 500 mm");
}

/// A refused table names ten of its rows and counts the rest.
#[test]
fn a_long_refused_table_names_its_first_rows() {
    let rows: String = (1..=13).map(|i| format!("p{i},mm,{i} 500 mm\n")).collect();
    let why = err(&mut Session::default(), "parameters.import", json!({"text": format!("name,unit,expression\n{rows}")}));
    assert!(why.contains("`p10`: ") && !why.contains("`p11`: ") && why.contains("; and 3 more. Nothing was imported"), "{why}");
}

/// #37974: sizes the commands work out themselves are checked like any other typed value. Each is
/// refused for its number, before anything else about it is looked at.
#[test]
fn sizes_of_frames_welds_and_press_pull_with_thousands_separators_are_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "xy", "name": "Frame"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [3000, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let cases = [
        ("frame.member", json!({"sketch": "Frame", "profile": {"kind": "rect_tube", "width": "1 000 mm", "height": 40, "wall": 3}})),
        ("weld.create", json!({"weld_type": "fillet", "size": {"a": "2 500 mm"}, "picks": {}})),
        ("solid.press_pull", json!({"face": [5, 5, 10], "distance": "2 500 mm"})),
    ];
    let before = s.doc.features.len();
    for (cmd, params) in cases {
        let why = err(&mut s, cmd, params.clone());
        assert!(why.contains("write the digits without a space"), "{cmd} {params}: {why}");
    }
    assert_eq!(s.doc.features.len(), before);
}

/// #37974: so are the coordinates of a sketch's points, a sketch plane's offset, a text's height
/// and position, and a value given to a feature that is already there, which came in as 1000.
#[test]
fn a_thousands_separator_is_refused_in_sketch_points_planes_texts_and_feature_edits() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Block"}));
    let refused = |s: &mut Session, cmd: &str, params: Value| {
        let why = err(s, cmd, params.clone());
        assert!(why.contains("write the digits without a space"), "{cmd} {params}: {why}");
    };
    refused(&mut s, "sketch.create", json!({"plane": "xy", "offset": "2 500 mm"}));
    refused(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"length": "2 500"}}));
    run(&mut s, "sketch.create", json!({"plane": "xy"}));
    refused(&mut s, "sketch.line", json!({"points": [[0, 0], ["2\u{a0}500 mm", 0]]}));
    refused(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, "2\u{2009}500"]}));
    refused(&mut s, "sketch.text", json!({"text": "A", "at": [0, 0], "height": "2 500"}));
    refused(&mut s, "sketch.text", json!({"text": "A", "at": ["2 500 mm", 0], "height": 10}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, "sheet.manage_rules", json!({"name": "Steel", "thickness": "2 500 mm"}));
    refused(&mut s, "sheet.manage_rules", json!({"name": "Steel", "bend_radius": "2 500 mm"}));
    // A feature saved with such a value keeps it, and its other values can be edited.
    let solidcraft_doc::FeatureKind::Box { length, .. } = &mut s.doc_mut().features[0].kind else { panic!("not a box") };
    *length = "2 500 mm".into();
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": 12}}));
    let solidcraft_doc::FeatureKind::Box { length, height, .. } = &s.doc.features[0].kind else { panic!("not a box") };
    assert!(&**length == "2 500 mm" && height.starts_with("12"), "{length} {height}");
}

/// A table exported from a design that was saved with such a product has the product in its `value`
/// column too: the row is what it says, and it imports, into its own design and into a new one. A
/// `value` that is another number confirms nothing.
#[test]
fn a_table_exported_with_such_a_product_still_imports() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thousands-separator-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    for format in ["csv", "json"] {
        let text = run(&mut s, "parameters.export", json!({"format": format}))["text"].clone();
        assert!(text.as_str().is_some_and(|t| t.contains("1,000.5 mm")), "{text}");
        run(&mut s, "parameters.import", json!({"text": text}));
        assert!((volume(&mut s) - 5000.0).abs() < 1e-6, "{format}: {}", volume(&mut s));
        let mut fresh = Session::default();
        run(&mut fresh, "parameters.import", json!({"text": text}));
        let thin = run(&mut fresh, "expr.evaluate", json!({"expression": "thin"}));
        assert_eq!(thin["value"], json!(0.5), "{format}: {thin}");
    }
    let table = |value: &str| json!({"text": format!("name,unit,expression,value\nq,mm,2 500 mm,{value}\n")});
    run(&mut Session::default(), "parameters.import", table("1000"));
    for value in ["2500", "2 500", ""] {
        let why = err(&mut Session::default(), "parameters.import", table(value));
        assert!(why.contains("`q`: ") && why.contains("Nothing was imported"), "{value}: {why}");
    }
}

/// A row that names a feature's size is a number whatever unit it gives: with `text`,
/// `2 500 mm` made a box 1000 mm long.
#[test]
fn an_imported_text_row_for_a_feature_size_is_checked_as_a_number() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let why = err(&mut s, "parameters.import", json!({"text": "name,unit,expression\nd1,text,2 500 mm\n"}));
    assert!(why.contains("`d1`: ") && why.contains("write the digits without a space"), "{why}");
    assert!((volume(&mut s) - 1000.0).abs() < 1e-6, "{}", volume(&mut s));
    run(&mut s, "parameters.import", json!({"text": "name,unit,expression\nd1,text,20 mm\n"}));
    assert!((volume(&mut s) - 2000.0).abs() < 1e-6, "{}", volume(&mut s));
}

/// `timeline.edit` moved a box or a cylinder to 1000 mm for `2 500 mm`. A position is checked as a
/// size is, and against what that same value was saved as: the same text saved for another value of
/// the feature does not let it through.
#[test]
fn an_edit_checks_positions_and_each_value_against_its_own_saved_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 10, "name": "Pin"}));
    let refused = |s: &mut Session, feature: &str, set: Value| {
        let why = err(s, "timeline.edit", json!({"feature": feature, "set": set}));
        assert!(why.contains("write the digits without a space"), "{feature} {set}: {why}");
    };
    refused(&mut s, "Block", json!({"corner": ["2 500 mm", "0 mm", "0 mm"]}));
    refused(&mut s, "Pin", json!({"base": ["0 mm", "2 500 mm", "0 mm"]}));
    let solidcraft_doc::FeatureKind::Box { length, corner, .. } = &mut s.doc_mut().features[0].kind else { panic!("not a box") };
    *length = "2 500 mm".into();
    corner[0] = "2 500 mm".into();
    refused(&mut s, "Block", json!({"width": "2 500 mm"}));
    refused(&mut s, "Block", json!({"corner": ["2 500 mm", "2 500 mm", "0 mm"]}));
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"corner": ["2 500 mm", "5 mm", "0 mm"]}}));
    let solidcraft_doc::FeatureKind::Box { length, corner, .. } = &s.doc.features[0].kind else { panic!("not a box") };
    assert!(&**length == "2 500 mm" && &*corner[0] == "2 500 mm" && corner[1].starts_with('5'), "{length} {corner:?}");
}

/// `thousands-separator-0.70.0.sc`: a box 100 mm long (`1 100 mm`) with a hole at x 50
/// (`1 050 mm`), a circular sketch pattern of 6 (`1 006`), and a Tab and Slot with tabs 20 mm wide
/// (`1 020 mm`) and the seed 7 (`1 007`).
fn saved_by_0_70_0() -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thousands-separator-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn body_volume(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume
}

/// #38118: a dialog sends every value of the feature it edits. The ones it was saved with are not
/// typed again: they stay, with the size they had, and only a changed one is checked.
#[test]
fn a_dialog_edit_keeps_the_separators_a_feature_was_saved_with() {
    let mut s = saved_by_0_70_0();
    let drilled = |length: f64, height: f64| length * 40.0 * height - body_volume_of_hole();
    assert!((body_volume(&s, "Block") - drilled(100.0, 20.0)).abs() < 1e-3, "{}", body_volume(&s, "Block"));
    let block = |length: &str, width: Value, height: Value| json!({"feature": "Block", "command": "solid.box", "params": {"length": length, "width": width, "height": height, "corner": [0, 0, 0]}});
    run(&mut s, "timeline.redefine", block("1 100 mm", json!(40), json!(20)));
    assert!((body_volume(&s, "Block") - drilled(100.0, 20.0)).abs() < 1e-3, "{}", body_volume(&s, "Block"));
    run(&mut s, "timeline.redefine", block("1 100 mm", json!(50), json!(20)));
    assert!((body_volume(&s, "Block") - (100.0 * 50.0 * 20.0 - body_volume_of_hole())).abs() < 1e-3, "{}", body_volume(&s, "Block"));
    let before = s.doc.to_json();
    for params in
        [block("2 500 mm", json!(50), json!(20)), block("1 100 mm", json!("1 100 mm"), json!(20)), block("1 100 mm + 5", json!(50), json!(20))]
    {
        let why = err(&mut s, "timeline.redefine", params.clone());
        assert!(why.contains("write the digits without a space"), "{params}: {why}");
        assert_eq!(s.doc.to_json(), before, "{params}");
    }
    // What an edit let through is not let through afterwards.
    let why = err(&mut s, "solid.box", json!({"length": "1 100 mm", "width": 10, "height": 10}));
    assert!(why.contains("write the digits without a space"), "{why}");
}

/// The hole in the design of [`saved_by_0_70_0`]: 5 mm across, 10 mm deep with its default tip.
fn body_volume_of_hole() -> f64 {
    let s = saved_by_0_70_0();
    100.0 * 40.0 * 20.0 - body_volume(&s, "Block")
}

/// #38118: `direction: null` reads the hole's saved position again.
#[test]
fn a_hole_saved_with_a_separator_in_its_position_can_be_edited() {
    let mut s = saved_by_0_70_0();
    let before = body_volume(&s, "Block");
    run(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"direction": null}}));
    assert!((body_volume(&s, "Block") - before).abs() < 1e-6, "{}", body_volume(&s, "Block"));
    run(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"depth": 12}}));
    let deeper = before - 2.0 * 2.5 * 2.5 * std::f64::consts::PI;
    assert!((body_volume(&s, "Block") - deeper).abs() < 1e-3, "{} {deeper}", body_volume(&s, "Block"));
    let why = err(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"depth": "1 012 mm"}}));
    assert!(why.contains("write the digits without a space"), "{why}");
}

/// #38118: Tab and Slot reads all of its values on an edit, its seed too.
#[test]
fn a_tab_and_slot_saved_with_separators_can_be_edited() {
    let mut s = saved_by_0_70_0();
    let width = |s: &Session| {
        let Some(solidcraft_doc::FeatureKind::TabSlot { tab_width, seed, .. }) = s.doc.features.iter().find(|f| f.name == "Joints").map(|f| &f.kind)
        else {
            panic!("no Tab and Slot")
        };
        (tab_width.as_ref().map(ToString::to_string), seed.as_ref().map(ToString::to_string))
    };
    let saved = (Some("1 020 mm".to_string()), Some("1 007".to_string()));
    let wall = body_volume(&s, "Wall");
    assert_eq!(width(&s), saved);
    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"clearance": 0.2}}));
    assert_eq!(width(&s), saved);
    assert!((body_volume(&s, "Wall") - wall).abs() < 1e-6, "the tabs keep their width: {} was {wall}", body_volume(&s, "Wall"));
    for set in [json!({"seed": "1 008"}), json!({"tab_width": "1 021 mm"}), json!({"end_distance": "1 020 mm"})] {
        let why = err(&mut s, "timeline.edit", json!({"feature": "Joints", "set": set}));
        assert!(why.contains("write the digits without a space"), "{set}: {why}");
    }
}

/// #38118: so does a sketch pattern, whether the edit gives its saved count again or leaves it out.
#[test]
fn a_sketch_pattern_saved_with_a_separator_can_be_edited() {
    let mut s = saved_by_0_70_0();
    run(&mut s, "sketch.edit", json!({"sketch": "Dots"}));
    let copies = |s: &Session| {
        s.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } => sketch.patterns.iter().find(|p| p.id == "pat1").map(|p| p.instances.len()),
            _ => None,
        })
    };
    assert_eq!(copies(&s), Some(5));
    for params in [json!({"pattern": "pat1", "angle": 180}), json!({"pattern": "pat1", "angle": 120, "count": "1 006"})] {
        run(&mut s, "sketch.pattern.circular", params);
        assert_eq!(copies(&s), Some(5));
    }
    for params in [
        json!({"pattern": "pat1", "count": "1 007"}),
        json!({"pattern": "pat2", "spacing": "1 012 mm"}),
        json!({"pattern": "pat2", "extent1": "1 012 mm"}),
    ] {
        let cmd = if params["pattern"] == "pat1" { "sketch.pattern.circular" } else { "sketch.pattern.rectangular" };
        let why = err(&mut s, cmd, params.clone());
        assert!(why.contains("write the digits without a space"), "{params}: {why}");
    }
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern": "pat2", "count": 3}));
}

/// #38118: in an inch design a dialog sends a value saved without a unit as `(1 004) * 1 in`, the
/// size it already has.
#[test]
fn a_value_saved_without_a_unit_can_be_sent_with_the_design_unit() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "solid.box", json!({"length": "4 in", "width": "1 in", "height": "1 in", "name": "Block"}));
    let saved = s.doc.to_json().replace("\"4 in\"", "\"1 004\"");
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    s.refresh();
    let before = volume(&mut s);
    let block = |length: &str| json!({"feature": "Block", "command": "solid.box", "params": {"length": length, "width": "1 in", "height": "1 in"}});
    run(&mut s, "timeline.redefine", block("(1 004) * 1 in"));
    assert!((volume(&mut s) - before).abs() < 1e-6 * before, "{} was {before}", volume(&mut s));
    // Another number, and the saved one in another unit than the design's (#38718).
    for other in ["(1 005) * 1 in", "(1 004) * 1 mm"] {
        let why = err(&mut s, "timeline.redefine", block(other));
        assert!(why.contains("write the digits without a space"), "{other}: {why}");
    }
}

/// #38118: the plastic rule card sends its fields again too. `1 002 mm` in the rule is 2 mm.
#[test]
fn a_plastic_rule_saved_with_a_separator_can_be_edited() {
    let mut s = Session::default();
    run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "thickness": "2 mm", "clearance": "0.2 mm"}));
    let saved = s.doc.to_json().replace("\"2 mm\"", "\"1 002 mm\"");
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    s.refresh();
    let edited = run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "thickness": "1 002 mm", "clearance": "0.3 mm"}));
    assert_eq!(edited["rule"]["expressions"]["thickness"], "1 002 mm", "{edited}");
    for params in [json!({"name": "Housing", "thickness": "1 003 mm"}), json!({"name": "Housing", "clearance": "1 002 mm"})] {
        let why = err(&mut s, "plastic.manage_rules", params.clone());
        assert!(why.contains("write the digits without a space"), "{params}: {why}");
    }
}

/// #38718: a new hole's counterbore and countersink sizes too. `1 003 mm` was built 3 mm deep.
#[test]
fn a_hole_seat_with_a_thousands_separator_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0]}));
    let hole = |sizes: Value| {
        let mut p = json!({"position": [30, 20, 20], "diameter": 5, "depth": 10, "name": "Hole"});
        for (key, value) in sizes.as_object().unwrap() {
            p[key] = value.clone();
        }
        p
    };
    let bore = |diameter: &str, depth: &str| json!({"type": "counterbore", "cb_diameter": diameter, "cb_depth": depth});
    let sink = |diameter: &str, angle: &str| json!({"type": "countersink", "cs_diameter": diameter, "cs_angle": angle});
    let before = s.doc.to_json();
    for (sizes, field) in [
        (bore("9 mm", "1 003 mm"), "cb_depth"),
        (bore("1 009 mm", "3 mm"), "cb_diameter"),
        (sink("1 010 mm", "90 deg"), "cs_diameter"),
        (sink("10 mm", "1 090"), "cs_angle"),
    ] {
        let why = err(&mut s, "solid.hole", hole(sizes));
        assert!(why.contains(&format!("{field}: ")) && why.contains("write the digits without a space"), "{field}: {why}");
        assert_eq!(s.doc.to_json(), before, "{field}");
    }
}

/// #38718: `hole-seats-0.70.0.sc`, a 60 x 40 x 20 mm block with a counterbore of `1 009 mm` by
/// `1 003 mm` and a countersink of `1 010 mm` at `1 090 deg`. 0.70.0 built them 9 by 3 mm and 10 mm
/// at 90 degrees: they open that way, stay that way when their dialog sends them again, and the
/// holes' other values can be edited.
#[test]
fn hole_seats_saved_with_thousands_separators_keep_their_size() {
    use std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hole-seats-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    // Both holes are 5 mm across and 10 mm deep with a flat bottom.
    let bore = |radius: f64, depth: f64| PI * (radius * radius * depth + 2.5 * 2.5 * (10.0 - depth));
    let sink = PI * (2.5 / 3.0 * (5.0 * 5.0 + 5.0 * 2.5 + 2.5 * 2.5) + 2.5 * 2.5 * 7.5);
    let block = 60.0 * 40.0 * 20.0;
    let is = |s: &mut Session, want: f64| {
        let is = volume(s);
        assert!((is - want).abs() < 1e-3, "{is} mm³, not {want}");
    };
    is(&mut s, block - bore(4.5, 3.0) - sink);
    let redefine = |name: &str, x: f64, sizes: Value| {
        let mut p = json!({"position": [x, 20, 20], "diameter": 5, "depth": 10});
        for (key, value) in sizes.as_object().unwrap() {
            p[key] = value.clone();
        }
        json!({"feature": name, "command": "solid.hole", "params": p})
    };
    let bored = |diameter: &str, depth: &str| redefine("Bore", 15.0, json!({"type": "counterbore", "cb_diameter": diameter, "cb_depth": depth}));
    let sunk = |angle: &str| redefine("Sink", 45.0, json!({"type": "countersink", "cs_diameter": "1 010 mm", "cs_angle": angle}));
    run(&mut s, "timeline.redefine", bored("1 009 mm", "1 003 mm"));
    run(&mut s, "timeline.redefine", sunk("1 090 deg"));
    is(&mut s, block - bore(4.5, 3.0) - sink);
    run(&mut s, "timeline.redefine", bored("10 mm", "1 003 mm"));
    is(&mut s, block - bore(5.0, 3.0) - sink);
    for params in [bored("10 mm", "1 004 mm"), sunk("1 082 deg")] {
        let why = err(&mut s, "timeline.redefine", params.clone());
        assert!(why.contains("write the digits without a space"), "{params}: {why}");
    }
}

/// #38718: a cylinder, cone or sphere saved in an inch design with the diameter `1 020` keeps the
/// radius `(1 020) / 2`, and its dialog sends the diameter as `(1 020) * 1 in`: the same 20 in. In
/// any other unit it is another size, and is refused.
#[test]
fn a_diameter_saved_without_a_unit_can_be_sent_with_the_design_unit_only() {
    for (cmd, params) in [
        ("solid.cylinder", json!({"diameter": "20 in", "height": "2 in"})),
        ("solid.cone", json!({"diameter": "20 in", "top_diameter": "5 in", "height": "2 in"})),
        ("solid.sphere", json!({"diameter": "20 in"})),
    ] {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        let mut made = params.clone();
        made["name"] = json!("Round");
        run(&mut s, cmd, made);
        let saved = s.doc.to_json().replace("(20 in) / 2", "(1 020) / 2");
        assert!(saved.contains("(1 020) / 2"), "{cmd}: {saved}");
        let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        s.refresh();
        let before = volume(&mut s);
        let redefine = |diameter: &str| {
            let mut p = params.clone();
            p["diameter"] = json!(diameter);
            json!({"feature": "Round", "command": cmd, "params": p})
        };
        // Twice: the second edit finds the text the first one saved.
        for _ in 0..2 {
            run(&mut s, "timeline.redefine", redefine("(1 020) * 1 in"));
            assert!((volume(&mut s) - before).abs() < 1e-6 * before, "{cmd}: {} was {before}", volume(&mut s));
        }
        for other in ["(1 021) * 1 in", "(1 020) * 1 mm"] {
            let why = err(&mut s, "timeline.redefine", redefine(other));
            assert!(why.contains("write the digits without a space"), "{cmd} {other}: {why}");
        }
    }
}

/// #41635: a plate with a dimensioned bevel at each end of its top line. Making that line shorter
/// turned both bevels over, so the top sank into the plate, with no message. By hand the volume is
/// `thick * ((L + 2 c) r - c^2)`. The length is a user parameter, or the line's own dimension.
#[test]
fn a_shorter_line_keeps_the_bevels_at_its_ends() {
    let (r, c, thick) = (40.0, 8.0, 6.0);
    // `tied`: to the origin; else the profile is free to move as a whole.
    for (own, tied) in [(false, true), (true, true), (false, false), (true, false)] {
        for to in [70.0, 40.0, 20.0, 160.0] {
            let mut s = Session::default();
            for (name, value) in [("r", r), ("c", c), ("L", 80.0)] {
                run(&mut s, "parameters.add", json!({"name": name, "expression": format!("{value} mm")}));
            }
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
            let points = [[0, 0], [0, 32], [8, 40], [88, 40], [96, 32], [96, 0]].map(|[x, y]| if tied { [x, y] } else { [x + 5, y + 7] });
            run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false}));
            if tied {
                run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "origin"}));
            }
            for (line, mode) in [("l1", "vertical"), ("l3", "horizontal"), ("l5", "vertical"), ("l6", "horizontal")] {
                run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": mode}));
            }
            for (line, value) in [("l1", "r-c"), ("l2", "c*sqrt(2)"), ("l4", "c*sqrt(2)"), ("l5", "r-c")] {
                run(&mut s, "sketch.dimension", json!({"entities": [line], "value": value}));
            }
            let top = run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "value": if own { "80 mm" } else { "L" }}));
            let length = if own { top["param"].as_str().unwrap().to_string() } else { "L".to_string() };
            run(&mut s, "sketch.dimension", json!({"entities": ["l6"], "value": format!("{length}+2*c")}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": thick, "operation": "new", "body_name": "Q"}));
            let by_hand = |l: f64| thick * ((l + 2.0 * c) * r - c * c);
            assert!(rel(volume(&mut s), by_hand(80.0)) < 1e-9);
            run(&mut s, "parameters.change", json!({"name": length, "expression": format!("{to} mm")}));
            let got = volume(&mut s);
            assert!(rel(got, by_hand(to)) < 1e-9, "own {own}, tied {tied}, 80 to {to}: {got}, not {}", by_hand(to));
        }
    }
}

/// #6070 with a corner that has to turn (#41635): the side of a stepped contour that nothing ties down
/// goes from 20 to 8 mm, below the step beside it at 12. Its first point stays where it is.
#[test]
fn a_dimensions_first_point_stays_when_the_edit_turns_the_step_beside_it() {
    let mut s = Session::default();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}))["sketch"].as_u64().unwrap();
    let points = json!([[5, 5], [35, 5], [35, 25], [15, 25], [15, 17], [5, 17]]);
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false}));
    for (line, mode) in [("l1", "horizontal"), ("l2", "vertical"), ("l3", "horizontal"), ("l4", "vertical"), ("l5", "horizontal"), ("l6", "vertical")]
    {
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": mode}));
    }
    let side = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}))["param"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": side, "expression": "8 mm"}));
    let Some(solidcraft_doc::FeatureKind::Sketch { sketch, .. }) = s.doc.feature(id).map(|f| &f.kind) else { panic!("the sketch") };
    let (a, b) = sketch.curves[sketch.curve_index("l2").unwrap()].kind.ends().unwrap();
    let (a, b) = (sketch.points[a].pos, sketch.points[b].pos);
    assert!((a.x - 35.0).abs() < 1e-6 && (a.y - 5.0).abs() < 1e-6, "{a:?}");
    assert!((b.x - 35.0).abs() < 1e-6 && (b.y - 13.0).abs() < 1e-6, "{b:?}");
}

/// An imported value moves a sketch as the same value typed in Parameters does: a rounded
/// corner keeps its sides and a negative distance flips to the other side.
#[test]
fn an_imported_value_moves_a_sketch_as_a_change_does() {
    let fillet: &[(&str, Value)] = &[
        ("parameters.add", json!({"name": "R", "expression": "4 mm"})),
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.line", json!({"points": [[10, 10], [50, 10], [50, 40]], "ids": ["a", "b"]})),
        ("sketch.fillet", json!({"point": "a.end", "radius": "R"})),
    ];
    let distance: &[(&str, Value)] = &[
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.line", json!({"points": [[10, 0], [10, 50]], "ids": ["ref"]})),
        ("sketch.constraint.fix", json!({"entities": ["ref"]})),
        ("sketch.point", json!({"point": [30, 20], "id": "p"})),
        ("sketch.dimension", json!({"entities": ["p", "ref"], "value": "20"})),
    ];
    for (setup, name, value) in [(fillet, "R", "10"), (distance, "d1", "-15")] {
        let solve = |command: &str, params: Value| {
            let mut s = Session::default();
            for (command, params) in setup {
                run(&mut s, command, params.clone());
            }
            let sketch = s.active_sketch.unwrap();
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, command, params);
            s.doc.sketch(sketch).unwrap().points.iter().map(|p| (p.id.clone(), p.pos)).collect::<Vec<_>>()
        };
        let changed = solve("parameters.change", json!({"name": name, "expression": value}));
        let imported = solve("parameters.import", json!({"text": format!("name,unit,expression\n{name},mm,{value}\n")}));
        assert_eq!(imported.len(), changed.len(), "{name} = {value}");
        for ((id, at), (_, want)) in imported.iter().zip(&changed) {
            assert!(at.dist(*want) < 1e-6, "{name} = {value}: {id} at {at:?}, a change puts it at {want:?}");
        }
    }
}
