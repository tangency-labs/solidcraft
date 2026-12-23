//! A relief (`surface_cvs::relief`): a rectangle of a flat or cylindrical face raised as one spline
//! face. Every volume is against its closed form, on the relief and on what is made of it after: a
//! fillet, a hole through it, a shell.
//!
//! A level height `h` on a rectangle of `n` by `m` spans is `h Bu Bv`, `Bu` the sum of the uniform
//! cubic B-splines whose coefficients are free (all but the outer three each side): each spline's
//! integral is one knot step, so the relief holds `h A (n - 3)/n (m - 3)/m`.

#![allow(clippy::unwrap_used, clippy::disallowed_methods)] // tests: closed forms by the platform's libm

use solidcore_ops::boolean::{boolean, BooleanOp};
use solidcore_ops::surface_cvs::relief::{cut, raise, Fineness, Raised, Rect, ReliefRefused};
use solidcore_ops::{
    blend_ordered, make_box, make_cylinder, make_sphere, Blend, BlendOptions, Body, CheckLevel,
    Corners, Order,
};
use solidcore_record::brep::{Brep, Surface};
use std::f64::consts::PI;

type P3 = [f64; 3];

const PLATE: P3 = [60.0, 40.0, 10.0];
const TOP: Rect = Rect {
    centre: [30.0, 20.0, 10.0],
    x: [1.0, 0.0, 0.0],
    size: [32.0, 24.0],
};

fn plate() -> Body {
    make_box([0.0; 3], PLATE).unwrap()
}

/// The face whose outward normal at `p`, a point of it, is `n`.
fn face_at(b: &Body, p: P3, n: P3) -> usize {
    let (r, o) = b.to_record().unwrap();
    (0..r.faces.len())
        .find(|&f| {
            let m = b
                .probe(&o, "relief test", |q| q.outward_normal(f, p))
                .unwrap();
            m.is_some_and(|m| m.iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-6))
        })
        .unwrap()
}

fn fine(cell: f64, tolerance: f64) -> Fineness {
    Fineness {
        cell,
        tolerance,
        max_spans: 120,
    }
}

/// `rect` of face `face` of `b` raised by `height`: the body, its order, its record, and what was
/// made. Checked at every level.
fn raised(
    b: &Body,
    face: usize,
    rect: &Rect,
    fine: &Fineness,
    height: &dyn Fn(P3) -> f64,
) -> Result<(Body, Order, Brep, Raised), ReliefRefused> {
    let (_, order) = b.to_record()?;
    let (cut, piece) = cut(b, &order, face, rect)?;
    let (record, how) = raise(&cut.to_record()?.0, piece, rect, fine, height)?;
    let (body, order) = Body::from_record(&record, true)?;
    let report = body.check(CheckLevel::All)?;
    assert!(report.is_valid(), "{}", report.text);
    Ok((body, order, record, how))
}

fn sorted(mut spans: [usize; 2]) -> [usize; 2] {
    spans.sort_unstable();
    spans
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-7).unwrap()
}

fn close(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "{got}, not {want}");
}

/// The share of a level height that `n` spans hold.
fn share(n: usize) -> f64 {
    let n = f64::from(u32::try_from(n).unwrap());
    (n - 3.0) / n
}

/// A turned rectangle on a plate, raised and sunk: the closed-form volume, and only the one face
/// is new. Every other face is still on its own plane.
#[test]
fn a_flat_relief_adds_its_closed_form_volume() {
    let rect = Rect {
        x: [0.8, 0.6, 0.0],
        size: [24.0, 16.0],
        ..TOP
    };
    for h in [1.5, -1.5] {
        let b = plate();
        let top = face_at(&b, TOP.centre, [0.0, 0.0, 1.0]);
        let (body, _, record, how) = raised(&b, top, &rect, &fine(1.0, 1e-6), &|_| h).unwrap();
        // which way of the two the spline's first runs is the outline's
        assert_eq!((sorted(how.spans), record.faces.len()), ([16, 24], 7));
        assert!(how.deviation < 1e-9);
        let planes = record.faces.iter();
        let planes = planes
            .filter(|f| matches!(f.surface, Surface::Plane { .. }))
            .count();
        assert_eq!(planes, 6);
        let added = h * 24.0 * 16.0 * share(24) * share(16);
        close(volume(&body), 24000.0 + added, 1e-5);
    }
}

