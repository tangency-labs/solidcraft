#![allow(
    clippy::all,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used,
    dead_code,
    unused
)]
#[path = "../tests/common/mod.rs"]
mod common;
use common::{all_fixes, edge_at};
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{
    blend, chamfer_sides_facing, make_box, Blend, Body, BooleanOp, ChamferSecond, CheckLevel,
    Corners,
};

type P3 = [f64; 3];
fn line(start: P3, end: P3) -> Curve {
    Curve::Line { start, end }
}
fn sweep(p: &[Curve], dir: P3, l: f64) -> Body {
    extrude(p, dir, l, 0.0, DraftCorner::Curvature, true).unwrap()
}
fn cut(a: Body, b: Body) -> Body {
    solidcore_ops::boolean::boolean(a, b, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}
fn within(b: &Body, c: P3, s: P3) -> f64 {
    let slab = make_box(c, s).unwrap();
    solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
        .volume(1e-12)
        .unwrap()
}
fn bulged(x: f64, a: [f64; 2], b: [f64; 2], rise: f64) -> Curve {
    let (dy, dz) = (b[0] - a[0], b[1] - a[1]);
    let chord = dy.hypot(dz);
    let radius = (chord * chord / 4.0 + rise * rise) / (2.0 * rise.abs());
    let side = rise.signum();
    let off = side * (radius - rise.abs()) / chord;
    let (y, z) = (
        (a[0] + b[0]) / 2.0 - dz * off,
        (a[1] + b[1]) / 2.0 + dy * off,
    );
    Curve::Arc {
        center: [x, y, z],
        axis: [side, 0.0, 0.0],
        reference: [0.0, (a[0] - y) / radius, (a[1] - z) / radius],
        radius,
        start: 0.0,
        end: 2.0 * (chord / 2.0 / radius).asin(),
    }
}
fn chamfer(b: &Body, m: &[usize], d: [f64; 2]) -> Result<(), String> {
    if d[0] == d[1] {
        blend(b, Blend::Chamfer, m, &[d[0]], &[], Corners::Filled)
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    } else {
        chamfer_sides_facing(b, m, d[0], ChamferSecond::Distance(d[1]), [0.0, 0.0, 1.0])
            .map_err(|e| format!("{e:?}"))
    }
}
/// Chamfer the chain from `at`; compare 10 mm of the straight part with the single edge on `plain`.
fn run(what: &str, plain: &Body, before: &Body, at: P3, d: [f64; 2]) {
    let after = before.copy().unwrap();
    let chain =
        solidcore_ops::tangent_chain(&after, None, &[edge_at(&after, at)], &[], 0.17).unwrap();
    let n = chain.members.len();
    let slab = ([-35.0, -14.0, -1.0], [10.0, 40.0, 12.0]);
    let alone = plain.copy().unwrap();
    let e = edge_at(&alone, at);
    let single = chamfer(&alone, &[e], d);
    let want = within(plain, slab.0, slab.1) - within(&alone, slab.0, slab.1);
    match chamfer(&after, &chain.members, d) {
        Ok(()) => {
            let got = within(before, slab.0, slab.1) - within(&after, slab.0, slab.1);
            let valid = after.check(CheckLevel::All).unwrap().is_valid();
            println!("R {what} {d:?} n={n} BUILT straight/alone={:.5} valid={valid} single={single:?} note={:?}", got / want, blend::take_narrow_rim_chamfer());
        }
        Err(e) => println!("R {what} {d:?} n={n} REFUSED {e} single={}", single.is_ok()),
    }
}
fn guarded(what: &str, f: impl FnOnce() + std::panic::UnwindSafe) {
    if let Err(e) = std::panic::catch_unwind(f) {
        let m = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
        println!("R {what} PANIC {m:?}");
    }
}

#[test]
fn zz_probe() {
    all_fixes();
    let up = [0.0, 0.0, 1.0];
    // 1: flat top, side a cylinder of radius 5 square to it at the edge, square end rounded 2
    let x = -40.0;
    let ridge = || {
        let (s, c) = std::f64::consts::FRAC_PI_3.sin_cos();
        let foot = [x, -3.0 - 5.0 * c, 8.0 - 5.0 * s];
        let p = [
            Curve::Arc {
                center: [x, -3.0, 8.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, -1.0, 0.0],
                radius: 5.0,
                start: 0.0,
                end: std::f64::consts::FRAC_PI_3,
            },
            line(foot, [x, 8.0, foot[2]]),
            line([x, 8.0, foot[2]], [x, 8.0, 8.0]),
            line([x, 8.0, 8.0], [x, -8.0, 8.0]),
        ];
        sweep(&p, [1.0, 0.0, 0.0], 60.0)
    };
    for d in [
        [1.0, 0.3],
        [2.0, 1.0],
        [2.3, 1.0],
        [2.7, 1.0],
        [3.0, 1.0],
        [3.0, 0.5],
        [0.8, 0.8],
        [1.0, 1.0],
    ] {
        guarded("half-round", move || {
            let plain = ridge();
            let before = plain.copy().unwrap();
            let e = edge_at(&before, [20.0, 2.0, 8.0]);
            blend(&before, Blend::Round, &[e], &[2.0], &[], Corners::Filled).unwrap();
            run("half-round R5", &plain, &before, [-30.0, -8.0, 8.0], d);
        });
    }
    // 2: arc side R 16.25; the end's round starts at a turn of `a` degrees
    let bar = |w: f64, top: f64, rise: f64| {
        let c = [[-8.0, 0.0], [w - 8.0, 0.0], [w - 8.0, 8.0], [-8.0, 8.0]];
        let l = |a: [f64; 2], b: [f64; 2]| line([x, a[0], a[1]], [x, b[0], b[1]]);
        let t = if top == 0.0 {
            l(c[2], c[3])
        } else {
            bulged(x, c[2], c[3], top)
        };
        sweep(
            &[l(c[0], c[1]), l(c[1], c[2]), t, bulged(x, c[3], c[0], rise)],
            [1.0, 0.0, 0.0],
            60.0,
        )
    };
    for a in [0.0_f64, 1.0, 3.0, 6.0] {
        for d in [[0.2, 0.2], [0.8, 0.8], [1.5, 1.5], [0.8, 0.79]] {
            guarded("turn", move || {
                let plain = bar(16.0, 0.0, 0.5);
                let (s, c) = a.to_radians().sin_cos();
                let (cx, cz, y) = (10.0, 8.0 - 2.0 * c, -20.0);
                let from = [cx + 2.0 * s, y, 8.0];
                // from +z towards +x: a turn about +y
                let p = [
                    Curve::Arc {
                        center: [cx, y, cz],
                        axis: [0.0, 1.0, 0.0],
                        reference: [s, 0.0, c],
                        radius: 2.0,
                        start: 0.0,
                        end: std::f64::consts::FRAC_PI_2 - a.to_radians(),
                    },
                    line([cx + 2.0, y, cz], [cx + 2.0, y, -5.0]),
                    line([cx + 2.0, y, -5.0], [40.0, y, -5.0]),
                    line([40.0, y, -5.0], [40.0, y, 15.0]),
                    line([40.0, y, 15.0], [from[0], y, 15.0]),
                    line([from[0], y, 15.0], from),
                ];
                let before = cut(plain.copy().unwrap(), sweep(&p, [0.0, 1.0, 0.0], 60.0));
                run(&format!("turn {a}"), &plain, &before, [-30.0, -8.0, 8.0], d);
            });
        }
    }
    // 3: top and side both arcs, the end leaning a little: the end's round is no analytic face
    for lean in [0.0_f64, 1.0, 2.0, 5.0] {
        for d in [[0.1, 0.1], [0.3, 0.3], [0.6, 0.6]] {
            guarded("two arcs", move || {
                let plain = bar(16.0, 0.15, 0.035);
                let t = lean.to_radians().tan();
                let f = |x: f64, y: f64| [x, y, -5.0];
                let e = [
                    f(-30.0 * t, -30.0),
                    f(60.0, -30.0),
                    f(60.0, 30.0),
                    f(30.0 * t, 30.0),
                ];
                let s: Vec<Curve> = (0..4).map(|i| line(e[i], e[(i + 1) % 4])).collect();
                let before = cut(plain.copy().unwrap(), sweep(&s, up, 40.0));
                let k = edge_at(&before, [0.0, 0.0, 8.15]);
                blend(&before, Blend::Round, &[k], &[1.0], &[], Corners::Filled).unwrap();
                run(
                    &format!("two arcs lean {lean}"),
                    &plain,
                    &before,
                    [-30.0, -8.0, 8.0],
                    d,
                );
            });
        }
    }
    // 4: a top 2 wide, almost all taken
    for d in [[1.5, 1.5], [1.85, 1.85], [1.95, 1.95], [1.95, 1.0]] {
        guarded("narrow", move || {
            let plain = bar(2.0, 0.0, 0.5);
            let before = plain.copy().unwrap();
            let e = edge_at(&before, [20.0, -7.0, 8.0]);
            blend(&before, Blend::Round, &[e], &[1.0], &[], Corners::Filled).unwrap();
            run("top 2 wide", &plain, &before, [-30.0, -8.0, 8.0], d);
        });
    }
}
fn main() {}
