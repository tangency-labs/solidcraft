use super::*;
use solidcraft_math::det::DetMath;

/// #39608: `offset-crease-at-a-corner-0.71.0.sc`, saved by SolidCraft 0.71.0. Its walls y = 0 (x < 20)
/// and y = -(x - 20) / 2 meet in an inside corner at x = 20, where both end faces change slope: the
/// lower one from 0.4 to -0.2 about z = 0, the upper one from -0.2 to 0.7 about z = 40; its back is
/// y = 30. The first wall is moved out 1.5 by Offset Face, which takes the corner to x = 23.
///
/// At `t = x - 20` the part is `40 - 0.6 t` high before the creases and `40 + 0.9 t` after them.
/// - Before the move: 30 deep over t -20..0 is `30 * 20 * 46 = 27600`; `30 + t / 2` deep over 0..20 is
///   `24000 + (20 + 27) * 200 + 0.45 * 8000 / 3 = 34600`. Together 62200.
/// - The move adds 1.5 over -20..0, `1.5 * 20 * 46 = 1380`, and `1.5 - t / 2` over 0..3,
///   `40 * 2.25 + 0.9 * 2.25 = 92.025`. Together 63672.025.
///
/// 0.71.0 let one sloped face run on past its crease, 2.025 mm³ too little, with no message. The
/// design opens with the body as it was saved, says that it came out differently, and Undo shows it.
#[test]
fn a_wall_moved_beside_a_crease_by_0_71_0_is_kept_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-crease-at-a-corner-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 63_670.0) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), 63_670.0) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), 63_672.025) < 1e-9, "rebuilt: {}", volume(&mut s));
}

/// The issue's own part (#39608): walls y = 0 and y = -6.92 (x - 19.714) / 24.117 in front, y = 40
/// behind, x from 0 to 43.831, the end faces folded at x = 19.714, the corner rounded 0.347 and the
/// first wall moved out 1.716.
///
/// By hand: at `t = x - 19.714` the part is `H + (g - 1) t` high before the fold and `H + t` after
/// it, with `H` = 27.879138258 and `g` = 109.857 / 219.714 the upper face's slope there. The walls meet at
/// `t = 1.716 / s` with `s` = 6.92 / 24.117, past the fold. Depth times height is quadratic in x
/// between the fold and that corner, so Simpson's rule on each piece is exact. The round adds the
/// area between the walls and its arc times the height over that area's centroid: with `h` half the
/// angle the walls turn by, the kite between the corner, the arc's ends and its centre less the
/// sector is `r² (tan h - h)`, with the moment `r³ (tan h (cos h + 1 / cos h) - 2 sin h) / 3` about
/// the centre. 0.71.0 gave 20.46 mm³ too little, with no message.
///
/// The same wall is moved in and out by other lengths with the corner left sharp.
#[test]
fn a_wall_beside_a_rounded_corner_moves_and_the_fold_stays() {
    wall_moves(0.347, 1.716);
    for d in [-2.0, -0.5, -0.1, -0.03, -0.01, 0.1, 1.037, 3.0] {
        wall_moves(0.0, d);
    }
}