/// The four upright edges of the plate rounded, and a hole drilled through the level middle of the
/// relief: each takes what it takes of a plate, the hole of the raised height.
#[test]
fn a_relief_can_be_filleted_and_drilled() {
    let h = 1.5;
    let b = plate();
    let top = face_at(&b, TOP.centre, [0.0, 0.0, 1.0]);
    let (body, order, record, _) = raised(&b, top, &TOP, &fine(1.0, 1e-6), &|_| h).unwrap();
    let whole = 24000.0 + h * 32.0 * 24.0 * share(32) * share(24);
    close(volume(&body), whole, 1e-5);
    let hole = make_cylinder([30.0, 20.0, -5.0], 4.0, 30.0).unwrap();
    let drilled = boolean(body.copy().unwrap(), hole, BooleanOp::Subtract);
    let drilled = drilled.unwrap().unwrap();
    close(volume(&drilled), whole - 16.0 * PI * (10.0 + h), 1e-4);
    let at = |v: u32| record.vertices[usize::try_from(v).unwrap()].point;
    let upright: Vec<usize> = (record.edges.iter().enumerate())
        .filter(|(_, e)| {
            let [a, b] = e.vertices.map(at);
            a[0] == b[0] && a[1] == b[1] && a[2] != b[2]
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(upright.len(), 4);
    blend_ordered(
        &body,
        &order,
        Blend::Round,
        &upright,
        &[3.0; 4],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    close(volume(&body), whole - (4.0 - PI) * 9.0 * 10.0, 1e-4);
}

/// The sum of the free splines and its two derivatives at `x` of `[0, n]`, the knots the whole
/// numbers.
fn level(x: f64, n: usize) -> [f64; 3] {
    free(x, n, &|_| 1.0)
}

/// The same with the free spline whose peak is at knot `k` taken `weight(k)` times.
fn free(x: f64, n: usize, weight: &dyn Fn(f64) -> f64) -> [f64; 3] {
    // the free splines start at knots 0 .. n - 4 (their peaks two steps on): all but three each side
    let mut out = [0.0; 3];
    for k in 0..n - 3 {
        let first = f64::from(u32::try_from(k).unwrap());
        let (t, weight) = (x - first, weight(first + 2.0));
        // the cubic B-spline on 0..4 by its truncated powers
        for (j, c) in [1.0, -4.0, 6.0, -4.0, 1.0].into_iter().enumerate() {
            let c = c * weight;
            let y = t - f64::from(u32::try_from(j).unwrap());
            if y > 0.0 {
                out[0] += c * y * y * y / 6.0;
                out[1] += c * y * y / 2.0;
                out[2] += c * y;
            }
        }
    }
    out
}

/// A shell 1 thick, open at the bottom. The wall under the relief lies between the raised face `S`
/// and the face 1 inside it; by Steiner's formula it holds `A - M + K/3`, `A` the area of `S`, `M`
/// the integral of its mean curvature (positive where it bulges out), and `K` that of its Gauss
/// curvature, which is 0: `S` has one normal all along its boundary. Under a flat face it holds the
/// rectangle's area. `A` and `M` are integrated here from the splines themselves.
#[test]
fn a_relief_can_be_shelled() {
    let (h, n, m) = (1.0, 16_usize, 12_usize);
    let b = plate();
    let top = face_at(&b, TOP.centre, [0.0, 0.0, 1.0]);
    let (body, order, _, how) = raised(&b, top, &TOP, &fine(2.0, 1e-6), &|_| h).unwrap();
    assert_eq!(sorted(how.spans), [m, n]);
    let bottom = face_at(&body, [30.0, 20.0, 0.0], [0.0, 0.0, -1.0]);
    solidcore_ops::offset::shell(&body, &order, &[bottom], -1.0).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let (mut area, mut mean) = (0.0, 0.0);
    let steps = 40_u32;
    let cell = 2.0 / f64::from(steps);
    let count = |n: usize| u32::try_from(n).unwrap() * steps;
    for i in 0..count(n) {
        let u = level((f64::from(i) + 0.5) / f64::from(steps), n);
        for j in 0..count(m) {
            let v = level((f64::from(j) + 0.5) / f64::from(steps), m);
            // the spans are 2 long
            let (zx, zy) = (h * u[1] * v[0] / 2.0, h * u[0] * v[1] / 2.0);
            let (zxx, zyy) = (h * u[2] * v[0] / 4.0, h * u[0] * v[2] / 4.0);
            let zxy = h * u[1] * v[1] / 4.0;
            let w = (1.0 + zx * zx + zy * zy).sqrt();
            area += w * cell * cell;
            let bend = (1.0 + zy * zy) * zxx - 2.0 * zx * zy * zxy + (1.0 + zx * zx) * zyy;
            mean -= bend / (2.0 * w * w) * cell * cell;
        }
    }
    let flat = 60.0 * 40.0 * 10.0 - 58.0 * 38.0 * 9.0;
    close(volume(&body), flat - 32.0 * 24.0 + area - mean, 2e-3);
}

/// A wall thicker than the raised face curves is refused, naming the least radius it curves at on
/// the wall's side: that of the level relief's own splines, `1 / k` for the largest principal
/// curvature `k` of `z = h Bu Bv`, bulging out. A wall under it builds.
#[test]
fn a_shell_thicker_than_a_relief_curves_names_its_least_radius() {
    let (h, n, m) = (3.0, 16_usize, 12_usize);
    let b = plate();
    let top = face_at(&b, TOP.centre, [0.0, 0.0, 1.0]);
    let (body, order, _, how) = raised(&b, top, &TOP, &fine(2.0, 1e-6), &|_| h).unwrap();
    assert_eq!(sorted(how.spans), [m, n]);
    let (mut least, steps) = (f64::INFINITY, 40_u32);
    let count = |n: usize| u32::try_from(n).unwrap() * steps;
    for i in 0..=count(n) {
        let u = level(f64::from(i) / f64::from(steps), n);
        for j in 0..=count(m) {
            let v = level(f64::from(j) / f64::from(steps), m);
            // the spans are 2 long
            let (zx, zy) = (h * u[1] * v[0] / 2.0, h * u[0] * v[1] / 2.0);
            let (zxx, zyy) = (h * u[2] * v[0] / 4.0, h * u[0] * v[2] / 4.0);
            let zxy = h * u[1] * v[1] / 4.0;
            let w = (1.0 + zx * zx + zy * zy).sqrt();
            let mean = -((1.0 + zy * zy) * zxx - 2.0 * zx * zy * zxy + (1.0 + zx * zx) * zyy)
                / (2.0 * w * w * w);
            let gauss = (zxx * zyy - zxy * zxy) / (w * w * w * w);
            let bend = mean + (mean * mean - gauss).max(0.0).sqrt();
            if bend > 0.0 {
                least = least.min(1.0 / bend);
            }
        }
    }
    let bottom = face_at(&body, [30.0, 20.0, 0.0], [0.0, 0.0, -1.0]);
    let refused = solidcore_ops::offset::shell(&body, &order, &[bottom], -1.5 * least);
    let Err(solidcore_ops::Error::WallFolds {
        largest: Some(largest),
        at: Some(_),
    }) = refused
    else {
        panic!("a wall of 1.5 radii folds: {refused:?}");
    };
    // the grid's least is no less than the face's, and close to it
    assert!(
        largest <= least * (1.0 + 1e-6) && largest > 0.99 * least,
        "{largest} {least}"
    );
    solidcore_ops::offset::shell(&body, &order, &[bottom], -0.8 * least).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
}

/// What a relief level at `h` adds round a cylinder of radius `r`, `n` spans round and `m` along.
/// Square to the axis the raised curve is `P + t w`: `P` the circle, `t` the height the splines along
/// the axis give, and `w` the free splines round it, each times the normal at its peak and
/// `(8 - 2 cos d) / 6` (what the quasi-interpolant makes of a normal that turns by `d` a span). Its
/// ends stay, so by Green's formula the area between the two is
/// `t int w x P' + t^2 / 2 int w x w'`, and `t` and `t^2` are integrated along the axis.
fn round_volume(r: f64, h: f64, [w, l]: [f64; 2], [n, m]: [usize; 2]) -> f64 {
    let steps = 100_u32;
    let places = |n: usize| {
        let count = u32::try_from(n).unwrap() * steps;
        (0..count).map(move |i| (f64::from(i) + 0.5) / f64::from(steps))
    };
    let cell = 1.0 / f64::from(steps);
    let d = w / r / f64::from(u32::try_from(n).unwrap());
    let made = (8.0 - 2.0 * d.cos()) / 6.0;
    let (mut first, mut second) = (0.0, 0.0);
    for u in places(n) {
        let x = free(u, n, &|k| made * (d * k).cos());
        let y = free(u, n, &|k| made * (d * k).sin());
        let (px, py) = (-r * d * (d * u).sin(), r * d * (d * u).cos());
        first += (x[0] * py - y[0] * px) * cell;
        second += (x[0] * y[1] - y[0] * x[1]) * 0.5 * cell;
    }
    let along = l / f64::from(u32::try_from(m).unwrap()) * cell;
    let (mut once, mut twice) = (0.0, 0.0);
    for v in places(m) {
        let t = h * level(v, m)[0];
        once += t * along;
        twice += t * t * along;
    }
    first * once + second * twice
}

/// A relief round a third of a cylinder and one round two thirds of it, raised and sunk.
#[test]
fn a_relief_on_a_cylinder_adds_its_closed_form_volume() {
    let r = 25.0;
    for (w, h) in [(50.0, 2.0), (50.0, -2.0), (100.0, 2.0)] {
        let b = make_cylinder([0.0; 3], r, 40.0).unwrap();
        let side = face_at(&b, [0.0, r, 20.0], [0.0, 1.0, 0.0]);
        let rect = Rect {
            centre: [0.0, r, 20.0],
            x: [-1.0, 0.0, 0.0],
            size: [w, 20.0],
        };
        let (body, _, record, how) = raised(&b, side, &rect, &fine(2.0, 1e-3), &|_| h).unwrap();
        // the spans are 2 long each way: it runs evenly round
        let [m, n] = sorted(how.spans);
        assert_eq!(
            (m, 2 * n, record.faces.len()),
            (10, if w > 60.0 { 100 } else { 50 }, 4)
        );
        let whole = PI * r * r * 40.0 + round_volume(r, h, [w, 20.0], [n, m]);
        // the cylinder's spline form is within an eighth of the body's tolerance of it
        close(volume(&body), whole, 1e-5 * w * 20.0);
    }
}

/// The same relief wherever it is round the cylinder, its seam under it too.
#[test]
fn a_relief_lies_across_a_cylinders_seam() {
    let size = [20.0, 20.0];
    for k in 0..8 {
        let (s, c) = (f64::from(k) * PI / 4.0).sin_cos();
        let b = make_cylinder([0.0; 3], 25.0, 40.0).unwrap();
        let centre = [25.0 * c, 25.0 * s, 20.0];
        let side = face_at(&b, centre, [c, s, 0.0]);
        let rect = Rect {
            centre,
            x: [-s, c, 0.0],
            size,
        };
        let (body, ..) = raised(&b, side, &rect, &fine(2.0, 1e-3), &|_| 1.0).unwrap();
        let whole = PI * 625.0 * 40.0 + round_volume(25.0, 1.0, size, [10, 10]);
        close(volume(&body), whole, 1e-5 * 400.0);
    }
}

/// A plain picture turned on a cylinder is raised as it is straight, whatever the angle: its own sides
/// are no detail that needs finer spans, and it adds the same volume (its spans, and so its slope, are
/// the same size to a hundredth; the box round it is what grows).
#[test]
fn a_plain_picture_is_raised_alike_at_every_angle_on_a_cylinder() {
    let (r, size) = (25.0, [40.0, 26.0]);
    let centre = [r, 0.0, 30.0];
    let mut straight = None;
    for degrees in [0.0, 3.0, 5.0, 10.0, 30.0, 45.0, 87.0, 90.0_f64] {
        let (s, c) = degrees.to_radians().sin_cos();
        let b = make_cylinder([0.0; 3], r, 60.0).unwrap();
        let side = face_at(&b, centre, [1.0, 0.0, 0.0]);
        let rect = Rect {
            centre,
            x: [0.0, c, s],
            size,
        };
        // white on the picture, nothing past its sides
        let white = |p: P3| {
            let (a, z) = (r * p[1].atan2(p[0]), p[2] - 30.0);
            let (x, y) = (a * c + z * s, z * c - a * s);
            if x.abs() < size[0] / 2.0 + 1e-6 && y.abs() < size[1] / 2.0 + 1e-6 {
                1.0
            } else {
                0.0
            }
        };
        let (body, _, _, how) = raised(&b, side, &rect, &fine(0.5, 0.02), &white).unwrap();
        // the spans asked: none made finer
        let around = size[0] * c + size[1] * s;
        let most = f64::from(u32::try_from(how.spans[0].max(how.spans[1])).unwrap());
        let long = around.max(size[0] * s + size[1] * c);
        assert!((most - long / 0.5).abs() < 1.01, "{degrees}: {how:?}");
        let added = volume(&body) - PI * r * r * 60.0;
        let first = *straight.get_or_insert(added);
        assert!(
            (added / first - 1.0).abs() < 0.01,
            "{degrees}: {added}, not {first}"
        );
    }
}

/// What is not made says why, and leaves nothing behind.
#[test]
fn a_relief_is_refused_with_its_reason() {
    let refused = |b: &Body, at: P3, n: P3, rect: Rect, f: Fineness, h: &dyn Fn(P3) -> f64| {
        raised(b, face_at(b, at, n), &rect, &f, h)
            .map(|(.., how)| how)
            .unwrap_err()
    };
    let up = [0.0, 0.0, 1.0];
    let coarse = fine(2.0, 0.01);
    let level = |_: P3| 1.0;
    let wide = Rect {
        size: [70.0, 24.0],
        ..TOP
    };
    assert_eq!(
        refused(&plate(), TOP.centre, up, wide, coarse, &level),
        ReliefRefused::PastFace
    );
    let hole = make_cylinder([20.0, 20.0, -5.0], 4.0, 30.0).unwrap();
    let drilled = boolean(plate(), hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert_eq!(
        refused(&drilled, TOP.centre, up, TOP, coarse, &level),
        ReliefRefused::PastFace
    );
    // 9 deep leaves a skin of 1 under it; 11 deep comes out below, and 10 lies in the bottom
    let deep = |h: f64| {
        let b = plate();
        let top = face_at(&b, TOP.centre, up);
        raised(&b, top, &TOP, &coarse, &|_| -h).map(|_| ())
    };
    assert_eq!(deep(9.0), Ok(()));
    assert_eq!(deep(11.0), Err(ReliefRefused::NotSolid));
    assert_eq!(deep(10.0), Err(ReliefRefused::NotSolid));
    let ripple = |p: P3| (p[0] * 40.0).sin();
    let e = refused(&plate(), TOP.centre, up, TOP, coarse, &ripple);
    assert!(
        matches!(e, ReliefRefused::TooFine { deviation } if deviation > 0.01),
        "{e:?}"
    );
    let ball = make_sphere([0.0; 3], 10.0).unwrap();
    let small = Rect {
        centre: [10.0, 0.0, 0.0],
        x: [0.0, 1.0, 0.0],
        size: [4.0, 4.0],
    };
    assert_eq!(
        refused(&ball, small.centre, [1.0, 0.0, 0.0], small, coarse, &level),
        ReliefRefused::Surface
    );
    let rod = make_cylinder([0.0; 3], 5.0, 40.0).unwrap();
    let round = Rect {
        centre: [5.0, 0.0, 20.0],
        x: [0.0, 1.0, 0.0],
        size: [32.0, 10.0],
    };
    let out = [1.0, 0.0, 0.0];
    assert_eq!(
        refused(&rod, round.centre, out, round, coarse, &level),
        ReliefRefused::AllRound
    );
    let dent = Rect {
        size: [12.0, 12.0],
        ..round
    };
    let folded = refused(&rod, round.centre, out, dent, fine(0.5, 0.1), &|_| -7.0);
    assert_eq!(folded, ReliefRefused::Folds);
}

/// A relief never runs through a part of the body it does not see from its own points: a blind hole
/// from below, a tenth of a span wide or wider, wherever it is; one that ends in a ball; a hollow the
/// raised face goes right past. One that stays above each is made, at its closed form.
#[test]
fn a_relief_sunk_into_a_hidden_hollow_is_refused() {
    let size = [120.0, 80.0];
    let rect = Rect {
        centre: [70.0, 45.0, 10.0],
        x: [1.0, 0.0, 0.0],
        size,
    };
    let less = |tool: Body| {
        let plate = make_box([0.0; 3], [140.0, 90.0, 10.0]).unwrap();
        boolean(plate, tool, BooleanOp::Subtract).unwrap().unwrap()
    };
    let sunk = |b: &Body, h: f64| {
        let top = face_at(b, [5.0, 5.0, 10.0], [0.0, 0.0, 1.0]);
        raised(b, top, &rect, &fine(1.0, 1e-3), &|_| -h).map(|(body, ..)| volume(&body))
    };
    let hole = |x: f64, y: f64, r: f64| less(make_cylinder([x, y, -1.0], r, 9.0).unwrap());
    let ball = |z: f64, r: f64| less(make_sphere([70.0, 45.0, z], r).unwrap());
    // each hollow stays clear of a face sunk 1, and is reached or passed by one sunk 3
    for (name, b) in [
        ("r 1.5", hole(70.0, 45.0, 1.5)),
        ("r 0.5", hole(71.0, 46.0, 0.5)),
        ("r 0.2", hole(71.1, 45.9, 0.2)),
        ("a ball cut through", ball(7.0, 0.4)),
        ("a ball gone past", ball(8.5, 0.3)),
    ] {
        assert_eq!(sunk(&b, 3.0), Err(ReliefRefused::NotSolid), "{name}");
        let clear = sunk(&b, 1.0).unwrap();
        close(clear, volume(&b) - 9600.0 * share(120) * share(80), 1e-3);
    }
}

/// A relief over the whole of a round, or reaching its ends, is refused by name.
#[test]
fn a_relief_that_reaches_a_cylinders_ends_is_refused() {
    let b = make_cylinder([0.0; 3], 25.0, 40.0).unwrap();
    let side = face_at(&b, [0.0, 25.0, 20.0], [0.0, 1.0, 0.0]);
    let rect = Rect {
        centre: [0.0, 25.0, 20.0],
        x: [-1.0, 0.0, 0.0],
        size: [30.0, 40.0],
    };
    let made = raised(&b, side, &rect, &fine(2.0, 1e-3), &|_| 1.0).map(|_| ());
    assert_eq!(made, Err(ReliefRefused::PastFace));
}

/// A relief over the whole of a face that runs smoothly into rounds all about it: the rounds share its
/// sides and lie close beside it, and none of them is taken as met.
#[test]
fn a_relief_between_rounds_is_not_taken_as_meeting_them() {
    let b = plate();
    let (record, order) = b.to_record().unwrap();
    let rim: Vec<usize> = (record.edges.iter().enumerate())
        .filter(|(_, e)| {
            e.vertices
                .iter()
                .all(|&v| record.vertices[usize::try_from(v).unwrap()].point[2] == 10.0)
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(rim.len(), 4);
    blend_ordered(
        &b,
        &order,
        Blend::Round,
        &rim,
        &[2.0; 4],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    let whole = Rect {
        size: [56.0, 36.0],
        ..TOP
    };
    for h in [1.5, -1.5] {
        let top = face_at(&b, [30.0, 20.0, 10.0], [0.0, 0.0, 1.0]);
        let (body, ..) = raised(&b, top, &whole, &fine(1.0, 1e-3), &|_| h).unwrap();
        close(
            volume(&body),
            volume(&b) + h * 2016.0 * share(56) * share(36),
            1e-3,
        );
    }
}

/// The same on a cylinder: a ball inside it that the face sunk 3 cuts through, and one it goes past.
#[test]
fn a_relief_sunk_into_a_cylinders_hidden_hollow_is_refused() {
    let rect = Rect {
        centre: [0.0, 25.0, 20.0],
        x: [-1.0, 0.0, 0.0],
        size: [30.0, 24.0],
    };
    for (name, at) in [("cut through", 22.0), ("gone past", 23.0)] {
        let whole = make_cylinder([0.0; 3], 25.0, 40.0).unwrap();
        let ball = make_sphere([0.2, at, 20.3], 0.4).unwrap();
        let b = boolean(whole, ball, BooleanOp::Subtract).unwrap().unwrap();
        let side = face_at(&b, [0.0, 25.0, 20.0], [0.0, 1.0, 0.0]);
        let sunk = |h: f64| raised(&b, side, &rect, &fine(1.0, 1e-3), &|_| -h).map(|_| ());
        assert_eq!(sunk(3.0), Err(ReliefRefused::NotSolid), "{name}");
        assert_eq!(sunk(1.0), Ok(()), "{name}");
    }
}

/// A picture small against its face is cut out of it and raised as any other: in the middle, turned, off
/// the middle, and round a long cylinder.
#[test]
fn a_relief_small_against_its_face_is_raised() {
    let up = |b: &Body, at: P3, n: P3, rect: &Rect, cell: f64| {
        let (body, _, _, how) =
            raised(b, face_at(b, at, n), rect, &fine(cell, 1e-3), &|_| 1.0).unwrap();
        (volume(&body) - volume(b), how.spans)
    };
    let wide = make_box([0.0; 3], [600.0, 400.0, 10.0]).unwrap();
    for (centre, x, size) in [
        ([300.0, 200.0, 10.0], [1.0, 0.0, 0.0], [30.0, 20.0]),
        ([300.0, 200.0, 10.0], [0.8, 0.6, 0.0], [30.0, 20.0]),
        ([300.0, 200.0, 10.0], [1.0, 0.0, 0.0], [3.0, 2.0]),
        ([171.0, 93.0, 10.0], [1.0, 0.0, 0.0], [6.0, 4.0]),
    ] {
        let rect = Rect { centre, x, size };
        let (added, [n, m]) = up(
            &wide,
            [5.0, 5.0, 10.0],
            [0.0, 0.0, 1.0],
            &rect,
            size[0] / 20.0,
        );
        close(added, size[0] * size[1] * share(n) * share(m), 1e-3);
    }
    let long = make_cylinder([0.0; 3], 25.0, 2000.0).unwrap();
    let rect = Rect {
        centre: [0.0, 25.0, 1000.0],
        x: [-1.0, 0.0, 0.0],
        size: [6.0, 4.0],
    };
    let (added, _) = up(&long, [0.0, 25.0, 1000.0], [0.0, 1.0, 0.0], &rect, 0.3);
    assert!(added > 12.0 && added < 24.0 * 26.0 / 25.0, "{added}");
}

/// Whether each of `before`'s surfaces and points is in `after` as it was, and, unless the picture
/// is `flush` with a side and so shares its edges, each of its edges too.
fn untouched(before: &Brep, after: &Brep, flush: bool) -> bool {
    let faces = |b: &Brep, f: &Surface| b.faces.iter().filter(|g| g.surface == *f).count();
    let points = |b: &Brep, p: P3| b.vertices.iter().filter(|v| v.point == p).count();
    (before.faces.iter()).all(|f| faces(before, &f.surface) == faces(after, &f.surface))
        && (before.vertices.iter()).all(|v| points(after, v.point) == 1)
        && (flush
            || (before.edges.iter()).all(|e| {
                (after.edges.iter()).any(|g| g.curve == e.curve && g.interval == e.interval)
            }))
}

/// Pictures of 6 by 4 and 30 by 20 on plates from 100 x 100 to 2000 x 1000: in the middle, a
/// millimetre from an edge and from a corner, and flush with them. Each adds its closed form and one
/// face, and leaves the rest of the plate as it was.
#[test]
fn a_relief_anywhere_on_plates_of_any_size_leaves_the_rest() {
    for [l, w] in [
        [100.0, 100.0],
        [500.0, 300.0],
        [1000.0, 1000.0],
        [2000.0, 1000.0],
    ] {
        let b = make_box([0.0; 3], [l, w, 10.0]).unwrap();
        let before = b.to_record().unwrap().0;
        let top = face_at(&b, [l / 3.0, w / 3.0, 10.0], [0.0, 0.0, 1.0]);
        for size in [[6.0, 4.0], [30.0, 20.0]] {
            let [x, y] = size.map(|s| s / 2.0);
            for (at, flush) in [
                ([l / 2.0, w / 2.0], false),
                ([l / 2.0, y + 1.0], false),
                ([l - x - 1.0, w - y - 1.0], false),
                ([l / 2.0, y], true),
                ([l - x, w - y], true),
            ] {
                let rect = Rect {
                    centre: [at[0], at[1], 10.0],
                    x: [1.0, 0.0, 0.0],
                    size,
                };
                let what = format!("{size:?} at {at:?} on {l} x {w}");
                let made = raised(&b, top, &rect, &fine(size[0] / 20.0, 1e-3), &|_| 1.0);
                let (body, _, after, how) = made.unwrap_or_else(|e| panic!("{what}: {e:?}"));
                assert_eq!(after.faces.len(), before.faces.len() + 1, "{what}");
                assert!(untouched(&before, &after, flush), "{what}");
                let added = size[0] * size[1] * share(how.spans[0]) * share(how.spans[1]);
                let got = volume(&body) - l * w * 10.0;
                assert!((got - added).abs() < 1e-3, "{what}: {got}, not {added}");
            }
        }
    }
}

/// The same round cylinders from 40 to 2000 long: in the middle and a millimetre from an end.
#[test]
fn a_relief_anywhere_on_long_cylinders_leaves_the_rest() {
    for (r, l) in [(25.0, 40.0), (25.0, 500.0), (25.0, 2000.0), (200.0, 1000.0)] {
        let b = make_cylinder([0.0; 3], r, l).unwrap();
        let before = b.to_record().unwrap().0;
        let side = face_at(&b, [0.0, r, l / 3.0], [0.0, 1.0, 0.0]);
        for size in [[6.0, 4.0], [30.0, 20.0]] {
            for z in [l / 2.0, l - size[1] / 2.0 - 1.0] {
                let rect = Rect {
                    centre: [0.0, r, z],
                    x: [-1.0, 0.0, 0.0],
                    size,
                };
                let what = format!("{size:?} at {z} on r {r} x {l}");
                let made = raised(&b, side, &rect, &fine(size[0] / 20.0, 1e-3), &|_| 1.0);
                let (body, _, after, how) = made.unwrap_or_else(|e| panic!("{what}: {e:?}"));
                assert_eq!(after.faces.len(), before.faces.len() + 1, "{what}");
                assert!(untouched(&before, &after, false), "{what}");
                // the spans are as long as wide, so more of them run the longer way: round
                let [m, n] = sorted(how.spans);
                let added = round_volume(r, 1.0, size, [n, m]);
                let got = volume(&body) - PI * r * r * l;
                assert!((got - added).abs() < 0.01, "{what}: {got}, not {added}");
            }
        }
    }
}
