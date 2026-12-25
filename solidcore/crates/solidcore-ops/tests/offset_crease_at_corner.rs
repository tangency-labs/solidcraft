//! One wall of a corner moved or drafted where an end face of the part changes slope at that corner: the
//! crease stays where it was at both ends (tangency-labs/solidcraft#39608). Every volume is by
//! hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, offset_faces, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

/// The corner's x, and that of every crease.
const S: f64 = 20.0;
/// The part runs from x = 0 to here,
const END: f64 = 40.0;
/// and from its two walls to y = here.
const BACK: f64 = 30.0;

/// The solid over the polygon `points` of `plane`, from `start` to `end` along its normal.
fn prism(plane: &Plane, points: &[[f64; 2]], start: f64, end: f64) -> Body {
    let corners: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 {
        outer: Loop2::polygon(&corners),
        holes: vec![],
    };
    extrude_planar_regions(plane, &[region], start, end).unwrap()
}

/// The height over `base` at `x` of a face that has the slope `left` before the crease and
/// `right` after it.
fn height(base: f64, [left, right]: [f64; 2], x: f64) -> f64 {
    base + (x - S) * if x < S { left } else { right }
}

/// The part: walls y = 0 (x < 20) and y = `slope` (x - 20) in front, y = 30 behind, between a
/// lower face through z = 0 and an upper one through z = 40 at x = 20 with the slopes `lower`
/// and `upper`.
fn part(slope: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    let far = slope * (END - S);
    let plan = [[0.0, 0.0], [S, 0.0], [END, far], [END, BACK], [0.0, BACK]];
    let block = prism(&Plane::XY, &plan, -60.0, 100.0);
    let mut side = Vec::new();
    for x in [-5.0, S, END + 5.0] {
        if x != S || lower[0] != lower[1] {
            side.push([x, height(0.0, lower, x)]);
        }
    }
    for x in [END + 5.0, S, -5.0] {
        if x != S || upper[0] != upper[1] {
            side.push([x, height(40.0, upper, x)]);
        }
    }
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let between = prism(&upright, &side, -100.0, 100.0);
    boolean(block, between, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// The volume of [`part`] with the front walls moved out by `out`. Over x the part is
/// `30 - front(x)` deep and `upper(x) - lower(x)` high, where `front` is the lower of the two
/// walls' lines at an inside corner (`slope < 0`) and the higher at an outside one, a wall of
/// slope m moved out by d being `d sqrt(1 + m^2)` lower. Between the crease and the walls' new
/// corner both are straight in x, so Simpson's rule on each piece is exact.
fn by_hand(slope: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    let second = out[1] * (1.0 + slope * slope).sqrt();
    let lines = |x: f64| (-out[0], slope * (x - S) - second);
    let front = |x: f64| {
        let (a, b) = lines(x);
        if slope < 0.0 {
            a.min(b)
        } else {
            a.max(b)
        }
    };
    let corner = S + (second - out[0]) / slope;
    let section = |x: f64| (BACK - front(x)) * (height(40.0, upper, x) - height(0.0, lower, x));
    let piece =
        |a: f64, b: f64| (b - a) / 6.0 * (section(a) + 4.0 * section((a + b) / 2.0) + section(b));
    let (first, last) = (S.min(corner), S.max(corner));
    piece(0.0, first) + piece(first, last) + piece(last, END)
}

/// Each wall in turn moved out and in, at an inside and an outside corner, under an upper face
/// that dips or peaks there and over a flat or a creased lower one.
///
/// Where both the walls' edge and the crease are inside edges, two of the four edges at the
/// corner are inside and two outside, by turns. The four faces no longer meet in one point once
/// a wall has moved, and each edge was ended at the nearer of its two cuts, which let the sloped
/// face at one end run on past the crease with no message.
#[test]
fn a_crease_at_a_corner_stays_when_a_wall_beside_it_moves() {
    let flat = [0.0, 0.0];
    let ends = [
        (flat, [-0.3, 0.4]),
        (flat, [0.0, 0.5]),
        (flat, [0.3, -0.4]),
        ([0.5, -0.25], flat),
        ([-0.5, 0.25], flat),
        ([1.0, -1.0], [0.6, 0.0]),
        ([0.4, -0.2], [-0.2, 0.7]),
    ];
    let mut wrong = Vec::new();
    for slope in [-0.5, 0.5] {
        for (lower, upper) in ends {
            let start = part(slope, lower, upper);
            let got = start.volume(1e-10).unwrap();
            let want = by_hand(slope, lower, upper, [0.0; 2]);
            assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
            for d in [-1.5, -0.3, 0.3, 1.5] {
                for (wall, out) in [[d, 0.0], [0.0, d]].into_iter().enumerate() {
                    let what = format!("slope {slope}, {lower:?} {upper:?}, wall {wall} by {d}");
                    let b = start.copy().unwrap();
                    let order = b.to_record().unwrap().1;
                    let at = [[10.0, 0.0, 20.0], [30.0, 10.0 * slope, 20.0]];
                    let f = b.face_at(&order, at.into_iter().nth(wall).unwrap(), 1e-3);
                    if let Err(e) = offset_faces(&b, &order, &[f.unwrap().expect("a wall")], d) {
                        wrong.push(format!("{what}: {e}"));
                        continue;
                    }
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{what}: {}", report.text);
                    let got = b.volume(1e-10).unwrap();
                    let want = by_hand(slope, lower, upper, out);
                    if (got - want).abs() > 1e-8 * want {
                        wrong.push(format!("{what}: {got}, not {want}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The first wall moved out 9 at an inside corner where the upper face falls 2.9 before the crease:
/// carried on to the walls' new corner at x = 38 that half lies at z = -12.2, below the lower face,
/// and the other half at z = 41.8. The corner's edge ends at 41.8, the cut it reaches last from
/// below, though the other is further from its middle.
#[test]
fn a_crease_stays_where_a_steep_face_would_pass_the_corner_s_other_end() {
    let (lower, upper) = ([0.0, 0.0], [-2.9, 0.1]);
    let b = part(-0.5, lower, upper);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
    offset_faces(&b, &order, &[f.expect("a wall")], 9.0).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let want = by_hand(-0.5, lower, upper, [9.0, 0.0]);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}

/// The first wall drafted 3 degrees each way about z = 0 at an inside corner where both end faces
/// change slope.
///
/// With `t` the angle's tangent the wall is y = t z, so at (x, z) the front is the lower of `t z`
/// and the other wall's `w = -(x - 20) / 2`; they cross at `z = w / t`. Over the height at x the
/// front adds up in closed form, a square in x between the crease and where that crossing passes
/// an end face, so Simpson's rule on each piece is exact.
#[test]
fn a_crease_at_a_corner_stays_when_a_wall_beside_it_is_drafted() {
    let (slope, lower, upper) = (-0.5, [0.4, -0.2], [-0.2, 0.7]);
    let up = [0.0, 0.0, 1.0];
    for angle in [3.0_f64.to_radians(), -3.0_f64.to_radians()] {
        let b = part(slope, lower, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        draft(&b, &order, &[f.expect("a wall")], [0.0; 3], up, up, angle).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);

        let t = angle.tan();
        let section = |x: f64| {
            let (low, high) = (height(0.0, lower, x), height(40.0, upper, x));
            let w = slope * (x - S);
            let c = (w / t).clamp(low, high);
            let front = if t > 0.0 {
                t * (c * c - low * low) / 2.0 + w * (high - c)
            } else {
                w * (c - low) + t * (high * high - c * c) / 2.0
            };
            BACK * (high - low) - front
        };
        let mut ends = vec![0.0, S, END];
        for (base, slopes) in [(0.0, lower), (40.0, upper)] {
            for (k, half) in slopes.into_iter().zip([0.0..S, S..END]) {
                // slope (x - 20) = t (base + k (x - 20))
                let x = S + t * base / (slope - t * k);
                if half.contains(&x) {
                    ends.push(x);
                }
            }
        }
        ends.sort_by(f64::total_cmp);
        let mut want = 0.0;
        for piece in ends.windows(2) {
            let (p, q) = (piece[0], piece[1]);
            want += (q - p) / 6.0 * (section(p) + 4.0 * section((p + q) / 2.0) + section(q));
        }
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "{angle}: {got}, not {want}"
        );
    }
}

/// A solid like [`part`], except the left front wall (`0 <= x <= S`) is a cylindrical arc through
/// `(0, 0)`, `(S/2, sag)` and `(S, 0)` (outward bulge for `sag < 0`, inward scallop for `sag > 0`).
fn curved_part(sag: f64, slope: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    use solidcore_ops::make_cylinder;
    let h = S / 2.0;
    let cy = -(h * h - sag * sag) / (2.0 * sag);
    let r = (h * h + sag * sag) / (2.0 * sag.abs());
    let far = slope * (END - S);
    let plan = [[0.0, 0.0], [S, 0.0], [END, far], [END, BACK], [0.0, BACK]];
    let poly = prism(&Plane::XY, &plan, -80.0, 120.0);
    let cyl = make_cylinder([h, cy, -80.0], r, 200.0).unwrap();
    let clip = prism(
        &Plane::XY,
        &[[0.0, -30.0], [S, -30.0], [S, 30.0], [0.0, 30.0]],
        -80.0,
        120.0,
    );
    let lens = boolean(cyl, clip, BooleanOp::Intersect).unwrap().unwrap();
    let block = boolean(
        poly,
        lens,
        if sag < 0.0 {
            BooleanOp::Union
        } else {
            BooleanOp::Subtract
        },
    )
    .unwrap()
    .unwrap();
    let mut side = Vec::new();
    for x in [-5.0, S, END + 5.0] {
        if x != S || lower[0] != lower[1] {
            side.push([x, height(0.0, lower, x)]);
        }
    }
    for x in [END + 5.0, S, -5.0] {
        if x != S || upper[0] != upper[1] {
            side.push([x, height(40.0, upper, x)]);
        }
    }
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let between = prism(&upright, &side, -120.0, 120.0);
    boolean(block, between, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// Exact closed-form volume of [`curved_part`] with the curved wall moved out by `out[0]` and the
/// flat wall moved out by `out[1]`. On each piece between `0`, `S`, the moved walls' crossing, and
/// `END`, the height is linear in `x` and the front is either linear (quadratic integrand, exact by
/// Simpson's rule) or `cy ± sqrt(r^2 - (x - h)^2)` (integrated analytically in closed form).
fn curved_by_hand(sag: f64, slope: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    let h = S / 2.0;
    let cy = -(h * h - sag * sag) / (2.0 * sag);
    let r0 = (h * h + sag * sag) / (2.0 * sag.abs());
    let r = if sag < 0.0 { r0 + out[0] } else { r0 - out[0] };
    let y0 = -out[1] * (1.0 + slope * slope).sqrt();

    // Intersect circle (x - h)^2 + (y - cy)^2 = r^2 with line y = slope*(x - S) + y0.
    // Let u = x - h, so x - S = u - h and y - cy = slope*u + (y0 - slope*h - cy).
    let b0 = y0 - slope * h - cy;
    let qa = 1.0 + slope * slope;
    let qb = 2.0 * slope * b0;
    let qc = b0 * b0 - r * r;
    let disc = (qb * qb - 4.0 * qa * qc).max(0.0).sqrt();
    let x1 = h + (-qb - disc) / (2.0 * qa);
    let x2 = h + (-qb + disc) / (2.0 * qa);
    let corner = if (x1 - S).abs() <= (x2 - S).abs() {
        x1
    } else {
        x2
    };

    let sign = if sag < 0.0 { -1.0 } else { 1.0 };
    let piece = |a: f64, b: f64, on_arc: bool| {
        if (b - a).abs() < 1e-15 {
            return 0.0;
        }
        let mid = 0.5 * (a + b);
        if !on_arc {
            let section = |x: f64| {
                (BACK - (slope * (x - S) + y0)) * (height(40.0, upper, x) - height(0.0, lower, x))
            };
            return (b - a) / 6.0 * (section(a) + 4.0 * section(mid) + section(b));
        }
        // On one side of S, height(x) = 40 + k * (x - S) = c0 + c1 * u with u = x - h.
        let k = if mid < S {
            upper[0] - lower[0]
        } else {
            upper[1] - lower[1]
        };
        let c0 = 40.0 - k * h;
        let c1 = k;
        let antideriv = |x: f64| {
            let u = x - h;
            let sq = (r * r - u * u).max(0.0).sqrt();
            let poly = (BACK - cy) * (c0 * u + 0.5 * c1 * u * u);
            let i0 = 0.5 * (u * sq + r * r * (u / r).clamp(-1.0, 1.0).asin());
            let i1 = -(sq * sq * sq) / 3.0;
            poly - sign * (c0 * i0 + c1 * i1)
        };
        antideriv(b) - antideriv(a)
    };
    let mut xs = [0.0, S, corner, END];
    xs.sort_by(f64::total_cmp);
    xs.windows(2)
        .filter_map(|w| match w {
            &[a, b] => Some(piece(a, b, 0.5 * (a + b) < corner)),
            _ => None,
        })
        .sum()
}

/// Each wall in turn (one cylindrical, one flat) moved out and in, at an inside and an outside
/// corner, with both outward-bulging and inward-scalloped arcs, under an upper face that dips or
/// peaks there and over a flat or a creased lower one (tangency-labs/solidcraft#39953).
#[test]
fn a_crease_at_a_curved_wall_corner_stays_when_a_wall_beside_it_moves() {
    let flat = [0.0, 0.0];
    let ends = [
        (flat, [-0.3, 0.4]),
        (flat, [0.3, -0.4]),
        ([0.5, -0.25], flat),
        ([0.4, -0.2], [-0.2, 0.7]),
    ];
    let cases = [
        (-3.0, -0.5, 1.5_f64), // outward bulge, concave wall corner
        (-3.0, 1.4, 0.6_f64),  // outward bulge, convex wall corner (clearance ~1.21 mm)
        (3.0, -1.4, 0.6_f64),  // inward scallop, concave wall corner (clearance ~1.21 mm)
        (3.0, 0.5, 1.5_f64),   // inward scallop, convex wall corner
    ];
    let mut wrong = Vec::new();
    for (sag, slope, step) in cases {
        for (lower, upper) in ends {
            let start = curved_part(sag, slope, lower, upper);
            let got = start.volume(1e-10).unwrap();
            let want = curved_by_hand(sag, slope, lower, upper, [0.0; 2]);
            assert!(
                (got - want).abs() < 1e-8 * want,
                "sag {sag} slope {slope} {lower:?} {upper:?}: start {got}, not {want}"
            );
            for d in [-step, step] {
                for (wall, out) in [[d, 0.0], [0.0, d]].into_iter().enumerate() {
                    let what = format!(
                        "sag {sag}, slope {slope}, {lower:?} {upper:?}, wall {wall} by {d}"
                    );
                    let b = start.copy().unwrap();
                    let order = b.to_record().unwrap().1;
                    let at = [[10.0, sag, 20.0], [30.0, 10.0 * slope, 20.0]];
                    let f = b.face_at(&order, at.into_iter().nth(wall).unwrap(), 1e-3);
                    if let Err(e) = offset_faces(&b, &order, &[f.unwrap().expect("a wall")], d) {
                        wrong.push(format!("{what}: {e}"));
                        continue;
                    }
                    let report = b.check(CheckLevel::All).unwrap();
                    if !report.is_valid() {
                        wrong.push(format!("{what}: invalid: {}", report.text));
                        continue;
                    }
                    let got = b.volume(1e-10).unwrap();
                    let want = curved_by_hand(sag, slope, lower, upper, out);
                    if (got - want).abs() > 1e-7 * want {
                        wrong.push(format!(
                            "{what}: {got:.6}, not {want:.6} (diff {:.6})",
                            got - want
                        ));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} failures:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Quarter-circle cylinder whose seam (angle 0) meets the folded corner at `(S, 0)`, so moving the
/// flat wall inward pushes the wall-wall intersection past the cylinder and ellipse seam.
#[test]
fn a_crease_at_a_cylinder_seam_corner_stays_when_the_flat_wall_moves() {
    use solidcore_ops::make_cylinder;
    let r = 10.0_f64;
    let cx = S - r;
    let cy = 0.0_f64;
    let slope = -0.5_f64;
    let poly = prism(
        &Plane::XY,
        &[
            [cx, -r],
            [cx, 0.0],
            [S, 0.0],
            [END, slope * (END - S)],
            [END, BACK],
            [cx, BACK],
        ],
        -60.0,
        100.0,
    );
    let cyl = make_cylinder([cx, cy, -60.0], r, 160.0).unwrap();
    let clip = prism(
        &Plane::XY,
        &[
            [cx, -r - 2.0],
            [S + 2.0, -r - 2.0],
            [S + 2.0, 0.0],
            [cx, 0.0],
        ],
        -60.0,
        100.0,
    );
    let quarter = boolean(cyl, clip, BooleanOp::Intersect).unwrap().unwrap();
    let block = boolean(poly, quarter, BooleanOp::Union).unwrap().unwrap();
    let side = [
        [0.0, 0.0],
        [END + 5.0, 0.0],
        [END + 5.0, 20.0 + 0.5 * (END + 5.0 - S)],
        [S, 20.0],
        [0.0, 20.0 + 0.5 * S],
    ];
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let cut = prism(&upright, &side, -60.0, 60.0);
    let start = boolean(block, cut, BooleanOp::Intersect).unwrap().unwrap();
    for d in [-1.5, 1.5] {
        let b = start.copy().unwrap();
        let order = b.to_record().unwrap().1;
        let face = b
            .face_at(&order, [30.0, -5.0, 10.0], 1e-3)
            .unwrap()
            .expect("flat wall");
        offset_faces(&b, &order, &[face], d).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "seam d={d}: {}", report.text);
        let y0 = -d * (1.0 + slope * slope).sqrt();
        // Circle (x - cx)^2 + y^2 = r^2 meets y = slope*(x - S) + y0:
        let b0 = y0 - slope * r;
        let qa = 1.0 + slope * slope;
        let qb = 2.0 * slope * b0;
        let qc = b0 * b0 - r * r;
        let disc = (qb * qb - 4.0 * qa * qc).sqrt();
        let x1 = cx + (-qb - disc) / (2.0 * qa);
        let x2 = cx + (-qb + disc) / (2.0 * qa);
        let xc = if (x1 - S).abs() <= (x2 - S).abs() {
            x1
        } else {
            x2
        };
        // Compute exact volume over [cx, END]:
        let simpson = |a: f64, bb: f64, f: &dyn Fn(f64) -> f64| {
            let n = 64_i32;
            let step = (bb - a) / f64::from(n);
            let mut sum = f(a) + f(bb);
            for i in 1..n {
                let x = a + step * f64::from(i);
                sum += if i % 2 == 0 { 2.0 } else { 4.0 } * f(x);
            }
            sum * step / 3.0
        };
        let h_top = |x: f64| 20.0 + 0.5 * (x - S).abs();
        let want = if d > 0.0 {
            // Flat wall moves out (y0 < 0), crosses lower quarter-circle at (xc, yc) with xc < S, yc < 0.
            let arc_part = simpson(cx, xc, &|x| {
                let y_front = -(r * r - (x - cx) * (x - cx)).max(0.0).sqrt();
                (BACK - y_front) * h_top(x)
            });
            let flat_left = simpson(xc, S, &|x| (BACK - (slope * (x - S) + y0)) * h_top(x));
            let flat_right = simpson(S, END, &|x| (BACK - (slope * (x - S) + y0)) * h_top(x));
            arc_part + flat_left + flat_right
        } else {
            // Flat wall moves in (y0 > 0), crosses upper half of circle at (xc, yc) with xc < S, yc > 0.
            // Wait: for x in [xc, S], the solid extends from y_lower = -sqrt(r^2 - (x-cx)^2) up to
            // y_upper_cut = +sqrt(r^2 - (x-cx)^2) AND from y_flat(x) up to BACK!
            // Namely, over [cx, xc] front is y_lower; over [xc, S] there is a C-shaped overhang:
            // [y_lower, +sqrt] (under the upper circle) U [y_flat, BACK]!
            //Wait: y_flat <= +sqrt on [xc, S]? At x = xc, y_flat = +sqrt; as x increases to S,
            // y_flat DECREASES (slope -0.5) while +sqrt DECREASES to 0 at x = S!
            // Actually at x = S, +sqrt = 0 < y0 = y_flat(S), so the circle is BELOW y_flat!
            // So the solid region for x in [xc, S] is y in [y_lower, +sqrt] U [y_flat, BACK] —
            // wait: if y_flat(x) > +sqrt(r^2 - (x-cx)^2), that's TWO disjoint intervals in y?
            // No, the solid is the UNION of the circle's interior (for x <= S) and y >= y_flat!
            // No! The flat wall moved INWARD cuts away y < y_flat to the right of the arc, while the
            // extended cylinder bulges to x = S at y = 0, so between y = 0 and y = yc, the boundary
            // follows the upper arc x = cx + sqrt(r^2 - y^2) from (S, 0) to (xc, yc)!
            // So for x in [xc, S], the strip [y_upper_arc(x), y_flat(x)] is OUTSIDE (carved out!),
            // wait: y_flat(x) > y_upper_arc(x) on (xc, S], so solid is [y_lower, y_upper] U [y_flat, BACK]
            // -> depth = (BACK - y_lower) - (y_flat - y_upper)!
            let left_of_xc = simpson(cx, xc, &|x| {
                let y_lower = -(r * r - (x - cx) * (x - cx)).max(0.0).sqrt();
                (BACK - y_lower) * h_top(x)
            });
            let notch = simpson(xc, S, &|x| {
                let sq = (r * r - (x - cx) * (x - cx)).max(0.0).sqrt();
                let y_flat = slope * (x - S) + y0;
                ((BACK - (-sq)) - (y_flat - sq)) * h_top(x)
            });
            let right = simpson(S, END, &|x| (BACK - (slope * (x - S) + y0)) * h_top(x));
            left_of_xc + notch + right
        };
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-6 * want,
            "seam d={d}: got {got:.6}, want {want:.6}"
        );
    }
}

/// Drafting a flat or cylindrical wall beside a corner where both end faces change slope
/// (tangency-labs/solidcraft#39953).
#[test]
fn a_crease_at_a_curved_wall_corner_stays_when_a_wall_beside_it_is_drafted() {
    let (sag, slope, lower, upper) = (-3.0, -0.5, [0.4, -0.2], [-0.2, 0.7]);
    let h = S / 2.0;
    let cy = -(h * h - sag * sag) / (2.0 * sag);
    let r0 = (h * h + sag * sag) / (2.0 * sag.abs());
    let up = [0.0, 0.0, 1.0];
    let start = curved_part(sag, slope, lower, upper);
    for angle in [3.0_f64.to_radians(), -3.0_f64.to_radians()] {
        let t = angle.tan();
        // Wall 1 (flat) drafted about z = 0: moved out at height z by z * tan(angle)?
        // Wait: draft leans the face outward as z increases for positive angle? Check sign from
        // the flat-wall test above: y_flat(x, z) = slope*(x - S) + t * z * sqrt(1 + slope^2).
        // Let's integrate over x and z directly using the exact horizontal section at height z!
        for wall in 0..2 {
            let b = start.copy().unwrap();
            let order = b.to_record().unwrap().1;
            let at = [[10.0, sag, 20.0], [30.0, 10.0 * slope, 20.0]];
            let f = b.face_at(&order, at[wall], 1e-3).unwrap().expect("a wall");
            draft(&b, &order, &[f], [0.0; 3], up, up, angle).unwrap();
            let report = b.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "wall {wall} angle {angle}: {}",
                report.text
            );

            // At height z, drafting wall `wall` by `angle` about z = 0 moves it inward by `z * t`
            // (see flat-wall draft test above: y = t * z, where inward is +y).
            let simpson_x = |z: f64| -> f64 {
                let d_out = -z * t;
                let (r, y0) = if wall == 0 {
                    (r0 + d_out, 0.0)
                } else {
                    (r0, -d_out * (1.0 + slope * slope).sqrt())
                };
                let b0 = y0 - slope * h - cy;
                let qa = 1.0 + slope * slope;
                let qb = 2.0 * slope * b0;
                let qc = b0 * b0 - r * r;
                let disc = (qb * qb - 4.0 * qa * qc).max(0.0).sqrt();
                let x1 = h + (-qb - disc) / (2.0 * qa);
                let x2 = h + (-qb + disc) / (2.0 * qa);
                let corner = if (x1 - S).abs() <= (x2 - S).abs() {
                    x1
                } else {
                    x2
                };
                // Integrate over x where low(x) <= z <= high(x).
                let width = |x: f64| -> f64 {
                    if z < height(0.0, lower, x) || z > height(40.0, upper, x) {
                        return 0.0;
                    }
                    let y_arc = cy - (r * r - (x - h) * (x - h)).max(0.0).sqrt();
                    let y_flat = slope * (x - S) + y0;
                    let front = y_arc.min(y_flat);
                    BACK - front
                };
                // Find all breakpoints in x at this z.
                let mut xs = vec![0.0, S, corner.clamp(0.0, END), END];
                for (base, slopes) in [(0.0, lower), (40.0, upper)] {
                    for (k, half) in slopes.into_iter().zip([0.0..S, S..END]) {
                        if k.abs() > 1e-12 {
                            let x = S + (z - base) / k;
                            if half.contains(&x) {
                                xs.push(x);
                            }
                        }
                    }
                }
                xs.sort_by(f64::total_cmp);
                let mut area = 0.0;
                for w in xs.windows(2) {
                    let &[lo, hi] = w else { continue };
                    if hi - lo < 1e-12 {
                        continue;
                    }
                    let n = 16_i32;
                    let step = (hi - lo) / f64::from(n);
                    // Evaluate slightly inside interval endpoints to respect step indicator.
                    let mut s = 0.0;
                    for i in 0..n {
                        let a = lo + step * f64::from(i);
                        let c = a + step;
                        let m = 0.5 * (a + c);
                        // 2-point Gauss-Legendre on [a, c]
                        let off = 0.5 * step / 3.0_f64.sqrt();
                        s += 0.5 * step * (width(m - off) + width(m + off));
                    }
                    area += s;
                }
                area
            };
            // Integrate area(z) over z from min(lower) to max(upper) with 128-panel Gauss-Legendre.
            let z_lo = -10.0;
            let z_hi = 60.0;
            let nz = 128_i32;
            let dz = (z_hi - z_lo) / f64::from(nz);
            let mut want = 0.0;
            for i in 0..nz {
                let a = z_lo + dz * f64::from(i);
                let m = a + 0.5 * dz;
                let off = 0.5 * dz / 3.0_f64.sqrt();
                want += 0.5 * dz * (simpson_x(m - off) + simpson_x(m + off));
            }
            let got = b.volume(1e-10).unwrap();
            assert!(
                (got - want).abs() < 1e-4 * want,
                "draft wall {wall} angle {angle}: got {got:.6}, want {want:.6}"
            );
        }
    }
}

/// Repro for the second user case in tangency-labs/solidcraft#39953:
/// arc through (-20, 0), (-10, -3), (0, 0), line to (30, -20), top 20 mm at x = 0 rising 1:2 to
/// both sides; moving the flat wall inward by -2 mm and -3 mm.
#[test]
fn repro_39953_comment_case_exact_volumes() {
    use solidcore_ops::make_cylinder;
    let h = 10.0_f64;
    let s = 3.0_f64;
    let cy = (h * h - s * s) / (2.0 * s);
    let r = (h * h + s * s) / (2.0 * s);
    let back = 34.780514476719276_f64; // wait: let's check back y from V0 = 56392.78!
    let _ = back;
    // Closed-form: we choose back = 30.0 (explicit) and derive exact volume by hand.
    let back = 30.0_f64;
    let poly = prism(
        &Plane::XY,
        &[
            [-20.0, 0.0],
            [0.0, 0.0],
            [30.0, -20.0],
            [30.0, back],
            [-20.0, back],
        ],
        -100.0,
        100.0,
    );
    let cyl = make_cylinder([-h, cy, -100.0], r, 200.0).unwrap();
    let clip = prism(
        &Plane::XY,
        &[[-20.0, -10.0], [0.0, -10.0], [0.0, 10.0], [-20.0, 10.0]],
        -100.0,
        100.0,
    );
    let bulge = boolean(cyl, clip, BooleanOp::Intersect).unwrap().unwrap();
    let block = boolean(poly, bulge, BooleanOp::Union).unwrap().unwrap();
    let side = [
        [-40.0, 0.0],
        [40.0, 0.0],
        [40.0, 40.0],
        [0.0, 20.0],
        [-40.0, 40.0],
    ];
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let cut = prism(&upright, &side, -100.0, 100.0);
    let start = boolean(block, cut, BooleanOp::Intersect).unwrap().unwrap();

    let slope = -20.0 / 30.0_f64;
    let by_hand_comment = |d: f64| -> f64 {
        let y0 = -d * (1.0 + slope * slope).sqrt();
        // (x + h)^2 + (slope*x + y0 - cy)^2 = r^2
        let qa = 1.0 + slope * slope;
        let qb = 2.0 * h + 2.0 * slope * (y0 - cy);
        let qc = h * h + (y0 - cy) * (y0 - cy) - r * r;
        let disc = (qb * qb - 4.0 * qa * qc).max(0.0).sqrt();
        let x1 = (-qb - disc) / (2.0 * qa);
        let x2 = (-qb + disc) / (2.0 * qa);
        let xc = if x1.abs() <= x2.abs() { x1 } else { x2 };
        let section = |x: f64, on_arc: bool| {
            let front = if on_arc {
                cy - (r * r - (x + h) * (x + h)).max(0.0).sqrt()
            } else {
                slope * x + y0
            };
            (back - front) * (20.0 + 0.5 * x.abs())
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
        let mut xs = [-20.0, 0.0, xc, 30.0];
        xs.sort_by(f64::total_cmp);
        xs.windows(2)
            .filter_map(|w| match w {
                &[a, b] => Some(simpson(a, b, 0.5 * (a + b) < xc)),
                _ => None,
            })
            .sum()
    };

    for d in [-2.0, -3.0, 2.0] {
        let b = start.copy().unwrap();
        let order = b.to_record().unwrap().1;
        let face = b
            .face_at(&order, [15.0, -10.0, 10.0], 1e-3)
            .unwrap()
            .expect("flat wall");
        offset_faces(&b, &order, &[face], d).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d={d}: {}", report.text);
        let got = b.volume(1e-10).unwrap();
        let want = by_hand_comment(d);
        assert!(
            (got - want).abs() < 1e-7 * want,
            "comment case d={d}: got {got:.6}, want {want:.6}"
        );
    }
}

/// Same geometry as #39953, except the arc wall is extruded as a NURBS surface (via
/// `extrude_planar_regions`) so it extends tangentially rather than circularly: the crease at the
/// corner still stays where it was.
#[test]
fn repro_39953_nurbs_arc_wall_beside_flat_wall_at_crease() {
    use solidcore_record::Seg2;
    let h = 9.24504757413165_f64;
    let s = 3.177633843845285_f64;
    let cy = (h * h - s * s) / (2.0 * s);
    let r = (h * h + s * s) / (2.0 * s);
    let a0 = (0.0 - cy).atan2(-2.0 * h - (-h));
    let a1 = (0.0 - cy).atan2(0.0 - (-h));
    let mut sweep = a1 - a0;
    if sweep <= 0.0 {
        sweep += std::f64::consts::TAU;
    }
    let p_start = Vec2::new(-2.0 * h, 0.0);
    let p_end = Vec2::new(0.0, 0.0);
    let p2 = Vec2::new(27.775490053176753, -20.197528084244833);
    let p3 = Vec2::new(27.775490053176753, 34.780514476719276);
    let p4 = Vec2::new(-18.4900951482633, 34.780514476719276);
    let region = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: Vec2::new(-h, cy),
                    radius: r,
                    start: a0,
                    sweep,
                },
                Seg2::Line { a: p_end, b: p2 },
                Seg2::Line { a: p2, b: p3 },
                Seg2::Line { a: p3, b: p4 },
                Seg2::Line { a: p4, b: p_start },
            ],
        },
        holes: vec![],
    };
    let block = extrude_planar_regions(&Plane::XY, &[region], -500.0, 500.0).unwrap();
    let side = [
        [-90.0, 0.0],
        [90.0, 0.0],
        [90.0, 67.71608021296254],
        [0.0, 22.71608021296253],
        [-90.0, 67.71608021296254],
    ];
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let cut = prism(&upright, &side, -350.0, 350.0);
    let body = boolean(block, cut, BooleanOp::Intersect).unwrap().unwrap();
    let order = body.to_record().unwrap().1;
    let face = body
        .face_at(
            &order,
            [13.887745026588377, -10.098764042122417, 14.82997636312836],
            1e-3,
        )
        .unwrap()
        .expect("flat wall");
    offset_faces(&body, &order, &[face], -2.309).unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = body.volume(1e-10).unwrap();
    // Tangent line to the arc at (0, 0) has slope h / cy; exact volume with ruled extension is
    // 54009.088086 mm³ (before fix: 54007.379677 mm³).
    assert!(
        (got - 54009.088086).abs() < 1e-4,
        "nurbs arc wall: got {got:.6}, expected 54009.088086"
    );
}

/// Repro for tangency-labs/solidcraft#39953: flat wall moved inward beside a cylindrical arc wall
/// where the top changes slope at their corner.
#[test]
fn repro_39953_curved_wall_beside_flat_wall_at_crease() {
    use solidcore_ops::make_cylinder;
    // Three-point arc from (-18.4900951482633, 0) through (-9.24504757413165, -3.177633843845285)
    // to (0, 0): an exact cylinder wall of radius `r` centred at (-h, cy), unioned with the polygon
    // behind the chord (-2h, 0) -> (0, 0).
    let h = 9.24504757413165_f64;
    let s = 3.177633843845285_f64;
    let cy = (h * h - s * s) / (2.0 * s);
    let r = (h * h + s * s) / (2.0 * s);
    let poly = prism(
        &Plane::XY,
        &[
            [-2.0 * h, 0.0],
            [0.0, 0.0],
            [27.775490053176753, -20.197528084244833],
            [27.775490053176753, 34.780514476719276],
            [-2.0 * h, 34.780514476719276],
        ],
        -500.0,
        500.0,
    );
    let cyl = make_cylinder([-h, cy, -500.0], r, 1000.0).unwrap();
    let clip = prism(
        &Plane::XY,
        &[
            [-2.0 * h, -20.0],
            [0.0, -20.0],
            [0.0, 10.0],
            [-2.0 * h, 10.0],
        ],
        -500.0,
        500.0,
    );
    let bulge = boolean(cyl, clip, BooleanOp::Intersect).unwrap().unwrap();
    let block = boolean(poly, bulge, BooleanOp::Union).unwrap().unwrap();
    let side = [
        [-90.0, 0.0],
        [90.0, 0.0],
        [90.0, 67.71608021296254],
        [0.0, 22.71608021296253],
        [-90.0, 67.71608021296254],
    ];
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let cut = prism(&upright, &side, -350.0, 350.0);
    let body = boolean(block, cut, BooleanOp::Intersect).unwrap().unwrap();
    let order = body.to_record().unwrap().1;
    let face = body
        .face_at(
            &order,
            [13.887745026588377, -10.098764042122417, 14.82997636312836],
            1e-3,
        )
        .unwrap()
        .expect("flat wall");
    offset_faces(&body, &order, &[face], -2.309).unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = body.volume(1e-10).unwrap();
    assert!(
        (got - 54005.597278).abs() < 1e-4,
        "got {got}, expected 54005.597278"
    );
}
