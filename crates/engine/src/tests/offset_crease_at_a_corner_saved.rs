use super::*;
use cad_geom::det::DetMath;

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
#[test]
fn a_wall_beside_a_rounded_corner_moves_and_the_fold_stays() {
    let (fold, high, r, d) = (19.714, 27.879_138_258, 0.347, 1.716);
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
    run(&mut s, "solid.fillet", json!({"edges": [[fold, 0, middle]], "radius": r}));
    run(&mut s, "solid.offset_face", json!({"faces": [[fold / 2.0, 0, middle]], "distance": d}));

    let slope: f64 = 6.92 / (far - fold);
    let rise = (high - left) / (200.0 + fold);
    let height = |t: f64| high + if t < 0.0 { (rise - 1.0) * t } else { t };
    let section = |t: f64| (40.0 + f64::max(d, slope * t)) * height(t);
    let piece = |a: f64, b: f64| (b - a) / 6.0 * (section(a) + 4.0 * section((a + b) / 2.0) + section(b));
    let corner = d / slope;
    let walls = piece(-fold, 0.0) + piece(0.0, corner) + piece(corner, far - fold);
    let h = slope.det_atan() / 2.0;
    let area = r * r * (h.det_tan() - h);
    let moment = r * r * r * (h.det_tan() * (h.det_cos() + 1.0 / h.det_cos()) - 2.0 * h.det_sin()) / 3.0;
    let centroid = corner - (r / h.det_cos() - moment / area) * h.det_sin();
    let want = walls + area * height(centroid);
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-8, "{got}, not {want}");
}

/// The issue's own part (#39953): a circular arc through `(-18.4900951482633, 0)`,
/// `(-9.24504757413165, -3.177633843845285)` and `(0, 0)` meets a flat wall to
/// `(27.775490053176753, -20.197528084244833)` in an inside corner at `(0, 0)` where the top folds
/// along `x = 0` (`z = 22.71608021296253 + 0.5 |x|`), with back `y = 34.780514476719276`. Moving
/// the flat wall inward by `-2.309 mm` moves the wall-wall edge to `(x_c, y_c)` on the extended
/// circle (`x_c > 0`), and the top crease stays at `x = 0` rather than letting the left top slope
/// run past it into the moved wedge.
///
/// By hand: circle centre `(-h, cy)` with `h = 9.24504757413165`, `s = 3.177633843845285`,
/// `cy = (h^2 - s^2) / (2 s)`, `r = (h^2 + s^2) / (2 s)`, and moved flat wall
/// `y = m x + y0` (`m = -20.197528084244833 / 27.775490053176753`,
/// `y0 = 2.309 sqrt(1 + m^2)`) cross at `x_c = 1.7394396184427...`. Integrating
/// `(back - front(x)) (z0 + 0.5 |x|)` over `[-2h, 0]`, `[0, x_c]`, and `[x_c, x_end]` gives
/// `54005.597278 mm³` (before the fix: `54004.093498 mm³`, `1.503780 mm³` too little).
#[test]
fn a_flat_wall_beside_a_curved_wall_moves_and_the_fold_stays() {
    let mut s = Session::default();
    let h = 9.245_047_574_131_65_f64;
    let sag = 3.177_633_843_845_285_f64;
    let x_end = 27.775_490_053_176_753_f64;
    let y_end = -20.197_528_084_244_833_f64;
    let back = 34.780_514_476_719_276_f64;
    let z0 = 22.716_080_212_962_53_f64;
    let d = -2.309_f64;

    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0, "name": "Plan"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-2.0 * h, 0.0], "through": [-h, -sag], "end": [0.0, 0.0]}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [x_end, y_end]]}));
    run(&mut s, "sketch.line", json!({"points": [[x_end, y_end], [x_end, back]]}));
    run(&mut s, "sketch.line", json!({"points": [[x_end, back], [-2.0 * h, back]]}));
    run(&mut s, "sketch.line", json!({"points": [[-2.0 * h, back], [-2.0 * h, 0.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Plan", "profiles": "all", "distance": 1000, "direction": "symmetric", "operation": "new", "body_name": "Block"}),
    );
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1.0, 0.0, 0], "y_dir": [0, 0, 1]}, "name": "Side"}));
    run(&mut s, "sketch.line", json!({"points": [[-90, 0], [90, 0], [90, z0 + 45.0], [0, z0], [-90, z0 + 45.0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Side", "profiles": "all", "distance": 700, "direction": "symmetric", "operation": "new", "body_name": "Cut"}),
    );
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Cut"], "operation": "intersect", "keep_tools": false}));
    run(&mut s, "solid.offset_face", json!({"faces": [[13.887_745_026_588_377, -10.098_764_042_122_417, 14.829_976_363_128_36]], "distance": d}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    let cy = (h * h - sag * sag) / (2.0 * sag);
    let r = (h * h + sag * sag) / (2.0 * sag);
    let slope = y_end / x_end;
    let y0 = -d * (1.0 + slope * slope).sqrt();
    let qa = 1.0 + slope * slope;
    let qb = 2.0 * h + 2.0 * slope * (y0 - cy);
    let qc = h * h + (y0 - cy) * (y0 - cy) - r * r;
    let disc = (qb * qb - 4.0 * qa * qc).sqrt();
    let x1 = (-qb - disc) / (2.0 * qa);
    let x2 = (-qb + disc) / (2.0 * qa);
    let xc = if x1.abs() <= x2.abs() { x1 } else { x2 };

    let section = |x: f64, on_arc: bool| {
        let front = if on_arc { cy - (r * r - (x + h) * (x + h)).sqrt() } else { slope * x + y0 };
        (back - front) * (z0 + 0.5 * x.abs())
    };
    let simpson = |a: f64, b: f64, on_arc: bool| {
        let n = 64_i32;
        let step = (b - a) / f64::from(n);
        let mut sum = section(a, on_arc) + section(b, on_arc);
        for i in 1..n {
            let x = a + step * f64::from(i);
            sum += if i % 2 == 0 { 2.0 } else { 4.0 } * section(x, on_arc);
        }
        sum * step / 3.0
    };
    let want = simpson(-2.0 * h, 0.0, true) + simpson(0.0, xc, true) + simpson(xc, x_end, false);
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-8, "{got:.6}, not {want:.6}");
}