/// The issue's part with its corner rounded `r` (0: sharp), its first wall moved out `d`.
fn wall_moves(r: f64, d: f64) {
    let (fold, high) = (19.714, 27.879_138_258);
    let (far, left) = (43.831, -81.977_861_742);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0, "name": "Plan"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [fold, 0], [far, -6.92], [far, 40], [0, 40]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let block = json!({"sketch": "Plan", "profiles": "all", "distance": 1200, "direction": "symmetric", "operation": "new", "body_name": "Block"});
    run(&mut s, "solid.extrude", block);
    let side = json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Side"});
    run(&mut s, "sketch.create", side);
    let outline = json!([[-200, -219.714], [fold, 0], [200, -180.286], [200, high], [fold, high], [-200, left]]);
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let cut = json!({"sketch": "Side", "profiles": "all", "distance": 900, "direction": "symmetric", "operation": "new", "body_name": "Cut"});
    run(&mut s, "solid.extrude", cut);
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Cut"], "operation": "intersect", "keep_tools": false}));
    let middle = high / 2.0;
    if r > 0.0 {
        run(&mut s, "solid.fillet", json!({"edges": [[fold, 0, middle]], "radius": r}));
    }
    run(&mut s, "solid.offset_face", json!({"faces": [[fold / 2.0, 0, middle]], "distance": d}));

    let slope: f64 = 6.92 / (far - fold);
    let rise = (high - left) / (200.0 + fold);
    let height = |t: f64| high + if t < 0.0 { (rise - 1.0) * t } else { t };
    let section = |t: f64| (40.0 + f64::max(d, slope * t)) * height(t);
    let piece = |a: f64, b: f64| (b - a) / 6.0 * (section(a) + 4.0 * section((a + b) / 2.0) + section(b));
    let corner = d / slope;
    let (first, last) = (f64::min(0.0, corner), f64::max(0.0, corner));
    let walls = piece(-fold, first) + piece(first, last) + piece(last, far - fold);
    let h = slope.det_atan() / 2.0;
    let area = r * r * (h.det_tan() - h);
    let moment = r * r * r * (h.det_tan() * (h.det_cos() + 1.0 / h.det_cos()) - 2.0 * h.det_sin()) / 3.0;
    let round = if r > 0.0 { area * height(corner - (r / h.det_cos() - moment / area) * h.det_sin()) } else { 0.0 };
    let want = walls + round;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-8, "{r} {d}: {got}, not {want}");
}

/// A step with a round top beside a step across the corner: over x < 0 and y > 0 the lower block's
/// top is an arc from (0, 0) to (-10, 10 `rise`), `bow` under the straight line half way, and the
/// upper block over y < 0 stands on that arc and falls by `fall` to x = 10. The step moves in by `d`:
/// its arc keeps its centre, so the volume falls by 10 mm times the area between the two arcs over
/// -10 < x < 0. A round face stands at the corner as its tangent plane; skipped, the corner was taken
/// for a fold and the move refused.
#[test]
fn a_round_step_beside_a_step_across_the_corner_moves() {
    // the area under the circle of radius `r` about `c`, on its lower side, over -10 < x < 0
    let under = |c: [f64; 2], r: f64| {
        let part = |x: f64| {
            let x = x - c[0];
            (x * (r * r - x * x).sqrt() + r * r * (x / r).det_asin()) / 2.0
        };
        10.0 * c[1] - (part(0.0) - part(-10.0))
    };
    for (rise, bow, fall) in [(0.5, 0.1, 3.0), (0.5, 0.1, 0.0), (0.8, 0.05, 3.0), (0.8, 0.05, 5.0), (0.8, 0.05, 0.0)] {
        // the circle through (0, 0), `mid` and `end`
        let (mid, end) = ([-5.0, 5.0 * rise - bow], [-10.0, 10.0 * rise]);
        let square = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
        let twice = 2.0 * (mid[0] * end[1] - mid[1] * end[0]);
        let centre = [(square(mid) * end[1] - square(end) * mid[1]) / twice, (mid[0] * square(end) - end[0] * square(mid)) / twice];
        let radius = square(centre).sqrt();
        let mut s = Session::default();
        let blocks = [
            ("Low", json!([[0, 0], [0, -20], [-10, -20], end]), [-10, 20]),
            ("High", json!([[0, 0], [10, -fall], [10, 20], [-10, 20], end]), [-10, 10]),
        ];
        for (name, rest, [y, width]) in blocks {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": name}));
            run(&mut s, "sketch.arc.three_point", json!({"start": end, "through": mid, "end": [0, 0]}));
            run(&mut s, "sketch.line", json!({"points": rest}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 100, "direction": "symmetric", "operation": "new", "body_name": name}));
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-30, y, -40], "length": 60, "width": width, "height": 80, "operation": "new", "body_name": "Between"}),
            );
            run(&mut s, "solid.combine", json!({"target": name, "tools": ["Between"], "operation": "intersect", "keep_tools": false}));
        }
        run(&mut s, "solid.combine", json!({"target": "Low", "tools": ["High"], "operation": "join", "keep_tools": false}));
        let before = volume(&mut s);
        for d in [0.1, 0.5, 1.0] {
            let mut s = s.scratch();
            let what = format!("rise {rise}, fall {fall}, in {d}");
            s.execute("solid.offset_face", &json!({"faces": [[mid[0], 5, mid[1]]], "distance": -d})).unwrap_or_else(|e| panic!("{what}: {e}"));
            let want = before - 10.0 * (under(centre, radius) - under(centre, radius + d));
            let got = volume(&mut s);
            assert!(rel(got, want) < 1e-7, "{what}: {got}, not {want}");
        }
    }
}

