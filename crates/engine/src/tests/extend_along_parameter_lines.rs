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

/// The straight side of a quarter of the cone from radius 25 at z = 0 to 15 at z = 40, moved out 10:
/// its rims stay on their circles. Unrolled, the cone is a ring about its apex between the radii
/// p = 15 sqrt(17) and q = 25 sqrt(17) (sqrt(17) = 41.231 / 10 along the side for each 1 of
/// radius), and the moved side is the line 10 beside its old place, at the angle asin(10 / r) from
/// it. So it gains the integral of r asin(10 / r) from p to q, which is F(q) - F(p) with
/// F(r) = r² / 2 asin(10 / r) + 5 sqrt(r² - 100): 1708.7087 in all. Moved the same way by 0.75.0 the
/// rims ran on along straight lines of the unrolled cone: 1707.6224.
fn cone_moved_10() -> f64 {
    use cad_geom::det::DetMath;
    let slant = 17f64.sqrt();
    let gained = |r: f64| r * r / 2.0 * (10.0 / r).det_asin() + 5.0 * (r * r - 100.0).sqrt();
    // the old quarter: pi / 4 (25 + 15) times the side's length, 10 sqrt(17)
    std::f64::consts::PI * 100.0 * slant + gained(25.0 * slant) - gained(15.0 * slant)
}

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// Every body as it is shown has the area and the number of edges it should.
fn all_are(s: &mut Session, what: &str, want: &[(&str, f64, u64)]) {
    for &(name, area, edges) in want {
        let (got, has, _) = shown(s, name);
        assert!(rel(got, area) < 1e-7 && has == edges, "{what}: {name} is {got} with {has} edges, not {area} with {edges}");
    }
}

/// `surface-extend-cone-side-0.69.2.sc`, saved by SolidCraft 0.69.2 (`solidcraft-cli run --save`):
/// the cone of [`cone_moved_10`], `Cone`, with that side extended, and a half cylinder of radius 20
/// and height 40, `Round`, with its top extended 10. Rebuilt and edited, both stay as saved, as
/// 0.75.0 rebuilds them too.
#[test]
fn a_cone_extended_by_0_69_2_stays_as_it_was() {
    let mut s = opened("surface-extend-cone-side-0.69.2.sc");
    let was = [("Cone", 1707.622389386878, 6), ("Round", 1000.0 * std::f64::consts::PI, 4)];
    all_are(&mut s, "as saved", &was);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.is_empty(), "{said}");
    all_are(&mut s, "rebuilt", &was);
    for distance in [5, 10] {
        run(&mut s, "timeline.edit", json!({"feature": "Grow cone", "set": {"distance": distance}}));
    }
    all_are(&mut s, "edited there and back", &was);
}

