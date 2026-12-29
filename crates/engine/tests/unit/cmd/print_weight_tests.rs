use serde_json::Value;
use solidcraft_derive::json;

use super::PrintSettings;
use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn close(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() <= 1e-6 * want.abs().max(1.0))
}

/// #36385, worked out by hand. A 20 mm cube has 8000 mm³ and 2400 mm²: two 0.4 mm walls take
/// 1920 mm³, a fifth of the other 6080 mm³ is 1216 mm³, and 3136 mm³ of PLA weigh 3.88864 g. A
/// 50 × 50 × 0.5 mm card is thinner than its walls, so all its 1250 mm³ are printed: 1.55 g.
#[test]
fn a_print_weighs_its_walls_and_infill_and_never_more_than_solid() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 0.5, "body_name": "Card", "operation": "new_body"}));
    let r = run(&mut s, "inspect.print_weight", json!({}));
    assert_eq!(r["estimate"], true);
    assert!(close(&r["bodies"][0]["mass_g"], 3.88864) && close(&r["bodies"][0]["solid_mass_g"], 9.92), "{r}");
    assert!(close(&r["bodies"][1]["mass_g"], 1.55) && close(&r["bodies"][1]["solid_mass_g"], 1.55), "{r}");
    assert!(close(&r["mass_g"], 5.43864), "{r}");

    let cube = |s: &mut Session, mut p: Value| {
        p["bodies"] = json!(["Cube"]);
        run(s, "inspect.print_weight", p)["mass_g"].clone()
    };
    // Three 0.5 mm walls: 3600 mm³, and a tenth of 4400 mm³, in PETG.
    assert!(close(&cube(&mut s, json!({"walls": 3, "line_width": 0.5, "infill": 10, "density": 1.27})), 4040.0 * 1.27 / 1000.0));
    // No infill: the walls alone. No walls: the infill alone.
    assert!(close(&cube(&mut s, json!({"infill": 0})), 1920.0 * 1.24 / 1000.0));
    assert!(close(&cube(&mut s, json!({"walls": 0})), 1600.0 * 1.24 / 1000.0));
    assert!(close(&cube(&mut s, json!({"infill": 100})), 9.92));
}

/// Each placement is printed; a body left out of the mass or without a volume is not, and is
/// named. The material the design gives a body doesn't count.
#[test]
fn a_print_counts_placements_and_names_what_it_leaves_out() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Foot"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    run(&mut s, "occurrence.copy", json!({"component": "Foot", "translate": [100, 0, 0]}));
    let one = PrintSettings::default().mass_g(8000.0, 2400.0);
    let r = run(&mut s, "inspect.print_weight", json!({}));
    assert_eq!(r["bodies"].as_array().map(Vec::len), Some(2), "{r}");
    assert!(close(&r["mass_g"], 2.0 * one), "{r}");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "base": [50, 0, 0], "body_name": "Magnet", "operation": "new_body"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[130, 0], [130, 40]], "ids": ["side"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "Profile", "curves": ["side"], "axis": "y", "angle": "270 deg", "body_name": "Tube"}));
    run(&mut s, "body.mass", json!({"body": "Magnet", "include": false}));
    let r = run(&mut s, "inspect.print_weight", json!({}));
    assert!(close(&r["mass_g"], one), "{r}");
    let skipped: Vec<&str> = r["skipped"].as_array().into_iter().flatten().filter_map(|b| b["body"].as_str()).collect();
    assert_eq!(skipped, ["Magnet", "Tube"], "{r}");
}
