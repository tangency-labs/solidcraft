//! Shells of a ruled loft from a circle to a slot, open at both ends, that 0.71.0 builds and main
//! refused (tangency-labs/solidcraft#38881).
#![allow(clippy::disallowed_methods)] // closed-form oracles, not ops geometry
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)] // test helpers

mod common;

use std::f64::consts::{FRAC_PI_2, PI};

use common::rel;
use solidcore_ops::sweep::railed::arc_nurbs;
use solidcore_ops::sweep::{loft, loft_runs, Curve, LoftCurve, LoftRunSection};
use solidcore_ops::CheckLevel;

/// A circle of radius `r` at the origin to a slot at `height`, moved sideways along its length by
/// `aside`, `2 (l + h)` long and `2 h` wide, its wall `t` thick inside.
#[derive(Debug, Clone, Copy)]
struct Shell {
    r: f64,
    l: f64,
    h: f64,
    aside: f64,
    height: f64,
    t: f64,
}

/// The four curves of each end, paired as the app pairs them: the slot's round, side, round and
/// side, each with the arc of the circle between the directions of its ends from the slot's middle.
fn sections(s: Shell) -> [Vec<LoftCurve>; 2] {
    let arc = |x: f64, z: f64, radius: f64, from: f64, turn: f64| {
        let start = [x + radius * from.cos(), radius * from.sin(), z];
        let (knots, points) = arc_nurbs(start, [x, 0.0, z], [0.0, 0.0, 1.0], turn).unwrap();
        LoftCurve {
            degree: 2,
            knots,
            points,
        }
    };
    let line = |x: f64, y: f64| LoftCurve {
        degree: 1,
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            [s.aside + x, y, s.height, 1.0],
            [s.aside - x, y, s.height, 1.0],
        ],
    };
    let q = s.h.atan2(s.l);
    let circle = [
        (-q, 2.0 * q),
        (q, PI - 2.0 * q),
        (PI - q, 2.0 * q),
        (PI + q, PI - 2.0 * q),
    ]
    .map(|(from, turn)| arc(0.0, 0.0, s.r, from, turn));
    let slot = [
        arc(s.aside + s.l, s.height, s.h, -FRAC_PI_2, PI),
        line(s.l, s.h),
        arc(s.aside - s.l, s.height, s.h, FRAC_PI_2, PI),
        line(-s.l, -s.h),
    ];
    let given = [circle.to_vec(), slot.to_vec()].map(|pieces| LoftRunSection {
        joins: vec![false; pieces.len()],
        pieces,
    });
    let runs = loft_runs(&given, true, true).unwrap();
    let mut out = runs
        .into_iter()
        .map(|runs| runs.into_iter().map(|run| run.curve).collect());
    [out.next().unwrap(), out.next().unwrap()]
}

/// The point and the derivative of `c` at `u` (de Boor on its homogeneous points).
fn at(c: &LoftCurve, u: f64) -> ([f64; 2], [f64; 2]) {
    let p = c.degree;
    let k = (p..c.points.len())
        .rev()
        .find(|&k| c.knots[k] <= u)
        .unwrap_or(p);
    let mut d: Vec<[f64; 4]> = (0..=p).map(|j| c.points[j + k - p]).collect();
    let mut slope = [0.0; 4];
    for r in 1..=p {
        if r == p {
            let width = c.knots[k + 1] - c.knots[k];
            slope = [0, 1, 2, 3].map(|i| (d[p][i] - d[p - 1][i]) * p as f64 / width);
        }
        for j in (r..=p).rev() {
            let (lo, hi) = (c.knots[j + k - p], c.knots[j + 1 + k - r]);
            let a = (u - lo) / (hi - lo);
            d[j] = [0, 1, 2, 3].map(|i| (1.0 - a) * d[j - 1][i] + a * d[j][i]);
        }
    }
    let (h, w) = (d[p], d[p][3]);
    let point = [h[0] / w, h[1] / w];
    (point, [0, 1].map(|i| (slope[i] - point[i] * slope[3]) / w))
}

/// The area inside the wall's outside and inside at the height `z`, from the middles of `n` equal
/// steps along each curve (its knots lie between them).
/// A ruling joins the points `a` and `b` of one parameter on the two ends. Moved in by `t`, it is
/// a curve that is followed to the height `z`; those points bound the inside there.
fn areas(s: Shell, [low, high]: &[Vec<LoftCurve>; 2], z: f64, n: u32) -> [f64; 2] {
    let mut rings = [Vec::new(), Vec::new()];
    for (low, high) in low.iter().zip(high) {
        for i in 0..n {
            let u = (f64::from(i) + 0.5) / f64::from(n);
            let ((a, da), (b, db)) = (at(low, u), at(high, u));
            let d = [b[0] - a[0], b[1] - a[1]];
            let moved = |v: f64| {
                let e = [0, 1].map(|i| da[i] + (db[i] - da[i]) * v);
                let out = [e[1] * s.height, -e[0] * s.height, e[0] * d[1] - e[1] * d[0]];
                let k = s.t / out.iter().map(|x| x * x).sum::<f64>().sqrt();
                [
                    a[0] + d[0] * v - k * out[0],
                    a[1] + d[1] * v - k * out[1],
                    s.height * v - k * out[2],
                ]
            };
            let mut v = z / s.height;
            rings[0].push([a[0] + d[0] * v, a[1] + d[1] * v]);
            for _ in 0..20 {
                let rate = (moved(v + 1e-5)[2] - moved(v - 1e-5)[2]) / 2e-5;
                v -= (moved(v)[2] - z) / rate;
            }
            let p = moved(v);
            assert!((p[2] - z).abs() < 1e-9, "{s:?} at {u}, {z}: {p:?}");
            rings[1].push([p[0], p[1]]);
        }
    }
    rings.map(|ring| {
        let next = ring.iter().cycle().skip(1);
        0.5 * ring
            .iter()
            .zip(next)
            .map(|(p, q)| p[0] * q[1] - p[1] * q[0])
            .sum::<f64>()
    })
}