/// `surface-extend-along-lines-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`):
/// `Cone`, that of [`cone_moved_10`] with its side extended; `Loft`, the sheet [`lofted`] with its
/// left side extended 10 in curvature, which 0.75.0 met at its middle; and `Pair`, that sheet with
/// two sides picked together, extended 4. Rebuilt, edited (the distance, then the picks) and undone,
/// each is what 0.75.0 makes of the same edit: the numbers are its own. The same extension made new
/// is this build's, also in the opened design.
#[test]
fn sheets_extended_by_0_75_0_are_rebuilt_and_edited_as_it_did() {
    let mut s = opened("surface-extend-along-lines-0.75.0.sc");
    let (cone, loft, pair) = (("Cone", 1707.622389386878, 6), ("Loft", 1007.4787690595629, 4), ("Pair", 1065.548707692122, 6));
    all_are(&mut s, "as saved", &[cone, loft, pair]);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.is_empty(), "{said}");
    all_are(&mut s, "rebuilt", &[cone, loft, pair]);

    let edits = [
        ("Grow cone", json!({"distance": 6}), ("Cone", 1542.6981689921547, 6)),
        ("Grow cone", json!({"edges": [[0, -20, 20]]}), cone),
        ("Grow loft", json!({"distance": 12}), ("Loft", 1047.672914975626, 4)),
        ("Grow loft", json!({"distance": 5}), ("Loft", 907.2146471991143, 4)),
        ("Grow loft", json!({"edges": [[240, 0, 10]]}), loft),
        ("Grow pair", json!({"distance": 7}), ("Pair", 1280.8521029139215, 6)),
        ("Grow pair", json!({"edges": [[320, 3, 0]]}), ("Pair", 969.5352231464371, 4)),
    ];
    for (feature, set, want) in edits {
        let what = format!("{feature} {set}");
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
        all_are(&mut s, &what, &[want]);
        run(&mut s, "edit.undo", json!({}));
        all_are(&mut s, &format!("{what} undone"), &[cone, loft, pair]);
    }

    // picked the other way round 0.75.0 refused the pair: an old extension builds it too
    run(&mut s, "timeline.edit", json!({"feature": "Grow pair", "set": {"edges": [[300, 0, 10], [320, 3, 0]]}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    run(&mut s, "edit.undo", json!({}));

    // made new beside them, the cone's side takes its rims along their circles
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[25, 0], [15, 40]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "S", "curves": ["l1"], "axis": "Z", "angle": 90, "body_name": "New"}));
    run(&mut s, "surface.extend", json!({"body": "New", "edges": [[20, 0, 20]], "mode": "natural", "distance": 10}));
    let (area, edges, [low, high]) = shown(&mut s, "New");
    let built = cone_moved_10();
    assert!(rel(area, built) < 1e-6 && edges == 4, "{area} with {edges} edges, not {built}");
    assert!(low[2].abs() < 1e-5 && (high[2] - 40.0).abs() < 1e-5, "z {} to {}", low[2], high[2]);
    all_are(&mut s, "with a new one beside them", &[cone, loft, pair]);
}

/// The part of the cone of [`cone_moved_10`] from y = -`d` back to the quarter's other side at x = 0,
/// between its rims: an extension of a side up to that plane, its rims on their circles. At radius r
/// it takes the angle pi / 2 - asin(d / r), so its area is sqrt(17) times the integral of r times
/// that over r from 15 to 25: `d` 2 gives 1212.702351, 4 gives 1129.189535.
fn cone_up_to(d: f64) -> f64 {
    use cad_geom::det::DetMath;
    let under = |r: f64| r * r / 2.0 * (d / r).det_asin() + d / 2.0 * (r * r - d * d).sqrt();
    17f64.sqrt() * (std::f64::consts::PI * 100.0 - under(25.0) + under(15.0))
}

/// That cone's quarter carried down its rulings to the floor z = -3, where its radius is R = 25.75,
/// and joined to the part of the floor inside it by a round of radius `size`, or a bevel that far
/// from the corner on each. The floor is cut along the circle, over x > -5 and y < 5: a quarter disc,
/// two strips 5 wide under the circle and a square of 5. The wall leans in, at the angle whose cosine
/// is c = 10 / sqrt(1700) to the floor. A round touches both s = size / tan(half that angle) from the
/// corner; what replaces the two bands s wide is the quarter torus of its arc, or a cone's band.
fn cone_on_a_floor(size: f64, round: bool) -> f64 {
    use cad_geom::det::DetMath;
    let pi = std::f64::consts::PI;
    let (r, c) = (25.75f64, 10.0 / 1700f64.sqrt());
    let under = (r * r * (5.0 / r).det_asin() + 5.0 * (r * r - 25.0).sqrt()) / 2.0;
    let sharp = pi / 4.0 * 17f64.sqrt() * (r * r - 225.0) + pi / 4.0 * r * r + 2.0 * under + 25.0;
    let s = if round { size * ((1.0 + c) / (1.0 - c)).sqrt() } else { size };
    let bands = pi / 4.0 * (r * r - (r - s) * (r - s)) + pi / 2.0 * s * (r - s * c / 2.0);
    let between = if round {
        let turn = pi / 2.0 + c.det_asin();
        pi / 2.0 * size * ((r - s) * turn + size * (1.0 + c))
    } else {
        pi / 4.0 * 2.0 * s * ((1.0 - c) / 2.0).sqrt() * (2.0 * r - s - s * c)
    };
    sharp - bands + between
}

