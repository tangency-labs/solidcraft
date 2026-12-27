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

/// `Sheet`, lofted through the splines through the points given on the planes `(origin, y direction)`.
fn splines_lofted(sections: &[([f64; 3], [f64; 3], Value)]) -> Session {
    let mut s = Session::default();
    for (i, (origin, y_dir, points)) in sections.iter().enumerate() {
        let plane = json!({"origin": origin, "x_dir": [1, 0, 0], "y_dir": y_dir});
        run(&mut s, "sketch.create", json!({"name": format!("S{i}"), "plane": plane}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections: Vec<Value> = (0..sections.len()).map(|i| json!({"sketch": format!("S{i}"), "curves": ["s1"]})).collect();
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Sheet"}));
    s
}

/// A ruled sheet from a wavy side at z = 0, whose offset folds over itself 6 out, to a flat one.
fn wavy() -> Session {
    let y = [0.0, 1.0, 0.0];
    splines_lofted(&[
        ([0.0; 3], y, json!([[0, 0], [10, 0], [20, 5], [30, 0], [40, 0]])),
        ([0.0, 0.0, 2.0], y, json!([[0, 30], [10, 31], [20, 32], [30, 33], [40, 36]])),
    ])
}

/// A sheet 100 by 120 through four splines, waved both ways.
fn waved() -> Session {
    let z = [0.0, 0.0, 1.0];
    splines_lofted(&[
        ([0.0; 3], z, json!([[0, 0], [30, 0], [60, 0], [100, 0]])),
        ([0.0, 40.0, 0.0], z, json!([[0, 0], [30, 8], [60, -4], [100, 2.4]])),
        ([0.0, 80.0, 0.0], z, json!([[0, 0], [30, -6], [60, 3], [100, -1.8]])),
        ([0.0, 120.0, 0.0], z, json!([[0, 0], [30, 10], [60, -5], [100, 3]])),
    ])
}

/// A quarter turn about z of the tube of radius 10 about (20, 0), from -40 to 50 degrees of it.
fn torus() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    let arc = json!({"start": [27.66044443118978, -6.4278760968653925], "through": [29.961946980917453, 0.8715574274765816], "end": [26.427876096865393, 7.66044443118978]});
    run(&mut s, "sketch.arc.three_point", arc);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "S", "curves": ["a1"], "axis": "Z", "angle": 90, "body_name": "Sheet"}));
    s
}

const MERIDIAN: [f64; 3] = [29.961946980917453, 0.0, 0.8715574274765816];
const LOW: [f64; 3] = [19.558887827927972, -19.55888782792797, -6.4278760968653925];
const HIGH: [f64; 3] = [18.687330400451387, -18.687330400451387, 7.66044443118978];

/// A sheet, the mode, the distance, a point of each side in turn, the area and how near.
type Case<'a> = (fn() -> Session, &'a str, f64, &'a [[f64; 3]], f64, f64);

/// Sides extended in separate steps, where the first one's offset leaves the sheet trimmed and the
/// next one's cannot be built: all twelve were built by 0.74.0, which met the first at its middle too.
/// The later side is met at its middle, said so (round the tube of the torus that is the distance
/// all along it, and nothing is said). One face, four sides.
///
/// Natural: the areas worked out apart from the kernel, as the area under the first side's offset
/// (its points geodesics by Runge-Kutta steps) carried on along its own geodesic to the second side
/// moved one step of the surface's parameter (on the torus moved 25, at the angle it leaves the
/// meridians at: its geodesic turns back). The torus's low circle moved 12 can still be offset, and an
/// offset runs on past its end straight, not round the circle: 0.3066 less there. Curvature: 0.74.0's areas, whose first side was moved one
/// parameter step, not the distance all along, within 1 in 200.
#[test]
fn a_side_extends_after_another_step_moved_the_one_beside_it() {
    let (left, right, wave) = ([0.0, 15.0, 1.0], [40.0, 18.0, 1.0], [20.0, 5.0, 0.0]);
    let (west, east) = ([0.0, 60.0, 0.0], [100.0, 60.0, 0.5]);
    let (near, far) = ([30.0, 0.0, 0.0], [30.0, 120.0, 10.0]);
    let cases: [Case<'_>; 12] = [
        (wavy, "natural", 6.0, &[left, wave], 1731.5488, 2e-6),
        (wavy, "natural", 6.0, &[right, wave], 1779.7839, 2e-6),
        (wavy, "natural", 10.0, &[left, wave], 2080.7731, 2e-6),
        (torus, "natural", 12.0, &[MERIDIAN, LOW, HIGH], 2002.8748, 1e-5),
        (torus, "natural", 25.0, &[MERIDIAN, HIGH], 2283.9237, 1e-5),
        (torus, "natural", 25.0, &[MERIDIAN, LOW], 2294.3623, 1e-5),
        (wavy, "curvature", 6.0, &[right, wave], 1769.336, 5e-3),
        (waved, "curvature", 5.0, &[west, far], 14100.459, 5e-3),
        (waved, "curvature", 5.0, &[west, near], 13996.746, 5e-3),
        (waved, "curvature", 5.0, &[east, far], 14092.491, 5e-3),
        (waved, "curvature", 12.0, &[east, far], 16073.443, 5e-3),
        (waved, "curvature", 16.0, &[east, far], 17266.657, 5e-3),
    ];
    for (sheet, mode, distance, sides, want, within) in cases {
        let what = format!("{mode} {distance} {sides:?}");
        let mut s = sheet();
        let mut said = String::new();
        for side in sides {
            let reply = run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [side], "mode": mode, "distance": distance}));
            said = reply["warning"].as_str().unwrap_or_default().to_string();
        }
        let round_the_tube = sides.contains(&MERIDIAN);
        assert_eq!(said.contains("at its middle only"), !round_the_tube, "{what}: {said}");
        let (area, edges, _) = shown(&mut s, "Sheet");
        assert_eq!(edges, 4, "{what}");
        assert!(rel(area, want) < within, "{what}: {area}, not {want}");
        assert_eq!(s.world_state().unwrap().body("Sheet").unwrap().body.face_count(), 1, "{what}");
    }
}

