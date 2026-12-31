//! Cuts beside an obround bend relief a hair less deep than half its width (#45081): the half
//! round would cross the bend's tangent line a hair inside the relief's side.

use super::*;
use solidcraft_derive::json;

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum()
}

/// A plate 100 x 89.246104 x 2 with a flange 16 high on its far edge, set back 24.161 and 19.07,
/// with obround reliefs 4.143 wide and `depth` deep.
fn plate(depth: f64) -> Session {
    let mut s = Session::default();
    let rule = json!({"name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": 3, "gap": 0.5,
        "relief_width": 4.143, "relief_depth": depth});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 89.246104]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let flange = json!({"edges": [[50, 89.246104, 2]], "height": 16, "start_setback": 24.161, "end_setback": 19.07, "bend_relief_shape": "obround"});
    run(&mut s, "sheet.flange", flange);
    s
}

/// The corner beside the flange's end at x = 80.93, its side on the relief's side, x = 79.982.
fn box_cut(s: &mut Session) {
    let cut = json!({"corner": [79.982, 83.2106, -6], "length": 24.018, "width": 10.0355, "height": 16, "operation": "cut"});
    run(s, "solid.box", cut);
}

fn extrude_cut(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": -6, "name": "Cut"}));
    run(s, "sketch.line", json!({"points": [[79.982, 83.2106], [104, 83.2106], [104, 93.2461], [79.982, 93.2461]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Cut", "distance": 16, "operation": "cut"}));
}

/// Depths from where the half round just fits (2.0715) down to 0.0165 less: each builds, cut as
/// deep as the half round, and each cut takes what it takes where the half round fits.
#[test]
fn a_cut_beside_an_obround_relief_a_hair_shallower_than_its_round_builds() {
    for cut in [box_cut, extrude_cut] {
        let mut fits = plate(2.0715);
        let whole = volume(&mut fits);
        cut(&mut fits);
        let took = whole - volume(&mut fits);
        assert!((took - 241.637).abs() < 1e-2, "half round: took {took}");
        for depth in [2.055, 2.062, 2.065, 2.069, 2.07, 2.071, 2.0714, 2.07149] {
            let mut s = plate(depth);
            let before = volume(&mut s);
            assert!((before - whole).abs() < 1e-3, "{depth}: {before}, not {whole}");
            cut(&mut s);
            let got = before - volume(&mut s);
            assert!((got - took).abs() < 1e-3, "{depth}: took {got}, not {took}");
        }
    }
}