/// The areas and edges of `surface-extend-kinds-0.75.0.sc` as 0.75.0 measured them.
const KINDS: [(&str, f64, u64); 7] = [
    ("Torus", 1992.885816062895, 6),
    ("Cone up", 1212.0955484261087, 6),
    ("Cone cut", 1129.118460342921, 6),
    ("Wall cut", 2374.4338868962186, 5),
    ("Cone round", 2159.4772870251554, 13),
    ("Cone bevel", 2157.0852521825545, 13),
    ("Mid", 6420.364804760236, 9),
];

/// `surface-extend-kinds-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`), one of
/// each feature that extends a sheet: `Torus`, a quarter turn of the tube of radius 10 about (20, 0),
/// 227.5 degrees round it, a side extended 12; `Cone up`, the cone of [`cone_moved_10`] with its side
/// cut to an arc, extended up to y = -2; `Cone cut`, one trimmed with the wall y = -4 it stops short
/// of; `Cone round` and `Cone bevel`, one rounded and one bevelled to a floor 3 below it; and `Mid`,
/// the midsurface of a tube on a plate. Rebuilt, edited and undone each is what 0.75.0 makes of the
/// same edit. It tried `Cone up` 17.5 long first, which folds, and went on with a shorter length: an
/// extension that built the longer one would give another sheet.
#[test]
fn every_kind_that_extends_stays_what_0_75_0_made_of_it() {
    let mut s = opened("surface-extend-kinds-0.75.0.sc");
    all_are(&mut s, "as saved", &KINDS);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.is_empty(), "{said}");
    all_are(&mut s, "rebuilt", &KINDS);
    let up_to = json!({"plane": {"plane": {"origin": [0, -4, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "type": "custom"}});
    let edits = [
        ("Grow torus", json!({"distance": 4}), ("Torus", 1693.1177390589562, 6)),
        ("Grow torus", json!({"edges": [[0, -30, 0]]}), ("Torus", 1992.8858160503044, 6)),
        ("Up", json!({"up_to": up_to}), ("Cone up", 1128.9396680162786, 6)),
        ("Cut", json!({"stitch": true}), ("Cone cut", 3503.552349059818, 12)),
        ("Cut", json!({"keep_with": [[10, -4, 20]]}), KINDS[2]),
        ("Round", json!({"radius": 1}), ("Cone round", 2189.943849694646, 13)),
        ("Bevel", json!({"distance": 1}), ("Cone bevel", 2188.872644656626, 13)),
        ("Post", json!({"height": 30}), ("Mid", 5572.134788290992, 9)),
    ];
    for (feature, set, want) in edits {
        let what = format!("{feature} {set}");
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
        all_are(&mut s, &what, &[want]);
        run(&mut s, "edit.undo", json!({}));
        all_are(&mut s, &format!("{what} undone"), &KINDS);
    }
}

/// The cone of [`cone_moved_10`] as `Cone`, its side at y = 0 cut to an arc `ends` in at 5 below and
/// above it and `middle` in at half its height.
fn notched_cone(ends: i32, middle: i32) -> Session {
    let mut s = Session::default();
    let sheet = |s: &mut Session, name: &str, x: [i32; 3], y: [i32; 3], command: &str, curve: Value| {
        run(s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, 0], "x_dir": x, "y_dir": y}}));
        run(s, command, curve);
        run(s, "sketch.finish", json!({}));
    };
    sheet(&mut s, "C", [1, 0, 0], [0, 0, 1], "sketch.line", json!({"points": [[25, 0], [15, 40]]}));
    run(&mut s, "surface.revolve", json!({"sketch": "C", "curves": ["l1"], "axis": "Z", "angle": 90, "body_name": "Cone"}));
    sheet(&mut s, "N", [0, 1, 0], [0, 0, 1], "sketch.arc.three_point", json!({"start": [-ends, -5], "through": [-middle, 20], "end": [-ends, 45]}));
    run(&mut s, "surface.extrude", json!({"sketch": "N", "curves": ["a1"], "distance": 30, "body_name": "Knife"}));
    run(&mut s, "surface.trim", json!({"body": "Cone", "tool": {"body": "Knife"}, "keep": [0, -20, 20]}));
    s
}