/// The integral of `f` from `a` to `b`, by Gauss's rule of four points on eight pieces.
fn integral(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let step = (b - a) / 16.0;
    let points = [(0.339_981_043_584_856_3, 0.652_145_154_862_546_1), (0.861_136_311_594_052_6, 0.347_854_845_137_453_9)];
    (0..8)
        .map(|i| a + step * (2.0 * f64::from(i) + 1.0))
        .flat_map(|middle| points.map(|(at, weight)| weight * (f(middle - at * step) + f(middle + at * step))))
        .sum::<f64>()
        * step
}

/// A plane sketch looked at along y, with x to the right and z up.
fn seen_from_the_front(s: &mut Session, name: &str) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": name}));
}

/// The step of [`a_round_step_beside_a_step_across_the_corner_moves`] with other tops, all through
/// (0, 0, 0) and rising towards -x: a cylinder and a cone about an axis along y, bulging up and
/// down, and a spline. `make` adds the step, -10 < x < 0 and 0 < y < 10, as body "Low"; `lost` is
/// what the part loses when its face at `pick` moves in by the first number, where the upper block
/// falls by the second to x = 10.
fn a_step_moves(what: &str, make: impl Fn(&mut Session), pick: [f64; 3], lost: impl Fn(f64, f64) -> f64) {
    for fall in [3.0, 0.0] {
        let mut s = Session::default();
        seen_from_the_front(&mut s, "High");
        run(&mut s, "sketch.line", json!({"points": [[-10, -20], [0, -20], [0, 0], [10, -fall], [10, 20], [-10, 20]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "High", "distance": 100, "direction": "symmetric", "operation": "new", "body_name": "High"}));
        let between = json!({"corner": [-30, -10, -40], "length": 60, "width": 10, "height": 80, "operation": "new", "body_name": "Between"});
        run(&mut s, "solid.box", between);
        run(&mut s, "solid.combine", json!({"target": "High", "tools": ["Between"], "operation": "intersect", "keep_tools": false}));
        make(&mut s);
        run(&mut s, "solid.combine", json!({"target": "Low", "tools": ["High"], "operation": "join", "keep_tools": false}));
        let before = volume(&mut s);
        for d in [0.1, 0.5, 1.0, -0.5] {
            let mut s = s.scratch();
            let what = format!("{what}, fall {fall}, in {d}");
            s.execute("solid.offset_face", &json!({"faces": [pick], "distance": -d})).unwrap_or_else(|e| panic!("{what}: {e}"));
            let (got, want) = (volume(&mut s), before - lost(d, fall));
            assert!(rel(got, want) < 1e-7, "{what}: {got}, not {want}");
        }
    }
}

/// A cylinder (`taper` 0) or a cone: its radius is 60 at y = 0 and grows by `taper` per mm. Moved in
/// by `d` it is one about the same axis, its radius `d sqrt(1 + taper²)` less where the top bulges up
/// (`side` 1) and more where it bulges down (-1).
#[test]
fn a_step_with_a_cylinder_or_a_cone_for_a_top_moves() {
    for (side, taper) in [(1.0, 0.0), (-1.0, 0.0), (1.0, 0.1), (-1.0, -0.2)] {
        // the slope at the corner is -0.5
        let deep = 60.0 / 1.25_f64.sqrt();
        let (x0, z0) = (-0.5 * side * deep, -side * deep);
        let top = |x: f64, y: f64, less: f64| {
            let radius = 60.0 + taper * y - side * less;
            z0 + side * (radius * radius - (x - x0) * (x - x0)).sqrt()
        };
        let make = |s: &mut Session| {
            run(s, "solid.box", json!({"corner": [-10, 0, -20], "length": 10, "width": 10, "height": 40, "operation": "new", "body_name": "Low"}));
            let (radius, end) = (60.0 - 5.0 * taper, 60.0 + 15.0 * taper);
            let round = json!({"base": [x0, -5, z0], "axis": [0, 1, 0], "radius": radius, "height": 20, "operation": "new", "body_name": "Round"});
            if taper == 0.0 {
                run(s, "solid.cylinder", round);
            } else {
                let mut cone = round;
                cone["top_radius"] = json!(end);
                run(s, "solid.cone", cone);
            }
            let operation = if side > 0.0 { "intersect" } else { "cut" };
            run(s, "solid.combine", json!({"target": "Low", "tools": ["Round"], "operation": operation, "keep_tools": false}));
        };
        let lost = |d: f64, _: f64| {
            let less = d * (1.0 + taper * taper).sqrt();
            integral(0.0, 10.0, |y| integral(-10.0, 0.0, |x| top(x, y, 0.0) - top(x, y, less)))
        };
        a_step_moves(&format!("side {side}, taper {taper}"), make, [-5.0, 5.0, top(-5.0, 5.0, 0.0)], lost);
    }
}

/// The spline is `z = -x / 2 + x² / 100 + x³ / 2000` over -14 < x < 4, by its four control points.
/// The upper block's wall y = 0 moves, over the spline and past the corner; the spline itself can't
/// be moved there.
#[test]
fn a_wall_over_a_step_with_a_spline_for_a_top_moves() {
    let height = |x: f64| x * (-0.5 + x * (0.01 + x * 0.0005));
    let polar = |a: f64, b: f64, c: f64| -0.5 * (a + b + c) / 3.0 + 0.01 * (a * b + b * c + c * a) / 3.0 + 0.0005 * a * b * c;
    let (l, r) = (-14.0, 4.0);
    let control = json!([[l, height(l)], [-8, polar(l, l, r)], [-2, polar(l, r, r)], [r, height(r)]]);
    let make = |s: &mut Session| {
        seen_from_the_front(s, "Low");
        run(s, "sketch.spline.control_point", json!({"points": control, "degree": 3}));
        run(s, "sketch.line", json!({"points": [[r, height(r)], [r, -20], [l, -20], [l, height(l)]]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Low", "distance": 100, "direction": "symmetric", "operation": "new", "body_name": "Low"}));
        let between = json!({"corner": [-10, 0, -40], "length": 10, "width": 10, "height": 80, "operation": "new", "body_name": "Between"});
        run(s, "solid.box", between);
        run(s, "solid.combine", json!({"target": "Low", "tools": ["Between"], "operation": "intersect", "keep_tools": false}));
    };
    let lost = |d: f64, fall: f64| d * (integral(-10.0, 0.0, |x| 20.0 - height(x)) + integral(0.0, 10.0, |x| 20.0 + fall * x / 10.0));
    a_step_moves("spline", make, [5.0, 0.0, 10.0], lost);
}

/// Half of a folded top or bottom, from the fold at x = 20: its height and slope there, and its
/// radius, 0 where it is flat and less than 0 where it bulges up.
#[derive(Clone, Copy)]
struct Half(f64, f64, f64);

impl Half {
    fn at(self, x: f64) -> f64 {
        let Half(z, slope, r) = self;
        if r == 0.0 {
            return z + slope * (x - 20.0);
        }
        let long = (1.0 + slope * slope).sqrt();
        let (x0, z0) = (20.0 - r * slope / long, z + r / long);
        z0 - (r * r - (x - x0) * (x - x0)).sqrt().copysign(r)
    }

    fn draw(self, s: &mut Session, from: f64, to: f64) {
        let [a, b, c] = [from, (from + to) / 2.0, to].map(|x| [x, self.at(x)]);
        if self.2 == 0.0 {
            run(s, "sketch.line", json!({"points": [a, c]}));
        } else {
            run(s, "sketch.arc.three_point", json!({"start": a, "through": b, "end": c}));
        }
    }
}

/// A folded slab: walls y = 0 (x < 20) and y = `m` (x - 20) in front, y = 30 behind, x from 0 to 40,
/// between the halves `down` and `up`, which meet at x = 20.
fn folded(m: f64, up: [Half; 2], down: [Half; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plan"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [40, 20.0 * m], [40, 30], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plan", "distance": 400, "direction": "symmetric", "operation": "new", "body_name": "Block"}));
    seen_from_the_front(&mut s, "Side");
    for [left, right] in [up, down] {
        left.draw(&mut s, -6.0, 20.0);
        right.draw(&mut s, 20.0, 46.0);
    }
    for (x, k) in [(-6.0, 0), (46.0, 1)] {
        run(&mut s, "sketch.line", json!({"points": [[x, down[k].at(x)], [x, up[k].at(x)]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let slab = json!({"sketch": "Side", "profiles": "all", "distance": 300, "direction": "symmetric", "operation": "new", "body_name": "Slab"});
    run(&mut s, "solid.extrude", slab);
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Slab"], "operation": "intersect", "keep_tools": false}));
    s
}

/// Folds with round faces beside them still stay: walls y = 0 (x < 20) and y = `m` (x - 20) in front,
/// y = 30 behind, x from 0 to 40, and a top and a bottom folded at x = 20 with a round face on one
/// side of the fold or on both. Either wall moves, out and in, past the fold and back from it. The
/// corner has two convex and two concave edges; read as a convex one, it was split between the wrong
/// two faces, and one half of the top ran on past its fold.
///
/// Depth times height is integrated from 0 to the fold, to the corner and to 40.
#[test]
fn a_wall_beside_a_fold_with_a_round_side_moves_and_the_fold_stays() {
    let parts: [(f64, [Half; 2], [Half; 2], &[f64]); 5] = [
        (-0.447, [Half(30.82, -0.457, 325.0), Half(30.82, -0.206, 289.3)], [Half(0.0, 0.059, 0.0), Half(0.0, -0.299, 0.0)], &[1.1825]),
        (-0.431, [Half(37.03, -0.769, 0.0), Half(37.03, 0.965, 0.0)], [Half(0.0, 0.248, 0.0), Half(0.0, -0.651, -3251.5)], &[0.2966]),
        (-0.5, [Half(30.0, -0.4, -200.0), Half(30.0, 0.1, 0.0)], [Half(0.0, 0.0, 0.0), Half(0.0, 0.0, 0.0)], &[0.7]),
        (-0.5, [Half(30.0, 0.1, 0.0), Half(30.0, 0.5, 250.0)], [Half(0.0, 0.2, 0.0), Half(0.0, -0.1, 300.0)], &[0.7]),
        (-0.623, [Half(39.39, -0.27, 1214.3), Half(39.39, -0.078, 489.4)], [Half(0.0, -0.071, -90.6), Half(0.0, -0.286, 2039.7)], &[0.1]),
    ];
    for (i, (m, up, down, sizes)) in parts.into_iter().enumerate() {
        let s = folded(m, up, down);
        let side = |x: f64| usize::from(x > 20.0);
        let height = |x: f64| up[side(x)].at(x) - down[side(x)].at(x);
        let middle = |x: f64| (up[side(x)].at(x) + down[side(x)].at(x)) / 2.0;
        for first in [true, false] {
            for d in sizes.iter().flat_map(|&d| [d, -d]) {
                // the walls moved out by `d1` and, measured along y, by `d2`
                let (d1, d2) = if first { (d, 0.0) } else { (0.0, d * (1.0 + m * m).sqrt()) };
                let corner = 20.0 + (d2 - d1) / m;
                let section = |x: f64| (30.0 - f64::min(-d1, m * (x - 20.0) - d2)) * height(x);
                let (a, b) = (f64::min(corner, 20.0), f64::max(corner, 20.0));
                let want = integral(0.0, a, section) + integral(a, b, section) + integral(b, 40.0, section);
                let pick = if first { [10.0, 0.0, middle(10.0)] } else { [30.0, 10.0 * m, middle(30.0)] };
                let mut s = s.scratch();
                let what = format!("part {i}, first wall {first}, {d}");
                s.execute("solid.offset_face", &json!({"faces": [pick], "distance": d})).unwrap_or_else(|e| panic!("{what}: {e}"));
                let got = volume(&mut s);
                assert!(rel(got, want) < 1e-7, "{what}: {got}, not {want}");
            }
        }
    }
}

/// A wall moved past the far end of the wall beside it swallows that wall, and with it the corner:
/// what is left is one flat front, under the same fold. Either wall does it, with a level bottom
/// and with a folded one, by a little more than it takes and by far more.
#[test]
fn a_wall_moved_past_the_whole_of_the_wall_beside_it_leaves_one_front() {
    let flat = |a: f64, b: f64, z: f64| [Half(z, a, 0.0), Half(z, b, 0.0)];
    let parts: [(f64, [Half; 2], [Half; 2], bool, &[f64]); 5] = [
        (-0.2, flat(-0.3, 0.0, 30.0), flat(0.0, 0.0, 0.0), true, &[4.5, 5.0, 20.0]),
        (-0.3, flat(-0.3, 0.0, 30.0), flat(0.2, -0.2, 0.0), true, &[6.5, 8.0]),
        (-0.2, flat(0.0, 0.3, 30.0), flat(0.0, 0.0, 0.0), false, &[4.0, 4.5, 20.0]),
        (-0.5, flat(0.0, 0.3, 30.0), flat(-0.2, 0.1, 0.0), false, &[9.5, 11.0]),
        (-0.5, flat(-0.1, 0.4, 30.0), flat(0.2, -0.2, 0.0), false, &[9.5, 11.0]),
    ];
    for (i, (m, up, down, first, moves)) in parts.into_iter().enumerate() {
        let s = folded(m, up, down);
        let side = |x: f64| usize::from(x > 20.0);
        let height = |x: f64| up[side(x)].at(x) - down[side(x)].at(x);
        let middle = |x: f64| (up[side(x)].at(x) + down[side(x)].at(x)) / 2.0;
        for &d in moves {
            // the one front there is: the first wall's at y = -d, or the second's all the way along
            let depth = |x: f64| if first { 30.0 + d } else { 30.0 - m * (x - 20.0) + d * (1.0 + m * m).sqrt() };
            let want = integral(0.0, 20.0, |x| depth(x) * height(x)) + integral(20.0, 40.0, |x| depth(x) * height(x));
            let pick = if first { [10.0, 0.0, middle(10.0)] } else { [30.0, 10.0 * m, middle(30.0)] };
            let mut s = s.scratch();
            let what = format!("part {i}, {d}");
            s.execute("solid.offset_face", &json!({"faces": [pick], "distance": d})).unwrap_or_else(|e| panic!("{what}: {e}"));
            let got = volume(&mut s);
            assert!(rel(got, want) < 1e-7, "{what}: {got}, not {want}");
            assert!(i != 0 || d != 5.0 || rel(want, 44_100.0) < 1e-12, "{want}");
        }
    }
}

/// A wall drafted so far back at its top that the wall beside it, carried on, lies before it there
/// loses its whole edge with the top: that draft is refused, naming the edge, or right. It built a
/// body up to 620 mm³ too small without a word (#39608).
#[test]
fn a_wall_drafted_behind_the_whole_of_the_wall_beside_it_is_refused_or_right() {
    let level = [Half(0.0, 0.0, 0.0); 2];
    // the last two keep a piece of the edge, and have to build
    let parts: [(f64, [Half; 2], [Half; 2], f64, f64, bool); 5] = [
        (-0.19994, [Half(23.1115, -0.933, -320.6), Half(23.1115, 0.317, -368.1)], level, 5.86, 13.93, true),
        (-0.263, [Half(16.17, -0.344, 211.3), Half(16.17, 0.087, -154.5)], level, 6.49, 21.61, true),
        (-0.22366, [Half(44.443, 0.118, 391.1), Half(44.443, -0.153, 283.6)], [Half(0.0, 0.109, -250.1), Half(0.0, 0.072, 0.0)], 7.67, 7.88, true),
        (-0.377, [Half(22.97, -0.349, 0.0), Half(22.97, 0.323, -319.5)], level, 6.84, 5.91, false),
        (-0.334, [Half(38.79, 0.064, 0.0), Half(38.79, 0.207, -378.8)], [Half(0.0, -0.566, 156.9), Half(0.0, -0.376, 0.0)], 10.53, 13.44, false),
    ];
    for (i, (m, up, down, neutral, angle, gone)) in parts.into_iter().enumerate() {
        let mut s = folded(m, up, down);
        let slope = angle.to_radians().det_tan();
        // the front is the nearer of the drafted wall and the other one, y = `w`, which cross at `z`
        let section = |x: f64| {
            let half = usize::from(x > 20.0);
            let (lo, hi, w) = (down[half].at(x), up[half].at(x), m * (x - 20.0));
            let z = (neutral + w / slope).clamp(lo, hi);
            let drafted = slope * ((z - neutral) * (z - neutral) - (lo - neutral) * (lo - neutral)) / 2.0;
            30.0 * (hi - lo) - drafted - w * (hi - z)
        };
        let want: f64 = (0..160).map(|k| integral(f64::from(k) / 4.0, f64::from(k + 1) / 4.0, section)).sum();
        let pick = [10.0, 0.0, (up[0].at(10.0) + down[0].at(10.0)) / 2.0];
        let draft = json!({"faces": [pick], "neutral": {"origin": [0, 0, neutral], "normal": [0, 0, 1]}, "angle": angle});
        match s.execute("solid.draft", &draft) {
            Ok(_) => {
                let got = volume(&mut s);
                assert!((got - want).abs() < 2e-3, "part {i}, {angle}: {got}, not {want}");
            }
            Err(e) => assert!(gone && e.to_string().contains("closes to nothing"), "part {i}, {angle}: {e}"),
        }
    }
}

/// A wall moved beside a bottom that folds by less than half a degree, under a top with a clear
/// fold: refused or right. The two ends of the edge between the walls were cut by different rules,
/// which built a body 0.59 mm³ too small without a word (#41176).
#[test]
fn a_wall_beside_a_fold_that_is_all_but_flat_is_refused_or_right() {
    let (m, d) = (-3.9763029021029066 / 20.0, -2.567);
    let up = [Half(44.32812031296116, 4.136452254403045 / 26.0, 0.0), Half(44.32812031296116, 26.92904644140214 / 26.0, 0.0)];
    let down = [Half(0.0, 9.621244742847669 / 26.0, 0.0), Half(0.0, 9.406889101018589 / 26.0, 0.0)];
    let mut s = folded(m, up, down);
    let pick = [10.0, 0.0, (up[0].at(10.0) + down[0].at(10.0)) / 2.0];
    // the walls y = 2.567 and y = `m` (x - 20) meet at `corner`
    let corner = 20.0 - d / m;
    let section = |x: f64| {
        let half = usize::from(x > 20.0);
        (30.0 - f64::min(-d, m * (x - 20.0))) * (up[half].at(x) - down[half].at(x))
    };
    let want = integral(0.0, corner, section) + integral(corner, 20.0, section) + integral(20.0, 40.0, section);
    assert!((want - 58_988.497_981).abs() < 1e-5, "{want}");
    if s.execute("solid.offset_face", &json!({"faces": [pick], "distance": d})).is_ok() {
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-7, "{got}, not {want}");
    }
}

/// A moved wall's edge along a round face ends where the face beyond the corner cuts it, not on the
/// fold of the round faces past that: a wall that was refused moves, and a drafted one is refused
/// or right, where it kept a stray corner on the fold (0.017 mm³ too large). Half of a top raised
/// until it runs into the other half beyond the fold still builds.
#[test]
fn an_edge_beside_a_round_fold_ends_at_the_face_that_cuts_it() {
    let (m, d) = (-0.425, -1.2734);
    let up = [Half(37.84, 0.195, -3862.6), Half(37.84, -0.212, 912.8)];
    let down = [Half(0.0, 0.258, 819.3), Half(0.0, -0.01, -363.1)];
    let mut s = folded(m, up, down);
    let middle = (up[1].at(30.0) + down[1].at(30.0)) / 2.0;
    run(&mut s, "solid.offset_face", json!({"faces": [[30.0, 10.0 * m, middle]], "distance": d}));
    let wall = |x: f64| m * (x - 20.0) - d * (1.0 + m * m).sqrt();
    let corner = 20.0 + d * (1.0 + m * m).sqrt() / m;
    let section = |x: f64| {
        let half = usize::from(x > 20.0);
        (30.0 - f64::min(0.0, wall(x))) * (up[half].at(x) - down[half].at(x))
    };
    let want = integral(0.0, 20.0, section) + integral(20.0, corner, section) + integral(corner, 40.0, section);
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-7, "wall: {got}, not {want}");

    let m = -0.265;
    let up = [Half(42.35, 0.126, 1170.4), Half(42.35, 0.239, 0.0)];
    let down = [Half(0.0, -0.197, -516.7), Half(0.0, 0.255, -1292.7)];
    let mut s = folded(m, up, down);
    let (level, slope) = (17.54, 4.71_f64.to_radians().det_tan());
    let pick = [10.0, 0.0, (up[0].at(10.0) + down[0].at(10.0)) / 2.0];
    let draft = json!({"faces": [pick], "neutral": {"origin": [0, 0, level], "normal": [0, 0, 1]}, "angle": -4.71});
    if s.execute("solid.draft", &draft).is_ok() {
        // the front is the nearer of the drafted wall and the other one, y = `w`, which cross at `z`
        let section = |x: f64| {
            let half = usize::from(x > 20.0);
            let (lo, hi, w) = (down[half].at(x), up[half].at(x), m * (x - 20.0));
            let z = (level - w / slope).clamp(lo, hi);
            let drafted = slope * (level * (hi - z) - (hi * hi - z * z) / 2.0);
            30.0 * (hi - lo) - w * (z - lo) - drafted
        };
        let want: f64 = (0..40).map(|x| integral(f64::from(x), f64::from(x + 1), section)).sum();
        let got = volume(&mut s);
        assert!((got - want).abs() < 2e-3, "Draft: {got}, not {want}");
    }

    let (m, d) = (-0.349, 2.6017);
    let up = [Half(27.7, 0.093, 0.0), Half(27.7, -0.163, 849.6)];
    let down = [Half(0.0, 0.083, -1254.7), Half(0.0, -0.053, -3388.6)];
    let mut s = folded(m, up, down);
    run(&mut s, "solid.offset_face", json!({"faces": [[10.0, 15.0, up[0].at(10.0)]], "distance": d}));
    let raised = |x: f64| up[0].at(x) + d * (1.0_f64 + 0.093 * 0.093).sqrt();
    let (mut a, mut b) = (0.0, 20.0);
    for _ in 0..60 {
        let c = (a + b) / 2.0;
        if raised(c) < up[1].at(c) { a = c } else { b = c }
    }
    let want = integral(0.0, a, |x| 30.0 * (raised(x) - down[0].at(x)))
        + integral(a, 20.0, |x| 30.0 * (up[1].at(x) - down[0].at(x)))
        + integral(20.0, 40.0, |x| (30.0 - m * (x - 20.0)) * (up[1].at(x) - down[1].at(x)));
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-7, "top: {got}, not {want}");
}
