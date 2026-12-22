//! Surface Extend on lofted and revolved sheets: the sides beside the moved one run on along the
//! sheet's own border, and each stays one side to pick next (#37094, #37095).

use super::*;

/// Body `name` as the design shows it: its area, its number of edges, and its bounds.
fn shown(s: &mut Session, name: &str) -> (f64, u64, [[f64; 3]; 2]) {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    let b = &m["bodies"][0];
    let corner = |k: &str| [0, 1, 2].map(|i| b["bbox"][k][i].as_f64().unwrap());
    (b["area_mm2"].as_f64().unwrap(), b["kernel"]["edges"].as_u64().unwrap(), [corner("min"), corner("max")])
}

/// The issues' sheet: lofted through the splines through (0, 0), (20, y), (40, 0) at z = 0, 10 and
/// 20 with y = 3, 2 and 1. Its lower and upper borders lie in the planes z = 0 and z = 20.
fn lofted() -> Session {
    let mut s = Session::default();
    for (i, y) in [3, 2, 1].into_iter().enumerate() {
        let name = format!("S{i}");
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, 10 * i], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, y], [40, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections: Vec<Value> = (0..3).map(|i| json!({"sketch": format!("S{i}"), "curves": ["s1"]})).collect();
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Sheet"}));
    s
}

fn extend(s: &mut Session, edge: [f64; 3], mode: &str, distance: f64) {
    let reply = run(s, "surface.extend", json!({"body": "Sheet", "edges": [edge], "mode": mode, "distance": distance}));
    assert!(reply["warning"].is_null(), "{reply}");
}

const LEFT: [f64; 3] = [0.0, 0.0, 10.0];

/// The loft's left side moved out 10 mm: the borders beside it, in the planes z = 0 and z = 20, run
/// on within those planes in every mode (a sheet continued past its left side continues its
/// border there), so the sheet still spans exactly z 0 to 20, with four edges.
#[test]
fn a_loft_s_side_extends_between_its_borders() {
    for mode in ["natural", "tangent", "curvature"] {
        let mut s = lofted();
        let (before, ..) = shown(&mut s, "Sheet");
        extend(&mut s, LEFT, mode, 10.0);
        let (area, edges, [low, high]) = shown(&mut s, "Sheet");
        assert_eq!(edges, 4, "{mode}");
        assert!(low[2].abs() < 1e-5 && (high[2] - 20.0).abs() < 1e-5, "{mode}: z {} to {}", low[2], high[2]);
        // 10 along the sheet by about 20 up it
        assert!((area - before - 200.0).abs() < 2.0, "{mode}: {}", area - before);
    }
}

/// The issues' two picks, one after the other: every side stays one edge, and the border that was
/// not moved stays in its plane. 0.67.1 built them all, to the areas given. It moved a side by one
/// step of the surface's parameter, not by the distance all along, so the areas are near those,
/// not the same: they differ by the square of the sheet's bend, which rises 3 in 20, on the part
/// added (within 1 in 200 of the whole).
#[test]
fn the_side_beside_an_extended_one_extends_whole() {
    let mut s = lofted();
    extend(&mut s, LEFT, "natural", 10.0);
    extend(&mut s, [20.0, 3.0, 0.0], "natural", 5.0);
    let (area, edges, [_, high]) = shown(&mut s, "Sheet");
    assert_eq!(edges, 4);
    assert!((high[2] - 20.0).abs() < 1e-5, "{}", high[2]);
    assert!(rel(area, 1260.781) < 0.005, "{area}");
    for (distance, was) in [(2.0, 931.024), (10.0, 1506.554), (18.0, 2210.755)] {
        let mut s = lofted();
        extend(&mut s, [20.0, 1.0, 20.0], "natural", distance);
        extend(&mut s, LEFT, "natural", distance);
        let (area, edges, [low, _]) = shown(&mut s, "Sheet");
        assert_eq!(edges, 4, "{distance}");
        assert!(low[2].abs() < 1e-5, "{distance}: {}", low[2]);
        assert!(rel(area, was) < 0.005, "{distance}: {area}");
    }
}

/// `surface-extend-cone-side-0.69.2.sc`, saved by SolidCraft 0.69.2 (`solidcraft-cli run --save`):
/// a quarter of the cone from radius 25 at z = 0 to 15 at z = 40, `Cone`, with a straight side
/// extended 10, and a half cylinder of radius 20 and height 40, `Round`, with its top extended 10.
/// 0.69.2 ran the cone's rims on along straight lines of the unrolled cone, down to z = -0.4695.
/// Now they stay on their circles. Unrolled, the cone is a ring about its apex between the radii
/// p = 15 sqrt(17) and q = 25 sqrt(17) (sqrt(17) = 41.231 / 10 along the side for each 1 of
/// radius), and the moved side is the line 10 beside its old place, at the angle asin(10 / r) from
/// it. So it gains the integral of r asin(10 / r) from p to q, which is F(q) - F(p) with
/// F(r) = r² / 2 asin(10 / r) + 5 sqrt(r² - 100): 1708.7087 in all, not 0.69.2's 1707.6224.
/// `Round`, whose sides are straight, is as it was. Opened, both show as saved; the rebuild says
/// `Cone` came out differently and keeps it, and Undo shows it rebuilt.
#[test]
fn a_cone_extended_by_0_69_2_says_it_came_out_differently() {
    use cad_geom::det::DetMath;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-cone-side-0.69.2.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let slant = 17f64.sqrt();
    let gained = |r: f64| r * r / 2.0 * (10.0 / r).det_asin() + 5.0 * (r * r - 100.0).sqrt();
    // the old quarter: pi / 4 (25 + 15) times the side's length, 10 sqrt(17)
    let built = std::f64::consts::PI * 100.0 * slant + gained(25.0 * slant) - gained(15.0 * slant);
    let round = 1000.0 * std::f64::consts::PI;
    let saved = shown(&mut s, "Cone");
    assert!(rel(saved.0, 1707.622389386878) < 1e-9 && saved.1 == 6 && saved.2[0][2] < -0.46, "{saved:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.contains("Cone came out differently") && !said.contains("Round"), "{said}");
    assert_eq!(shown(&mut s, "Cone").1, 6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (area, edges, [low, high]) = shown(&mut s, "Cone");
    assert!(rel(area, built) < 1e-6, "{area}, not {built}");
    assert_eq!(edges, 4);
    assert!(low[2].abs() < 1e-5 && (high[2] - 40.0).abs() < 1e-5, "z {} to {}", low[2], high[2]);
    assert!(rel(shown(&mut s, "Round").0, round) < 1e-6);
}