/// The wall's volume: Gauss's eight heights over the areas, each area's error of the order
/// `1 / n^2` taken out from two sums.
fn volume(s: Shell, ends: &[Vec<LoftCurve>; 2]) -> f64 {
    let nodes = [
        (0.183_434_642_495_649_8, 0.362_683_783_378_362),
        (0.525_532_409_916_329, 0.313_706_645_877_887_3),
        (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
        (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
    ];
    let wall = |z: f64, n: u32| {
        let [outside, inside] = areas(s, ends, z, n);
        outside - inside
    };
    nodes
        .iter()
        .flat_map(|&(x, w)| [(x, w), (-x, w)])
        .map(|(x, w)| {
            let z = 0.5 * s.height * (1.0 + x);
            0.5 * s.height * w * (4.0 * wall(z, 400) - wall(z, 200)) / 3.0
        })
        .sum()
}

#[track_caller]
fn builds(shell: Shell) -> f64 {
    let Shell {
        aside, height, t, ..
    } = shell;
    let ends = sections(shell);
    let curves = ends.each_ref().map(|curves| {
        curves
            .iter()
            .map(|c| Curve::Nurbs {
                degree: c.degree,
                points: c
                    .points
                    .iter()
                    .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]])
                    .collect(),
                knots: c.knots.clone(),
            })
            .collect()
    });
    let body = loft(&curves, 1, true).unwrap();
    let order = body.to_record().unwrap().1;
    let open = [[0.1, 0.1, 0.0], [aside + 0.1, 0.1, height]]
        .map(|p| body.face_at(&order, p, 1e-6).unwrap().unwrap());
    solidcore_ops::shell(&body, &order, &open, -t).unwrap();
    body.check_solid().unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{shell:?}: {report}");
    let (_, order) = body.to_record().unwrap();
    assert_eq!(
        order.faces.len(),
        10,
        "{shell:?}: four walls outside, four inside and two rings"
    );
    let (got, want) = (body.volume(1e-9).unwrap(), volume(shell, &ends));
    assert!(rel(got, want) < 1e-6, "{shell:?}: {got} against {want}");
    got
}

/// One of the four shells of the issue, with the volume 0.70.0 and 0.71.0 give for the app's loft.
#[track_caller]
fn builds_as_the_app_did(r: f64, [l, h]: [f64; 2], height: f64, t: f64, app: f64) {
    let aside = 0.0;
    builds_as_the_app_does(
        Shell {
            r,
            l,
            h,
            aside,
            height,
            t,
        },
        app,
    );
}

/// `shell`, with the volume the app gives for the same loft.
#[track_caller]
fn builds_as_the_app_does(shell: Shell, app: f64) {
    let got = builds(shell);
    assert!(rel(got, app) < 1e-6, "{got} against the app's {app}");
}

#[test]
fn a_loft_from_a_circle_to_a_slot_is_shelled() {
    builds_as_the_app_did(10.0, [5.0, 5.0], 10.0, 1.0, 552.546_187_7);
}

#[test]
fn a_low_loft_from_a_circle_to_a_slot_is_shelled() {
    builds_as_the_app_did(10.0, [5.0, 5.0], 6.0, 1.0, 352.843_729_1);
}

#[test]
fn a_low_loft_from_a_circle_to_a_wide_slot_is_shelled() {
    builds_as_the_app_did(11.0, [4.0, 6.0], 6.0, 1.0, 387.162_259_0);
}

#[test]
fn a_loft_from_a_circle_to_a_slot_is_shelled_with_a_thick_wall() {
    builds_as_the_app_did(12.0, [5.0, 5.0], 10.0, 2.0, 1_229.024_548_3);
}

/// To a slot moved sideways: the cut by the upper plane comes to the side of a wall's offset, and
/// touches a knot line there 2.8e-4 mm further on, 1.3e-7 of the wall's height beside the side. The
/// trace has to go on to the knot line, though it is within the tolerance of the side already
/// (tangency-labs/solidcraft#39614).
#[test]
fn a_loft_from_a_circle_to_a_slot_moved_sideways_is_shelled() {
    let shell = Shell {
        r: 5.47,
        l: 4.14,
        h: 6.44,
        aside: 3.32,
        height: 9.86,
        t: 1.06,
    };
    builds_as_the_app_does(shell, 468.274_725_2);
}

#[test]
fn a_low_loft_from_a_circle_to_a_slot_moved_sideways_is_shelled() {
    let shell = Shell {
        r: 5.69,
        l: 5.33,
        h: 6.03,
        aside: 2.26,
        height: 6.2,
        t: 1.23,
    };
    builds_as_the_app_does(shell, 371.550_780_1);
}
