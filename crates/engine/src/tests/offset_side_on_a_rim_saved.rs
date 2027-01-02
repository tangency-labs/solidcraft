//! Offset Face on the side of a boss whose corners lie on the rim of the disc it stands on
//! (#23150), and on a wall of a pocket that ends on a fold of the pocket's floor (#43007).

use super::*;

/// A disc of radius 50, 1 thick, with a hexagon of circumradius `r` joined 1 high on its top, its
/// first corner on the x axis.
fn boss(s: &mut Session, r: f64) {
    let h = r * 3f64.sqrt() / 2.0;
    run(s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 50, "height": 1}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 1], "normal": [0, 0, 1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Hex"}));
    run(s, "sketch.line", json!({"points": [[r, 0], [r / 2.0, h], [-r / 2.0, h], [-r, 0], [-r / 2.0, -h], [r / 2.0, -h], [r, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Hex", "distance": 1, "operation": "join"}));
}

/// The side between the first two corners of [`boss`] moved in `d`.
fn side_in(s: &mut Session, r: f64, d: f64) {
    run(s, "solid.offset_face", json!({"faces": [[0.75 * r, r * 3f64.sqrt() / 4.0, 1.5]], "distance": -d}));
}

/// The volume of [`boss`] with that side moved in `d`: the disc is π 50² and the hexagon
/// 3√3 r² / 2, each 1 thick. Its sides beside the moved one lean outward from it at 60 degrees to
/// its normal, so the strip the move takes off, `d` wide, grows from the side's length `r` by
/// d / √3 at each end: r d + d² / √3.
fn moved_in(r: f64, d: f64) -> f64 {
    let s3 = 3f64.sqrt();
    std::f64::consts::PI * 2500.0 + 1.5 * s3 * r * r - (r * d + d * d / s3)
}

/// The only body's volume and number of faces.
fn disc(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
}

/// With the corners on the rim the disc's top is six pieces that meet only at the corners. A side
/// moved in runs the pieces beside it and beyond it into one: 4 pieces, so with the 6 sides, the
/// boss's top, the wall and the bottom, 13 faces. Before, this was refused. A boss a little inside
/// the rim has one ring of top, 10 faces, and builds as before.
#[test]
fn a_side_of_a_boss_with_its_corners_on_the_rim_moves_in() {
    for (r, d, faces) in [(50.0, 1.0, 13), (50.0, 4.0, 13), (45.0, 4.0, 10)] {
        let mut s = Session::default();
        boss(&mut s, r);
        side_in(&mut s, r, d);
        let (volume, count) = disc(&mut s);
        let want = moved_in(r, d);
        assert!(rel(volume, want) < 1e-6 && count == faces, "{r} moved in {d}: {volume} with {count} faces, against {want}");
        let state = s.model.state();
        let b = &state.body("Body1").unwrap().body;
        assert_eq!(b.shell_count(), 1);
        assert!(b.validity().is_empty(), "{r} moved in {d}: {:?}", b.validity());
    }
}

/// A pentagon boss 1.65 high with its corners on the rim of the disc under it (radius R, 1.26
/// thick), one side moved in d: SolidCraft 0.70.0 builds it, and it keeps building. The disc is
/// π R² 1.26 and the boss 1.65 (A - L d + d² (cot β + cot γ) / 2): A is the pentagon's area
/// (shoelace), L the moved side and β, γ the pentagon's angles at its ends, as the sides beside
/// it keep their lines and the side left is L - d (cot β + cot γ) long. 7351.3350 mm³ at d = 3.
#[test]
fn a_five_sided_boss_on_the_rim_keeps_building_with_its_side_moved_in() {
    let r = 31.01495054163403_f64;
    let p: [[f64; 2]; 5] = [
        [-2.5890455106869528, -30.906698310295077],
        [25.61689757437296, -17.484327718390823],
        [24.228669590752393, 19.36230169587684],
        [-15.152978517986657, 27.061308156359324],
        [-29.722039687939617, -8.861575135863106],
    ];
    let [a, b, c, d_, e] = p;
    let area: f64 = [(a, b), (b, c), (c, d_), (d_, e), (e, a)].iter().map(|(u, v)| (u[0] * v[1] - v[0] * u[1]) / 2.0).sum();
    // the cotangent of the angle at `at` between the lines to `one` and `other`
    let cot = |at: [f64; 2], one: [f64; 2], other: [f64; 2]| {
        let (u, v) = ([one[0] - at[0], one[1] - at[1]], [other[0] - at[0], other[1] - at[1]]);
        (u[0] * v[0] + u[1] * v[1]) / (u[0] * v[1] - u[1] * v[0]).abs()
    };
    let (along, across) = (d_[0] - c[0], d_[1] - c[1]);
    let length = (along * along + across * across).sqrt();
    let cots = cot(c, b, d_) + cot(d_, c, e);
    for d in [2.0, 3.0, 4.0, 6.0] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, -1.26], "radius": r, "height": 1.26, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}),
        );
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": p, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 1.65, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.offset_face", json!({"faces": [[4.537845536382868, 23.211804926118084, 0.825]], "distance": -d}));
        let (volume, faces) = disc(&mut s);
        let want = std::f64::consts::PI * r * r * 1.26 + 1.65 * (area - length * d + d * d / 2.0 * cots);
        assert!(rel(volume, want) < 1e-6 && faces == 11, "moved in {d}: {volume} with {faces} faces, against {want}");
    }
}