/// `surface-extend-two-steps-0.74.0.sc`, saved by SolidCraft 0.74.0 (`solidcraft-cli run --save`):
/// the sheet [`wavy`], `Two`, with its left side and then its wavy one extended 6, each a step of its
/// own, and the sheet [`torus`], `One`, with a meridian extended 12. 0.74.0 met each side at its
/// middle only. Opened, both show as saved; the rebuild makes both steps of `Two`, says both sheets
/// came out differently and keeps the saved ones, and Undo shows them rebuilt, with the areas worked
/// out by hand ([`a_side_extends_after_another_step_moved_the_one_beside_it`]). Then the circles
/// beside `One`'s meridian are extended, each in a step added to the saved one.
#[test]
fn sheets_extended_by_0_74_0_in_steps_rebuild_and_take_another_step() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-two-steps-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (two, one) = (1732.5434634508729, 897.0271994265449);
    assert!(rel(shown(&mut s, "Two").0, two) < 1e-9 && rel(shown(&mut s, "One").0, one) < 1e-9);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.contains("came out differently") && said.contains("Two") && said.contains("One"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(shown(&mut s, "Two").0, two) < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    for (name, want) in [("Two", 1731.5488), ("One", 904.5184)] {
        let (area, edges, _) = shown(&mut s, name);
        assert!(rel(area, want) < 1e-5 && edges == 4, "{name}: {area}, {edges} edges");
    }
    for (side, want) in [(LOW, 1466.9753), (HIGH, 2002.8748)] {
        run(&mut s, "surface.extend", json!({"body": "One", "edges": [side], "mode": "natural", "distance": 12}));
        let (area, edges, _) = shown(&mut s, "One");
        assert!(rel(area, want) < 1e-5 && edges == 4, "{side:?}: {area}, {edges} edges");
    }
}

/// The left side of [`wavy`] extended twice, 6 and then 6 (the second time it is no side of the
/// surface's box), and then its wavy side up to the plane y = -8: one face of four sides, the wavy
/// side cut flat there.
#[test]
fn a_side_extends_twice_and_the_one_beside_it_up_to_a_plane() {
    let mut s = wavy();
    let (before, ..) = shown(&mut s, "Sheet");
    for side in [[0.0, 15.0, 1.0], [-6.0, 15.0, 1.0]] {
        run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [side], "mode": "natural", "distance": 6}));
        assert_eq!(shown(&mut s, "Sheet").1, 4, "{side:?}");
    }
    let (twice, _, [low, _]) = shown(&mut s, "Sheet");
    // 12 along by about 30 up, from the side's x = 0
    assert!((twice - before - 360.0).abs() < 25.0 && (low[0] + 12.0).abs() < 0.2, "{twice} after {before}, x from {}", low[0]);
    let plane = json!({"origin": [0, -8, 0], "normal": [0, 1, 0]});
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[20, 5, 0]], "mode": "natural", "up_to": plane}));
    let (area, edges, [low, _]) = shown(&mut s, "Sheet");
    assert_eq!(edges, 4);
    assert!(area > twice && (low[1] + 8.0).abs() < 1e-5, "{area} after {twice}, y from {}", low[1]);
}
