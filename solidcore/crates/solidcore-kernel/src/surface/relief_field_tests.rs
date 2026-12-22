use super::*;
use crate::nurbs::math::{CPoint, NOW};

/// The square `[0, side]²` at z = 0, its natural normal +z.
fn square(side: f64) -> ReliefBase {
    let p = |x: f64, y: f64| CPoint::new(x, y, 0.0, NOW);
    Surface::new(
        vec![
            vec![p(0.0, 0.0), p(0.0, side)],
            vec![p(side, 0.0), p(side, side)],
        ],
        1,
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .map(ReliefBase::Surface)
    .unwrap()
}

/// `sweep` of a cylinder of `radius` about z from the x axis, `long` high, its natural normal
/// outward.
fn wall(radius: f64, sweep: f64, long: f64) -> CylinderPatch {
    CylinderPatch {
        on: Cylinder {
            origin: Vec3::new(0.0, 0.0, -3.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius,
        },
        corner: Vec3::new(radius, 0.0, 0.0),
        sweep,
        rise: long,
        round_first: true,
    }
}

fn fit(cell: f64, tolerance: f64, max_spans: usize) -> ReliefFit {
    ReliefFit {
        cell,
        tolerance,
        max_spans,
        base_tolerance: 1e-6,
        outward: Vec3::new(0.0, 0.0, 1.0),
        laid: None,
    }
}

fn made(s: &ReliefBase, fit: &ReliefFit, h: &dyn Fn(Vec3) -> f64) -> (Surface, [usize; 2], f64) {
    match relief(&Kernel::default(), s, fit, h).unwrap() {
        Relief::Made {
            surface,
            spans,
            deviation,
            ..
        } => (surface, spans, deviation),
        other => panic!("{other:?}"),
    }
}

fn at(s: &Surface, a: f64, b: f64) -> Vec3 {
    surface_frame(s, a, b).unwrap().0
}

/// The quasi-interpolant reproduces cubics: a height that is one (in x and in y) is raised to
/// exactly itself inside the outer three spans, on the first grid tried.
#[test]
fn a_cubic_height_is_raised_exactly() {
    let h = |p: Vec3| {
        let (x, y) = (p.x / 10.0, p.y / 10.0);
        0.3 + x - 2.0 * x * x * y + 0.5 * x * x * x - y * y * y * x
    };
    let (s, spans, off) = made(&square(10.0), &fit(1.0, 1e-9, 10), &h);
    assert_eq!(spans, [10, 10]);
    assert!(off < 1e-12, "{off}");
    for (a, b) in [(0.3, 0.3), (0.45, 0.61), (0.7, 0.33)] {
        let p = at(&s, a, b);
        assert!((p.z - h(p)).abs() < 1e-12, "({a}, {b}): {p:?}");
    }
}

/// A level height `h` over a square of side `a` on `n` spans: the free coefficients are all `h`,
/// and a uniform B-spline's integral is its knot step, so the volume under the relief is
/// `h a² ((n - 3) / n)²` (the net has `n + 3` rows, three locked at each side). Its sides, and
/// their tangent planes and curvature, are the square's.
#[test]
fn a_level_height_gives_its_closed_form_volume_and_leaves_the_sides() {
    let (a, h, n) = (12.0, 0.7, 12_u32);
    let (s, spans, off) = made(&square(a), &fit(1.0, 1e-9, 12), &|_| h);
    assert_eq!(spans, [12, 12]);
    assert!(off < 1e-12, "{off}");
    // each span is a bicubic: Gauss's two points each way integrate it exactly
    let g = 0.5 / 3.0_f64.sqrt();
    let (step, mut volume) = (a / f64::from(n), 0.0);
    for i in 0..n {
        for j in 0..n {
            for x in [0.5 - g, 0.5 + g] {
                for y in [0.5 - g, 0.5 + g] {
                    let (u, v) = (
                        (f64::from(i) + x) / f64::from(n),
                        (f64::from(j) + y) / f64::from(n),
                    );
                    volume += at(&s, u, v).z * step * step * 0.25;
                }
            }
        }
    }
    let want = h * step * step * f64::from((n - 3) * (n - 3));
    assert!((volume - want).abs() < 1e-10, "{volume} against {want}");
    for t in [0.0, 0.2, 0.55, 1.0] {
        let d = s
            .derivs(0.0, t, Side::Left, Side::Left, false, 2, 2)
            .unwrap();
        for (i, row) in d.iter().enumerate() {
            for (j, v) in row.iter().enumerate().filter(|(j, _)| i + j <= 2) {
                assert!(
                    v.z.abs() < 1e-9,
                    "side at {t}, derivative ({i}, {j}): {v:?}"
                );
            }
        }
    }
}

/// A black part stays exactly where it was: two spans from the nearest detail nothing moves.
#[test]
fn a_level_part_has_no_ripple() {
    let h = |p: Vec3| if p.x < 5.0 { 0.0 } else { 1.0 };
    let (s, ..) = made(&square(10.0), &fit(0.5, 1.0, 40), &h);
    for y in [0.2, 0.5, 0.8] {
        assert_eq!(at(&s, 0.3, y).z, 0.0);
        assert!((at(&s, 0.7, y).z - 1.0).abs() < 1e-14);
    }
}

/// On a cylinder a level height is a cylinder of that much more radius, within the certified bound
/// of the polynomial form; sunk (raised inward) of that much less.
#[test]
fn a_cylinder_is_raised_along_its_radius() {
    let s = ReliefBase::Cylinder(wall(20.0, 1.5, 30.0));
    for (sense, radius) in [(1.0, 21.5), (-1.0, 18.5)] {
        let f = ReliefFit {
            // the middle of its 1.5 radians
            outward: Vec3::new(det::cos(0.75), det::sin(0.75), 0.0) * sense,
            ..fit(1.0, 1e-6, 40)
        };
        let (r, ..) = made(&s, &f, &|_| 1.5);
        for (a, b) in [(0.3, 0.3), (0.5, 0.5), (0.61, 0.7)] {
            let p = at(&r, a, b);
            // 1e-6 for the polynomial form and 1e-6 for the field
            assert!((det::hypot(p.x, p.y) - radius).abs() < 2e-6, "{p:?}");
        }
        for b in [0.0, 0.4, 1.0] {
            for a in [0.0, 1.0] {
                let p = at(&r, a, b);
                assert!((det::hypot(p.x, p.y) - 20.0).abs() < 1e-6, "{p:?}");
            }
        }
    }
}

/// A cylinder's polynomial form is within its formula of it, about `r d^4 / 384` for a span of angle `d`,
/// and that far off in the middle of a span; it starts and ends at the patch's corners and runs evenly round it. The
/// same whichever way its parameters run, its frame the surface's own.
#[test]
fn a_cylinders_polynomial_form_is_as_close_as_its_formula() {
    let r = 20.0;
    for (sweep, rise, round_first) in [
        (2.4, 7.0, true),
        (2.4, 7.0, false),
        (-5.9, 7.0, true),
        (5.9, -7.0, false),
    ] {
        let c = CylinderPatch {
            sweep,
            rise,
            round_first,
            ..wall(r, sweep, rise)
        };
        let s = c.polynomial(12, 10.0).unwrap();
        let d = sweep.abs() / 12.0;
        let bound = arc_off(r, d);
        let series = r * d * d * d * d / 384.0;
        assert!((bound / series - 1.0).abs() < d * d, "{bound} {series}");
        let mut worst = 0.0_f64;
        for i in 0..=96_u32 {
            for b in [0.0, 0.3, 1.0] {
                let a = f64::from(i) / 96.0;
                let (a, b) = if round_first { (a, b) } else { (b, a) };
                let (p, n) = surface_frame(&s, a, b).unwrap();
                let (q, m) = c.frame(a, b);
                worst = worst.max((det::hypot(p.x, p.y) - r).abs());
                assert!((p - q).length() < 2.0 * bound, "({a}, {b}): {p:?} {q:?}");
                assert!(n.dot(m) > 0.9999, "({a}, {b}): {n:?} {m:?}");
            }
        }
        assert!(
            worst <= bound + 1e-13 && worst > 0.99 * bound,
            "{worst} {bound}"
        );
        for (a, b) in [(0.0, 0.0), (1.0, 1.0)] {
            assert!((at(&s, a, b) - c.frame(a, b).0).length() < 1e-13);
        }
        let close = c.polynomial(12, 1e-7).unwrap();
        let (p, _) = surface_frame(&close, 0.51, 0.51).unwrap();
        assert!((det::hypot(p.x, p.y) - r).abs() <= 1e-7);
    }
}

/// The grid is made finer until the heights are followed, and refused with how far off it still
/// is where the most spans are not enough. Sunk past a cylinder's axis, the surface turns over.
#[test]
fn detail_is_followed_or_refused() {
    let wave = |p: Vec3| det::sin(p.x * 4.0);
    let (_, spans, off) = made(&square(10.0), &fit(1.0, 0.01, 200), &wave);
    assert!(spans[0] > 10 && off <= 0.01, "{spans:?} {off}");
    let k = Kernel::default();
    match relief(&k, &square(10.0), &fit(1.0, 0.01, 12), &wave).unwrap() {
        Relief::TooFine { deviation } => assert!(deviation > 0.01),
        other => panic!("{other:?}"),
    }
    let sunk = relief(
        &k,
        &ReliefBase::Cylinder(wall(5.0, 2.4, 10.0)),
        &fit(0.5, 0.1, 80),
        &|_| -7.0,
    )
    .unwrap();
    assert_eq!(sunk, Relief::Folds);
}

/// The outline of a rectangle: on a plane the rectangle itself; on a cylinder of radius `r` the box
/// `(w cos t + h sin t) / r` round and `w sin t + h cos t` high about the turned one.
#[test]
fn an_outline_is_the_rectangle_or_the_box_round_it() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let flat = outline(
        &Ground::Plane { normal: z },
        Vec3::new(1.0, 2.0, 3.0),
        Vec3::new(0.0, 2.0, 5.0),
        [4.0, 2.0],
    )
    .unwrap();
    let [a, _, c, _] = flat.corners;
    assert!((a - Vec3::new(2.0, 0.0, 3.0)).length() < 1e-14, "{a:?}");
    assert!((c - Vec3::new(0.0, 4.0, 3.0)).length() < 1e-14, "{c:?}");
    let g = Ground::Cylinder {
        origin: Vec3::new(0.0, 0.0, -9.0),
        axis: z,
        radius: 10.0,
    };
    let (s, c) = (0.6, 0.8);
    let o = outline(
        &g,
        Vec3::new(10.0, 0.0, 1.0),
        Vec3::new(0.0, c, s),
        [6.0, 2.0],
    )
    .unwrap();
    let (half, up) = ((6.0 * c + 2.0 * s) / 20.0, (6.0 * s + 2.0 * c) / 2.0);
    let want = Vec3::new(10.0 * det::cos(half), 10.0 * det::sin(half), 1.0 + up);
    assert!((o.corners[2] - want).length() < 1e-13, "{:?}", o.corners);
    // each arc runs from its corner to the next: its start, and its end about its own axis
    for k in [0, 2] {
        let OutlineSide::Arc {
            centre,
            axis,
            reference,
            radius,
            sweep,
        } = &o.sides[k]
        else {
            panic!("an arc")
        };
        assert!((*centre + *reference * *radius - o.corners[k]).length() < 1e-13);
        let end = *reference * det::cos(*sweep) + axis.cross(*reference) * det::sin(*sweep);
        assert!((*centre + end * *radius - o.corners[k + 1]).length() < 1e-13);
    }
    let (points, knots) = o.sides[0].spline(1e-5).unwrap().unwrap();
    assert_eq!(knots.len(), points.len() + 4);
    for (p, corner) in [(points.first(), 0), (points.last(), 1)] {
        assert!((*p.unwrap() - o.corners[corner]).length() < 1e-13);
    }
    assert_eq!(o.sides[1].spline(1e-5).unwrap(), None);
    assert!(outline(
        &g,
        Vec3::new(10.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 0.0),
        [63.0, 2.0]
    )
    .is_none());
}

/// A picture turned on a cylinder has its sides aslant in the box cut for it. The step at them is no
/// detail of the picture's: at every angle it is made on the first spans tried, raised whole from
/// four spans inside its sides and not at all from one span outside them. One too narrow for those
/// spans gets finer ones, until its middle stands at its height.
#[test]
fn a_picture_turned_on_a_cylinder_slopes_down_at_its_own_sides() {
    let (radius, long) = (25.0, 60.0);
    let on = wall(radius, 1.0, long).on;
    let centre = Vec3::new(radius, 0.0, 7.0);
    let ground = Ground::Cylinder {
        origin: on.origin,
        axis: on.axis,
        radius,
    };
    for (size, cell, narrow) in [([40.0, 26.0], 0.5, false), ([30.0, 1.5], 1.0, true)] {
        for degrees in [0.0, 3.0, 5.0, 10.0, 45.0, 80.0, 90.0, 183.0_f64] {
            let (s, c) = (
                det::sin(degrees.to_radians()),
                det::cos(degrees.to_radians()),
            );
            let laid = Laid {
                centre,
                x: Vec3::new(0.0, c, s),
                size,
            };
            let corners = outline(&ground, centre, laid.x, size).unwrap().corners;
            let start = det::atan2(corners[0].y, corners[0].x);
            let patch = CylinderPatch {
                on,
                corner: corners[0],
                sweep: -2.0 * start,
                rise: corners[2].z - corners[0].z,
                round_first: true,
            };
            // how far inside the picture's nearest side a point of the cylinder is
            let inside = |p: Vec3| {
                let (a, b) = (radius * det::atan2(p.y, p.x), p.z - centre.z);
                let (x, y) = (a * c + b * s, b * c - a * s);
                (size[0] * 0.5 - x.abs()).min(size[1] * 0.5 - y.abs())
            };
            let height = |p: Vec3| if inside(p) > -1e-9 { 1.0 } else { 0.0 };
            let fit = ReliefFit {
                outward: Vec3::new(1.0, 0.0, 0.0),
                laid: Some(laid),
                ..fit(cell, 1e-3, 240)
            };
            let base = ReliefBase::Cylinder(patch);
            let (raised, spans, off) = made(&base, &fit, &height);
            assert!(off < 1e-3, "{degrees}: {off}");
            let box_long = 2.0 * -start * radius;
            let across = u32::try_from(spans[0]).unwrap();
            let span = box_long / f64::from(across);
            if !narrow {
                assert!((span - cell).abs() < 0.02, "{degrees}: spans of {span}");
            }
            let middle = at(&raised, 0.5, 0.5);
            assert!(
                (det::hypot(middle.x, middle.y) - radius - 1.0).abs() < 0.01,
                "{degrees}: {middle:?}"
            );
            for i in 1..60_u32 {
                for j in 1..60_u32 {
                    let (a, b) = (f64::from(i) / 60.0, f64::from(j) / 60.0);
                    let (p, q) = (patch.frame(a, b).0, at(&raised, a, b));
                    let (deep, up) = (inside(p), det::hypot(q.x, q.y) - radius);
                    assert!(up > -1e-3 && up < 1.0 + 1e-3, "{degrees}: {up} at {p:?}");
                    // a span aslant is up to the square root of 2 longer
                    if deep < -1.5 * span {
                        assert!(up.abs() < 1e-5, "{degrees}: {up} at {p:?}");
                    } else if !narrow && deep > 4.5 * span {
                        assert!((up - 1.0).abs() < 1e-3, "{degrees}: {up} at {p:?}");
                    }
                }
            }
        }
    }
}