/// `offset-corner-on-the-rim-0.69.0.sc`, saved by SolidCraft 0.69.0: the disc under that boss was
/// given radius 55, its side moved in 4, and the radius then set to 50, where 0.69.0 refused the
/// Offset Face and kept the boss unmoved: π 50² + 3√3 50² / 2. This build moves the side, so the
/// design is opened as saved, the rebuild says so and shows the side moved, and Undo shows it as
/// saved.
#[test]
fn a_side_moved_at_the_rim_that_0_69_0_refused_is_shown_moved_and_undo_shows_it_as_saved() {
    let saved_volume = std::f64::consts::PI * 2500.0 + 1.5 * 3f64.sqrt() * 2500.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-corner-on-the-rim-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "shown as 0.69.0 saved it at first");
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Body1");
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "Undo: as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    let want = moved_in(50.0, 4.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "rebuilt: {} vs {want}", volume(&mut s));
}

/// The outline of [`folded_pocket`]. Its second side, (10, 0) to (14.21505, -16.54401), is the wall moved.
const POCKET: [[f64; 2]; 5] = [[0.0, 0.0], [10.0, 0.0], [14.21505, -16.54401], [15.52242, 22.5], [0.0, 22.5]];
/// The level direction in which the pocket's floor falls and rises, square to its fold through (10, 0).
const ALONG_FLOOR: [f64; 2] = [0.989920225, 0.141626087];
/// The same of its roof, whose fold touches the pocket only at the corner (15.52242, 22.5).
const ALONG_ROOF: [f64; 2] = [0.548736486, 0.835995376];

