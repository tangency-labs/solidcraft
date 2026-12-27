//! Corners of four faces with two inside and two outside edges by turns, where the rule of
//! tangency-labs/solidcraft#39690 refused a draft and built a pocket wrong with no message. Every
//! volume is by hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, offset_faces, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

mod common;

/// The solid over the polygon `points` of `plane`, from `start` to `end` along its normal.
fn prism(plane: &Plane, points: &[[f64; 2]], start: f64, end: f64) -> Body {
    let corners: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 {
        outer: Loop2::polygon(&corners),
        holes: vec![],
    };
    extrude_planar_regions(plane, &[region], start, end).unwrap()
}

/// The box over `x`, `y` and `z`.
fn block(x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> Body {
    let plan = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
    prism(&Plane::XY, &plan, z[0], z[1])
}

fn combine(a: Body, b: Body, op: BooleanOp) -> Body {
    boolean(a, b, op).unwrap().unwrap()
}

/// `b` is sound and has the volume `want`.
fn is_right(b: &Body, want: f64) {
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}

/// A 30 x 30 x 20 block with a step down to z = 15 over x < 7.5 and a tunnel along x under z = 15
/// for y from 7.5 to 22.5, so that the step's floor lies level with the tunnel's ceiling. The top
/// and one piece of the floor are drafted 0.4 degrees up along x about x = 0: each point rises by
/// `x tan(0.4)`, which adds the integral of x over the two faces.
#[test]
fn a_step_level_with_a_tunnel_s_ceiling_is_drafted() {
    let cut = combine(
        block([0.0, 30.0], [0.0, 30.0], [0.0, 20.0]),
        block([-5.0, 7.5], [-5.0, 35.0], [15.0, 25.0]),
        BooleanOp::Subtract,
    );
    let tunnel = block([-5.0, 35.0], [7.5, 22.5], [10.0, 15.0]);
    let b = combine(cut, tunnel, BooleanOp::Subtract);
    let start = 18_000.0 - 7.5 * 30.0 * 5.0 - 30.0 * 15.0 * 5.0;
    is_right(&b, start);

    let order = b.to_record().unwrap().1;
    let faces: Vec<usize> = [[15.0, 7.5, 20.0], [2.2, 5.3, 15.0]]
        .into_iter()
        .map(|at| b.face_at(&order, at, 1e-3).unwrap().expect("a face"))
        .collect();
    let (x, angle) = ([1.0, 0.0, 0.0], 0.4_f64.to_radians());
    draft(&b, &order, &faces, [0.0; 3], x, x, -angle).unwrap();
    let top = 30.0 * (30.0 * 30.0 - 7.5 * 7.5) / 2.0;
    let step = 7.5 * 7.5 * 7.5 / 2.0;
    is_right(&b, start + angle.tan() * (top + step));
}

/// A pocket open at the back, its front walls y = 0 (x < 20) and y = -(x - 20) / 2, its roof at
/// z = 40 and its floor rising to z = 0 at x = 20 and falling after it. The first wall is moved
/// 1.5 into the pocket's block (y = -1.5), so it meets the other at x = 23. The pocket's section
/// at x is its depth from y = 30 by its height, a square in x at most on each piece, so Simpson's
/// rule is exact.
#[test]
fn a_wall_of_a_pocket_with_a_folded_floor_moves() {
    let floor = |x: f64| (x - 20.0) * if x < 20.0 { 0.5 } else { -0.25 };
    let plan = [
        [0.0, 0.0],
        [20.0, 0.0],
        [40.0, -10.0],
        [40.0, 30.0],
        [0.0, 30.0],
    ];
    let side = [
        [-5.0, floor(-5.0)],
        [20.0, 0.0],
        [45.0, floor(45.0)],
        [45.0, 40.0],
        [-5.0, 40.0],
    ];
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let hollow = combine(
        prism(&Plane::XY, &plan, -60.0, 100.0),
        prism(&upright, &side, -100.0, 100.0),
        BooleanOp::Intersect,
    );
    let whole = block([-10.0, 50.0], [-40.0, 30.0], [-60.0, 100.0]);
    let b = combine(whole, hollow, BooleanOp::Subtract);

    let left = |out: f64| {
        let front = |x: f64| (-out).min(-(x - 20.0) / 2.0);
        let section = |x: f64| (30.0 - front(x)) * (40.0 - floor(x));
        let ends = [0.0, 20.0, 20.0 + 2.0 * out, 40.0];
        let taken: f64 = ends
            .windows(2)
            .map(|e| {
                let middle = section((e[0] + e[1]) / 2.0);
                (e[1] - e[0]) / 6.0 * (section(e[0]) + 4.0 * middle + section(e[1]))
            })
            .sum();
        60.0 * 70.0 * 160.0 - taken
    };
    is_right(&b, left(0.0));
    let order = b.to_record().unwrap().1;
    let wall = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
    offset_faces(&b, &order, &[wall.expect("a wall")], -1.5).unwrap();
    is_right(&b, left(1.5));
}

/// An L-shaped bracket 54 long, its foot 40 by 5 and its plate 5 thick, the plate's top moved up,
/// and a triangle cut off its foot (tangency-labs/solidcraft#41710). The cut's wall runs from the
/// foot's front corner through the corner where the foot's top, the plate's front and the end
/// meet, so the cut's upright edge there runs on in the plane of the plate's front. Where that
/// plane's extension stopped was taken for the edge's end, and at some heights each move of the
/// bottom or the foot's top was refused.
///
/// The bottom is `54 * 5 + 54 * 35 / 2 = 1215` large, the foot's top `54 * 35 / 2 = 945` and the
/// plate's top 270. All neighbours are upright, so a move adds its area times the distance.
#[test]
fn a_bracket_cut_through_its_corner_edge_moves_its_foot() {
    let side = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(0.0, 1.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    for (high, up) in [
        (48.0, 5.0),
        (54.0, 5.0),
        (60.0, 0.0),
        (66.0, 7.0),
        (68.0, 7.0),
    ] {
        let section = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, high],
            [35.0, high],
            [35.0, 5.0],
            [0.0, 5.0],
        ];
        let bracket = prism(&side, &section, 0.0, 54.0);
        let moved = |b: &Body, at: [f64; 3], d: f64| {
            let order = b.to_record().unwrap().1;
            let face = b.face_at(&order, at, 1e-3).unwrap().expect("a face");
            offset_faces(b, &order, &[face], d)
        };
        if up > 0.0 {
            moved(&bracket, [27.0, 37.5, high], up).unwrap();
        }
        let triangle = [[0.0, 0.0], [0.0, -10.0], [54.0, -10.0], [54.0, 35.0]];
        let cut = prism(&Plane::XY, &triangle, -12.0, 5.0);
        let b = combine(bracket, cut, BooleanOp::Subtract);
        let was = 1215.0 * 5.0 + 270.0 * (high + up - 5.0);
        is_right(&b, was);
        for (at, area) in [([5.0, 37.5, 0.0], 1215.0), ([5.0, 20.0, 5.0], 945.0)] {
            for d in [-3.0, -0.06, 1.0, 12.0] {
                let b = b.copy().unwrap();
                moved(&b, at, d).unwrap_or_else(|e| panic!("{high} {up}, {at:?} by {d}: {e:?}"));
                is_right(&b, was + area * d);
            }
        }
    }
}