/// The sheets of [`every_kind_that_extends_stays_what_0_75_0_made_of_it`] made new: the rims beside a
/// moved side stay on their circles, whichever feature extends it. (Where a side runs along a cone's
/// or a cylinder's rulings, as to the floor and in the midsurface, both ways are one.) The torus's area
/// was worked out apart from the kernel, by Runge-Kutta steps: the moved side's points 12 along the
/// geodesics square to it, its ends run on along their own geodesics to the sheet's two circles.
#[test]
fn every_kind_that_extends_follows_the_sheet_s_lines_when_new() {
    let is = |s: &mut Session, name: &str, want: f64, edges: Option<u64>| {
        let (area, has, _) = shown(s, name);
        assert!(rel(area, want) < 2e-6 && edges.is_none_or(|e| e == has), "{name}: {area} with {has} edges, not {want} with {edges:?}");
    };
    for d in [2.0, 4.0] {
        let mut s = notched_cone(4, 16);
        let plane = json!({"origin": [0, -d, 0], "normal": [0, 1, 0]});
        run(&mut s, "surface.extend", json!({"body": "Cone", "edges": [[12, -16, 20]], "mode": "natural", "up_to": plane}));
        is(&mut s, "Cone", cone_up_to(d), Some(4));
    }
    // (a trim extends the edge whose middle is nearest the wall: here the arc, 6 away, with the small rim
    // 8.98. With the deeper cut above that is the small rim, 9.41 with the arc 12, which can't get there)
    let mut s = notched_cone(6, 10);
    run(&mut s, "sketch.create", json!({"name": "W", "plane": {"origin": [0, -4, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -10], [40, -10], [40, 50], [-20, 50]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "W", "body_name": "Wall"}));
    run(
        &mut s,
        "surface.trim",
        json!({"body": "Cone", "with": "Wall", "keep": [0, -20, 20], "keep_with": [10, -4, 45], "extend": true, "stitch": false}),
    );
    is(&mut s, "Cone", cone_up_to(4.0), Some(4));

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "T", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    // 113.75 degrees either way round the tube
    let (x, z) = (15.97253310141263, 9.153114791194472);
    run(&mut s, "sketch.arc.three_point", json!({"start": [x, -z], "through": [30, 0], "end": [x, z]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "T", "curves": ["a1"], "axis": "Z", "angle": 90, "body_name": "Torus"}));
    run(&mut s, "surface.extend", json!({"body": "Torus", "edges": [[30, 0, 0]], "mode": "natural", "distance": 12}));
    is(&mut s, "Torus", 2029.68332, Some(4));

    for (command, size, round) in [("surface.fillet", json!({"radius": 2}), true), ("surface.chamfer", json!({"distance": 2}), false)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "C", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": [[25, 0], [15, 40]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.revolve", json!({"sketch": "C", "curves": ["l1"], "axis": "Z", "angle": 90, "body_name": "Cone"}));
        run(&mut s, "sketch.create", json!({"name": "F", "plane": {"origin": [0, 0, -3], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[-5, -40], [40, -40], [40, 5], [-5, 5]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "F", "body_name": "Floor"}));
        let on = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
        let mut params = json!({"a": {"body": "Cone", "point": [on, -on, 20]}, "b": {"body": "Floor", "point": [10, -10, -3]}, "extend": true});
        params.as_object_mut().unwrap().extend(size.as_object().unwrap().clone());
        run(&mut s, command, params);
        is(&mut s, "Cone", cone_on_a_floor(2.0, round), None);
    }

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 4, "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 2], "diameter": 30, "height": 40, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "diameter": 24, "height": 50, "operation": "cut"}));
    run(&mut s, "surface.midsurface", json!({"body": "Part", "body_name": "Mid"}));
    // the tube's middle cylinder, radius 13.5, from the plate's middle z = 2 to 42, and the plate round it
    is(&mut s, "Mid", 3600.0 + std::f64::consts::PI * (27.0 * 40.0 - 13.5 * 13.5), None);
}

/// `surface-extend-ellipse-top-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save
/// --allow-errors`): a quarter of the ellipse of radii 10 and 6, extruded 20 and cut at z = 14 + 0.3x,
/// its top extended by the parameter `up_by`. At 10 0.75.0 built it, at 20, as saved, it refused it.
/// What it built stays; the refused one has no result to keep and is built as a new one is: the top's
/// parallel curve 20 up the unrolled sheet, its ends run on straight, 462.420645 by quadrature.
#[test]
fn an_extension_0_75_0_refused_is_built_and_one_it_built_stays() {
    let mut s = opened("surface-extend-ellipse-top-0.75.0.sc");
    all_are(&mut s, "as saved", &[("El", 201.1046257851091, 4)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("El came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let (area, edges, _) = shown(&mut s, "El");
    assert!(rel(area, 462.420645) < 1e-6 && edges == 4, "{area} with {edges} edges");
    for (up_by, was) in [("10", 332.1681012088852), ("12", 358.28097552517374)] {
        run(&mut s, "parameters.change", json!({"name": "up_by", "expression": up_by}));
        all_are(&mut s, up_by, &[("El", was, 4)]);
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// A mirror and a pattern of an extended sheet copy it as it was built, a saved one's and a new one's,
/// and follow an edit of it. (Of the extension itself neither can be made.)
#[test]
fn copies_of_an_extended_sheet_are_as_their_source() {
    let mut s = opened("surface-extend-along-lines-0.75.0.sc");
    s.settle_recheck(true);
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[25, 0], [15, 40]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "S", "curves": ["l1"], "axis": "Z", "angle": 90, "body_name": "New"}));
    run(&mut s, "surface.extend", json!({"body": "New", "edges": [[20, 0, 20]], "mode": "natural", "distance": 10}));
    run(&mut s, "solid.mirror", json!({"plane": "YZ", "bodies": ["Cone", "New"]}));
    let copies = |s: &mut Session, what: &str, old: f64| {
        for (name, area, edges) in [("Cone (2)", old, 6), ("New (2)", cone_moved_10(), 4)] {
            let (got, has, _) = shown(s, name);
            assert!(rel(got, area) < 1e-6 && has == edges, "{what}: {name} is {got} with {has} edges, not {area} with {edges}");
        }
    };
    copies(&mut s, "mirrored", 1707.622389386878);
    run(&mut s, "timeline.edit", json!({"feature": "Grow cone", "set": {"distance": 6}}));
    copies(&mut s, "mirrored, its source edited", 1542.6981689921547);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cone", "New"], "axis": "Z", "count": 2, "angle": 180}));
    copies(&mut s, "patterned", 1707.622389386878);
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
/// next one's cannot be built: all seven were built by 0.74.0, which met the first at its middle too.
/// The later side is met at its middle, said so (round the tube of the torus that is the distance
/// all along it, and nothing is said). One face, four sides.
///
/// Natural: the areas worked out apart from the kernel, as the area under the first side's offset
/// (its points geodesics by Runge-Kutta steps) carried on along its own geodesic to the second side
/// moved one step of the surface's parameter (on the torus moved 25, at the angle it leaves the
/// meridians at: its geodesic turns back). The torus's circles moved 12 can still be offset, and an
/// offset runs on past its end straight, not round the circle: of the 2003.1814 with both circles
/// carried on that takes 0.3066 at the low one and 0.7362 at the high one.
///
/// Curvature: the wavy sheet's worked out the same way, on the surface the mode carries on past its
/// right side: the last span of the rows along x mirrored in the plane across their end, the second
/// point from the end's second derivative; past the wavy side it runs on straight, as in Natural.
/// (0.74.0's 1769.336 is 9.3 less, in Natural 3.9: it moved the right side one parameter step, 6 at its
/// middle only.)
#[test]
fn a_side_extends_after_another_step_moved_the_one_beside_it() {
    let (left, right, wave) = ([0.0, 15.0, 1.0], [40.0, 18.0, 1.0], [20.0, 5.0, 0.0]);
    let cases: [Case<'_>; 7] = [
        (wavy, "natural", 6.0, &[left, wave], 1731.5488, 2e-6),
        (wavy, "natural", 6.0, &[right, wave], 1779.7839, 2e-6),
        (wavy, "natural", 10.0, &[left, wave], 2080.7731, 2e-6),
        (torus, "natural", 12.0, &[MERIDIAN, LOW, HIGH], 2002.1386, 1e-5),
        (torus, "natural", 25.0, &[MERIDIAN, HIGH], 2283.9237, 1e-5),
        (torus, "natural", 25.0, &[MERIDIAN, LOW], 2294.3623, 1e-5),
        (wavy, "curvature", 6.0, &[right, wave], 1778.60173, 2e-6),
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

/// Two sides of [`waved`] extended Curvature in separate steps, all of which 0.75.0 built (it met
/// both at their middles, so its areas are not these). The first is moved all along, and so is the
/// later one in three cases. The near side and the step of 16 are met at their middle only and say
/// so. The near side is so because of #37096: with that fixed it is moved all along (13896.7652).
/// The areas are worked out apart from the kernel: the sheet out to the first side's offset (its points
/// geodesics by Runge-Kutta steps), and past the later side either to its offset or one step of the
/// surface's parameter, the first side running on along its geodesic. The surface is the rows
/// mirrored one by one, each join between two pieces written with one knot.
#[test]
fn a_side_extends_curvature_after_another_step_moved_the_one_beside_it() {
    let (west, east) = ([0.0, 60.0, 0.0], [100.0, 60.0, 0.5]);
    let (near, far) = ([30.0, 0.0, 0.0], [30.0, 120.0, 10.0]);
    // the distance, the sides, whether the later one is met at its middle only, the area
    let cases = [
        (5.0, [west, far], false, 13952.8303),
        (5.0, [west, near], true, 13952.3562),
        (5.0, [east, far], false, 13961.4584),
        (12.0, [east, far], false, 15833.973),
        (16.0, [east, far], true, 16964.0568),
    ];
    for (distance, sides, at_middle, want) in cases {
        let what = format!("{distance} {sides:?}");
        let mut s = waved();
        let mut said = [false; 2];
        for (side, said) in sides.iter().zip(&mut said) {
            let reply = run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [side], "mode": "curvature", "distance": distance}));
            *said = reply["warning"].as_str().is_some_and(|w| w.contains("at its middle only"));
        }
        assert_eq!(said, [false, at_middle], "{what}: which sides are met at their middle only");
        let (area, edges, _) = shown(&mut s, "Sheet");
        assert_eq!(edges, 4, "{what}");
        assert!(rel(area, want) < 1e-4, "{what}: {area}, not {want}");
        assert_eq!(s.world_state().unwrap().body("Sheet").unwrap().body.face_count(), 1, "{what}");
    }
}

/// `surface-extend-two-steps-0.74.0.sc`, saved by SolidCraft 0.74.0 (`solidcraft-cli run --save`):
/// the sheet [`wavy`], `Two`, with its left side and then its wavy one extended 6, each a step of its
/// own, and the sheet [`torus`], `One`, with a meridian extended 12. 0.74.0 met each side at its
/// middle only, and so does 0.75.0. Rebuilt and edited, both stay as saved. Then the circles beside
/// `One`'s meridian are extended, each in a step added to the saved one.
#[test]
fn sheets_extended_by_0_74_0_in_steps_stay_and_take_another_step() {
    let mut s = opened("surface-extend-two-steps-0.74.0.sc");
    let was = [("Two", 1732.5434634508729, 4), ("One", 897.0271994265449, 4)];
    all_are(&mut s, "as saved", &was);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.is_empty(), "{said}");
    for (feature, saved) in [("Left", 6), ("Side beside", 12)] {
        for distance in [5, saved] {
            run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"distance": distance}}));
        }
        all_are(&mut s, feature, &was);
    }
    let mut before = was[1].1;
    for side in [LOW, HIGH] {
        run(&mut s, "surface.extend", json!({"body": "One", "edges": [side], "mode": "natural", "distance": 12}));
        let (area, edges, _) = shown(&mut s, "One");
        assert!(area > before && edges == 4, "{side:?}: {area} after {before}, {edges} edges");
        before = area;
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