/// Block W with a closed pocket P inside: [`POCKET`] between a folded roof and a folded floor.
/// `side` is 1 as made, -1 mirrored in x.
fn folded_pocket(s: &mut Session, side: f64) {
    let outline = POCKET.map(|[x, y]| [side * x, y]);
    run(s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(s, "sketch.line", json!({"points": outline, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Outline", "distance": 480, "direction": "symmetric", "operation": "new", "body_name": "P"}));
    let roof = [[-150.0, -15.0525], [0.0, 30.0], [150.0, 38.3685], [150.0, -450.0], [-150.0, -450.0]];
    let floor = [[-150.0, -41.8785], [0.0, 0.0], [150.0, 13.713], [150.0, 450.0], [-150.0, 450.0]];
    for (name, [x, y], [ux, uy], profile) in [("T", POCKET[3], ALONG_ROOF, roof), ("B", POCKET[1], ALONG_FLOOR, floor)] {
        let plane = json!({"origin": [side * x, y, 0], "x_dir": [side * ux, uy, 0], "y_dir": [0, 0, 1]});
        run(s, "sketch.create", json!({"plane": plane, "name": name}));
        run(s, "sketch.line", json!({"points": profile, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": name, "distance": 450, "direction": "symmetric", "operation": "intersect", "targets": ["P"]}));
    }
    let corner = [if side > 0.0 { -10.0 } else { -25.52242 }, -26.54401, -125.0];
    run(s, "solid.box", json!({"length": 35.52242, "width": 59.04401, "height": 300, "corner": corner, "operation": "new", "body_name": "W"}));
    run(s, "solid.combine", json!({"target": "W", "tools": ["P"], "operation": "cut"}));
}

/// The integral over the polygon `p`, anticlockwise, of a height linear in x and y: over each
/// triangle of its fan the area times the mean of the three corners' heights.
fn integral(p: &[[f64; 2]], height: &dyn Fn([f64; 2]) -> f64) -> f64 {
    let [first, rest @ ..] = p else { return 0.0 };
    let triangle = |b: [f64; 2], c: [f64; 2]| {
        let double = (b[0] - first[0]) * (c[1] - first[1]) - (b[1] - first[1]) * (c[0] - first[0]);
        double / 2.0 * (height(*first) + height(b) + height(c)) / 3.0
    };
    rest.iter().zip(rest.iter().skip(1)).map(|(&b, &c)| triangle(b, c)).sum()
}

/// The part of the convex polygon `p` where `keep`, linear in x and y, is not negative.
fn part(p: &[[f64; 2]], keep: &dyn Fn([f64; 2]) -> f64) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for (&a, &b) in p.iter().zip(p.iter().cycle().skip(1)) {
        let (at_a, at_b) = (keep(a), keep(b));
        if at_a >= 0.0 {
            out.push(a);
        }
        if at_a * at_b < 0.0 {
            let t = at_a / (at_a - at_b);
            out.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
        }
    }
    out
}

/// The volume of [`folded_pocket`] with its wall moved `d` into the pocket, from the planes alone.
///
/// The wall's line n·p = n·(10, 0) + d, n = (16.54401, 4.21505) / 17.07255, meets y = 0 in
/// q = (10 + d / n_x, 0) and the line of the side from (14.21505, -16.54401) to (15.52242, 22.5) in
/// r, so the outline is (0, 0), q, r, (15.52242, 22.5), (0, 22.5). It bends inwards at q, so it is
/// cut along y = 0 into two convex pieces. Over it stands the roof 30 + (45.0525 / 150) w, w the
/// distance along [`ALONG_ROOF`] from (15.52242, 22.5): w < 0 all over the pocket, so it is one plane.
/// Under it lies the floor (41.8785 / 150) u for u < 0 and (13.713 / 150) u for u > 0, u the distance
/// along [`ALONG_FLOOR`] from (10, 0): the fold keeps its line. Linear heights integrate exactly.
///
/// For d = 1.01685: q = (11.04933, 0), r = (14.33694, -12.90381), the outline's area is
/// 364.77773, the roof integrates to 9372.33462 and the floor to -221.57516 + 53.81388, so the
/// pocket holds 9540.09589 and W the box's 35.52242 x 59.04401 x 300 = 629215.83651 less that:
/// 619675.74062 mm³. Unmoved it is 619338.06463.
fn folded_pocket_volume(d: f64) -> f64 {
    let [origin, a, b, c, e] = POCKET;
    let (along, side) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
    let length = (along[0] * along[0] + along[1] * along[1]).sqrt();
    let n = [-along[1] / length, along[0] / length];
    let q = [a[0] + d / n[0], 0.0];
    // r = b + t side, where n·(r - a) = d; n·(b - a) = 0
    let t = d / (n[0] * side[0] + n[1] * side[1]);
    let r = [b[0] + t * side[0], b[1] + t * side[1]];
    // where that side crosses y = 0
    let t = -b[1] / side[1];
    let m = [b[0] + t * side[0], 0.0];
    let u = |p: [f64; 2]| (p[0] - a[0]) * ALONG_FLOOR[0] + (p[1] - a[1]) * ALONG_FLOOR[1];
    let roof = |p: [f64; 2]| 30.0 + 45.0525 / 150.0 * ((p[0] - c[0]) * ALONG_ROOF[0] + (p[1] - c[1]) * ALONG_ROOF[1]);
    let mut pocket = 0.0;
    for piece in [vec![origin, m, c, e], vec![q, r, m]] {
        pocket += integral(&piece, &roof);
        pocket -= integral(&part(&piece, &|p| -u(p)), &|p| 41.8785 / 150.0 * u(p));
        pocket -= integral(&part(&piece, &u), &|p| 13.713 / 150.0 * u(p));
    }
    35.52242 * 59.04401 * 300.0 - pocket
}

/// #43007: a wall of a pocket starts where the fold of the pocket's floor meets the wall beside
/// it, at (10, 0). Moved into the pocket it draws that other wall on over the fold and ends on the
/// floor's far half alone, so it needs no edge on the near half: built, not refused. The other way
/// (d < 0) it takes in floor on both sides of the fold and needs an edge on each half, and at
/// d = 3 its plane no longer meets the fold inside the pocket: there it is built right or refused
/// and the body kept, never wrong. The other way for the four planes to meet at that corner differs
/// by the wedge between them, 0.32 mm³ at d = ±1.01685, so the volumes are held to 0.001.
/// The mirrored pocket's wall is refused at every distance without this check too, and so may be
/// refused here: there only a wrong volume is a fault.
#[test]
fn a_pocket_wall_moves_in_where_the_wall_beside_it_runs_over_the_floors_fold() {
    assert!((folded_pocket_volume(0.0) - 619_338.064_63).abs() < 1e-4);
    assert!((folded_pocket_volume(1.01685) - 619_675.740_62).abs() < 1e-4);
    let mut wrong = Vec::new();
    for side in [1.0, -1.0] {
        for (d, must_build) in [(1.01685, side > 0.0), (3.0, false), (-1.0, false), (-1.01685, false)] {
            let row = format!("side {side}, moved {d}");
            let mut s = Session::default();
            folded_pocket(&mut s, side);
            let before = disc(&mut s).0;
            if (before - folded_pocket_volume(0.0)).abs() > 1e-3 {
                wrong.push(format!("{row}: {before} before the move"));
                continue;
            }
            let wall = [side * 12.107525, -8.272005, 10.897114];
            let want = match s.execute("solid.offset_face", &json!({"body": "W", "faces": [wall], "distance": d})) {
                Ok(_) => folded_pocket_volume(d),
                Err(e) => {
                    if must_build {
                        wrong.push(format!("{row}: refused: {e}"));
                    }
                    folded_pocket_volume(0.0)
                }
            };
            let got = disc(&mut s).0;
            if (got - want).abs() > 1e-3 {
                wrong.push(format!("{row}: {got}, against {want}"));
            }
            let state = s.model.state();
            let faults = state.body("W").unwrap().body.validity();
            if !faults.is_empty() {
                wrong.push(format!("{row}: {faults:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