/// The volume under z = 60 over the polygon `plan` and above a floor that folds along the line
/// through `corner` square to `across`: it rises by `slopes[0]` a unit up to the line and by
/// `slopes[1]` after it. Each side of the line is a prism with a slanted end: its area times its
/// height over its middle.
fn over_a_folded_floor(
    plan: &[[f64; 2]],
    corner: [f64; 2],
    across: [f64; 2],
    slopes: [f64; 2],
) -> f64 {
    let past = |p: [f64; 2]| (p[0] - corner[0]) * across[0] + (p[1] - corner[1]) * across[1];
    let mut sum = 0.0;
    for (side, slope) in [(-1.0, slopes[0]), (1.0, slopes[1])] {
        let mut kept: Vec<[f64; 2]> = Vec::new();
        for (&p, &q) in plan.iter().zip(plan.iter().cycle().skip(1)) {
            let (a, b) = (side * past(p), side * past(q));
            if a >= 0.0 {
                kept.push(p);
            }
            if a * b < 0.0 {
                let t = a / (a - b);
                kept.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
            }
        }
        let Some((&o, rest)) = kept.split_first() else {
            continue;
        };
        for (&p, &q) in rest.iter().zip(rest.iter().skip(1)) {
            let area = ((p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0])) / 2.0;
            let middle = (past(o) + past(p) + past(q)) / 3.0;
            sum += area * (60.0 - slope * middle);
        }
    }
    sum
}

/// A block with an inside corner at (20, 0) whose floor folds along a line through that corner, 0.3
/// or 1 degree off the wall beside it. The line goes on past the corner, so each half of the fold
/// runs in the plane of the floor beyond, and the end of a half was looked for where three planes
/// meet that share the line: anywhere on it, up to 0.04 off the corner. Moved out 1.5, the wall was
/// refused for the gap (tangency-labs/solidcraft#42524).
#[test]
fn a_wall_beside_a_fold_that_runs_almost_along_it_moves_out() {
    let plan = |d: f64| {
        // the wall from (20, 0) to (30, -25) moved out by d meets y = 0 and x = 30 there
        let slide = d * 725.0_f64.sqrt();
        [
            [0.0, 0.0],
            [20.0 - slide / 25.0, 0.0],
            [30.0, -25.0 - slide / 10.0],
            [30.0, 45.0],
            [0.0, 45.0],
        ]
    };
    let turn = 10.0_f64.atan2(25.0);
    for (off, slopes) in [(0.3_f64, [-0.2, 0.5]), (1.0, [0.1, 0.4])] {
        let angle = turn + off.to_radians();
        let across = [angle.cos(), angle.sin()];
        let side = Plane {
            origin: Vec3::new(20.0, 0.0, 0.0),
            x: Vec3::new(across[0], across[1], 0.0),
            y: Vec3::Z,
        };
        let floor = [
            [-90.0, -90.0 * slopes[0]],
            [0.0, 0.0],
            [90.0, -90.0 * slopes[1]],
            [90.0, 60.0],
            [-90.0, 60.0],
        ];
        // z = slope * distance before the line, and -slope * distance after it
        let height = [slopes[0], -slopes[1]];
        let corner = [20.0, 0.0];
        let b = combine(
            prism(&Plane::XY, &plan(0.0), -480.0, 480.0),
            prism(&side, &floor, -450.0, 450.0),
            BooleanOp::Intersect,
        );
        is_right(&b, over_a_folded_floor(&plan(0.0), corner, across, height));
        for d in [0.5, 1.5, 3.0] {
            let b = b.copy().unwrap();
            let order = b.to_record().unwrap().1;
            let wall = b.face_at(&order, [25.0, -12.5, 30.0], 1e-3).unwrap();
            offset_faces(&b, &order, &[wall.expect("a wall")], d)
                .unwrap_or_else(|e| panic!("{off} degrees, out by {d}: {e:?}"));
            is_right(&b, over_a_folded_floor(&plan(d), corner, across, height));
        }
    }
}

/// A plate with a disc about one corner and a bevel at the far end of the side meeting the disc
/// (tangency-labs/solidcraft#41831). Moving that side inward past the bevel runs two passes: the
/// first closes the bevel and leaves the extended cylinder as an unlabelled B-spline; the second
/// must still extend it round its cylinder (giving the exact volume or refusing), never straight
/// along its tangent.
#[test]
fn plate_side_moved_along_disc_past_bevel() {
    use solidcore_record::Seg2;
    common::all_fixes();
    let hand_volume = |w: f64, h: f64, bev: f64, r: f64, z: f64, d: f64| {
        let disc = std::f64::consts::PI * r * r;
        let rem_bev = 0.5 * (bev - d).max(0.0).powi(2);
        let plate = (w - d) * h - rem_bev;
        let strip = 0.5 * (d * (r * r - d * d).sqrt() + r * r * (d / r).asin());
        let overlap = 0.25 * disc - strip;
        z * (disc + plate - overlap)
    };
    let make = |w: f64, h: f64, bev: f64, r: f64, z: f64| {
        let v = Vec2::new;
        let outer = Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: v(0.0, 0.0),
                    radius: r,
                    start: 0.0,
                    sweep: 1.5 * std::f64::consts::PI,
                },
                Seg2::Line {
                    a: v(0.0, -r),
                    b: v(0.0, -(h - bev)),
                },
                Seg2::Line {
                    a: v(0.0, -(h - bev)),
                    b: v(bev, -h),
                },
                Seg2::Line {
                    a: v(bev, -h),
                    b: v(w, -h),
                },
                Seg2::Line {
                    a: v(w, -h),
                    b: v(w, 0.0),
                },
                Seg2::Line {
                    a: v(w, 0.0),
                    b: v(r, 0.0),
                },
            ],
        };
        let region = Region2 {
            outer,
            holes: vec![],
        };
        extrude_planar_regions(&Plane::XY, &[region], 0.0, z).unwrap()
    };
    let cases = [
        (
            50.0,
            44.0,
            4.0,
            14.0,
            10.0,
            &[3.0, 5.0, 6.0][..],
            &[8.0, 10.0, 12.0][..],
        ),
        (60.0, 50.0, 5.0, 16.0, 8.0, &[3.0, 7.0][..], &[13.0][..]),
    ];
    for (w, h, bev, r, z, exact, refused) in cases {
        let pick_y = -0.5 * (r + (h - bev));
        for &d in exact {
            let b = make(w, h, bev, r, z);
            let order = b.to_record().unwrap().1;
            let side = b
                .face_at(&order, [0.0, pick_y, 0.5 * z], 1e-3)
                .unwrap()
                .unwrap();
            offset_faces(&b, &order, &[side], -d).unwrap();
            is_right(&b, hand_volume(w, h, bev, r, z, d));
        }
        for &d in refused {
            let b = make(w, h, bev, r, z);
            let order = b.to_record().unwrap().1;
            let side = b
                .face_at(&order, [0.0, pick_y, 0.5 * z], 1e-3)
                .unwrap()
                .unwrap();
            if offset_faces(&b, &order, &[side], -d).is_ok() {
                is_right(&b, hand_volume(w, h, bev, r, z, d));
            }
        }
    }
}
