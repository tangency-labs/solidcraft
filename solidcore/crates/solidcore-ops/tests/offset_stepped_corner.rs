//! Corners of four faces with two inside and two outside edges by turns, where the rule of
//! tangency-labs/solidcraft#39690 refused a draft and built a pocket wrong with no message. Every
//! volume is by hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::offset::transform_face;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, make_cylinder, offset_faces, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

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

/// The block of [`a_wall_beside_a_fold_that_runs_almost_along_it_moves_out`] with its wall from
/// (20, 0) to (30, -25) moved out by `d`, seen from above.
fn plan_moved(d: f64) -> [[f64; 2]; 5] {
    let slide = d * 725.0_f64.sqrt();
    [
        [0.0, 0.0],
        [20.0 - slide / 25.0, 0.0],
        [30.0, -25.0 - slide / 10.0],
        [30.0, 45.0],
        [0.0, 45.0],
    ]
}

/// What lies between z = 60 and a floor folded along the line through (20, 0) square to the
/// direction `turn` degrees from x, over `plan`: the solid, and its volume.
fn over_a_fold(plan: &[[f64; 2]], turn: f64, slopes: [f64; 2]) -> (Body, f64) {
    let across = [turn.to_radians().cos(), turn.to_radians().sin()];
    let side = Plane {
        origin: Vec3::new(20.0, 0.0, 0.0),
        x: Vec3::new(across[0], across[1], 0.0),
        y: Vec3::Z,
    };
    let floor = [
        [-90.0, -90.0 * slopes[0]],
        [0.0, 0.0],
        [90.0, 90.0 * slopes[1]],
        [90.0, 60.0],
        [-90.0, 60.0],
    ];
    let b = combine(
        prism(&Plane::XY, plan, -480.0, 480.0),
        prism(&side, &floor, -450.0, 450.0),
        BooleanOp::Intersect,
    );
    let volume = over_a_folded_floor(plan, [20.0, 0.0], across, slopes);
    is_right(&b, volume);
    (b, volume)
}

/// `b` with the face at `at` moved by `d` along its outward normal.
fn with_face_moved(b: &Body, at: [f64; 3], d: f64) -> Body {
    let b = b.copy().unwrap();
    let order = b.to_record().unwrap().1;
    let face = b.face_at(&order, at, 1e-3).unwrap().expect("a face");
    let failed = offset_faces(&b, &order, &[face], d).err();
    assert!(failed.is_none(), "{at:?} by {d}: {failed:?}");
    b
}

/// `b` with the face at `at` moved by `d` has the volume `want`, or the move is refused and `b` is as
/// it was: a corner that can be read in two ways, where the general move fails and so does not tell.
fn is_right_or_refused(b: &Body, at: [f64; 3], d: f64, want: f64) {
    let before = b.volume(1e-10).unwrap();
    let b = b.copy().unwrap();
    let order = b.to_record().unwrap().1;
    let face = b.face_at(&order, at, 1e-3).unwrap().expect("a face");
    let refused = offset_faces(&b, &order, &[face], d).is_err();
    is_right(&b, if refused { before } else { want });
}

/// A wall that ends at a corner where the floor folds, moved past the fold: into the block, and the
/// same wall of a pocket of that shape moved into the pocket. The corner was closed on the wrong
/// half of the fold, up to 0.8 too much or too little with no message
/// (tangency-labs/solidcraft#42393).
#[test]
fn a_wall_that_ends_at_a_fold_moves_in_past_it() {
    let at = [25.0, -12.5, 30.0];
    for (turn, slopes) in [
        (-60.0, [0.3, -0.3]),
        (-60.0, [0.1, -0.25]),
        (20.0, [0.0, -0.25]),
    ] {
        let (b, volume) = over_a_fold(&plan_moved(0.0), turn, slopes);
        let whole = block([-20.0, 60.0], [-60.0, 45.0], [-100.0, 200.0]);
        let around = 80.0 * 105.0 * 300.0;
        let pocket = combine(whole, b.copy().unwrap(), BooleanOp::Subtract);
        is_right(&pocket, around - volume);
        for d in [0.4, 1.5, 3.0] {
            let (_, left) = over_a_fold(&plan_moved(-d), turn, slopes);
            is_right(&with_face_moved(&b, at, -d), left);
            is_right(&with_face_moved(&pocket, at, d), around - left);
        }
    }
}

/// Moved the other way, out of the block or away from the pocket's middle. The fold carried on meets
/// the moved wall, so the new strip is folded too. The corner was closed 0.002 to 3.5 too small, or
/// refused (tangency-labs/solidcraft#42393). At the last fold the corner can be read in two ways and
/// the general move fails: refused, as before.
#[test]
fn a_wall_that_ends_at_a_fold_moves_out_with_it() {
    let at = [25.0, -12.5, 30.0];
    for (turn, slopes, told) in [
        (-60.0, [0.3, -0.3], true),
        (-20.0, [0.6, 0.1], true),
        (10.0, [0.3, -0.3], false),
    ] {
        let (b, volume) = over_a_fold(&plan_moved(0.0), turn, slopes);
        let whole = block([-20.0, 60.0], [-60.0, 45.0], [-100.0, 200.0]);
        let around = 80.0 * 105.0 * 300.0;
        let pocket = combine(whole, b.copy().unwrap(), BooleanOp::Subtract);
        is_right(&pocket, around - volume);
        for d in [0.4, 1.5, 3.0] {
            let (_, more) = over_a_fold(&plan_moved(d), turn, slopes);
            if told {
                is_right(&with_face_moved(&b, at, d), more);
                is_right(&with_face_moved(&pocket, at, -d), around - more);
            } else {
                is_right_or_refused(&b, at, d, more);
                is_right_or_refused(&pocket, at, -d, around - more);
            }
        }
    }
}

/// Where the fold carried on no longer meets the moved wall, the wall takes the one half of the
/// floor beside it along: the strip lies over that half's plane.
#[test]
fn a_wall_moved_out_beyond_a_fold_keeps_the_half_beside_it() {
    let (turn, slopes) = (20.0, [-0.1, -0.7]);
    let (b, volume) = over_a_fold(&plan_moved(0.0), turn, slopes);
    let across = [f64::to_radians(turn).cos(), f64::to_radians(turn).sin()];
    // from the wall's middle, (25, -12.5), the line lies the other way: that half is the second one
    // or the first, as the sign of its distance to the line says
    let middle = 5.0 * across[0] - 12.5 * across[1];
    let half = [slopes[usize::from(middle > 0.0)]; 2];
    let flat = |d: f64| over_a_folded_floor(&plan_moved(d), [20.0, 0.0], across, half);
    for d in [1.5, 3.0] {
        let moved = with_face_moved(&b, [25.0, -12.5, 30.0], d);
        is_right(&moved, volume + flat(d) - flat(0.0));
    }
}

/// The same with things on the wall and behind it: a round hole of radius 2 square into the
/// wall, 5 deep, which stays as deep in the block as it was, and a rib of 4 by 10 standing on it, which stays
/// as far out as it was. Each only changes the volume by what the strip has less of.
#[test]
fn a_wall_that_ends_at_a_fold_leaves_a_rib_and_a_hole() {
    let length = 725.0_f64.sqrt();
    // from the wall's middle: along it, up, and out of the block
    let on_wall = Plane {
        origin: Vec3::new(25.0, -12.5, 0.0),
        x: Vec3::new(10.0 / length, -25.0 / length, 0.0),
        y: Vec3::Z,
    };
    let (b, volume) = over_a_fold(&plan_moved(0.0), -60.0, [0.3, -0.3]);
    // (the plane's normal, x cross y, points out of the block)
    let rib = prism(
        &on_wall,
        &[[-1.0, 20.0], [3.0, 20.0], [3.0, 30.0], [-1.0, 30.0]],
        0.0,
        5.0,
    );
    let ribbed = combine(b, rib, BooleanOp::Union);
    is_right(&ribbed, volume + 200.0);
    let ring = Region2 {
        outer: Loop2::circle(Vec2::new(-6.0, 40.0), 2.0),
        holes: vec![],
    };
    let drill = extrude_planar_regions(&on_wall, &[ring], -5.0, 5.0).unwrap();
    let b = combine(ribbed, drill, BooleanOp::Subtract);
    let hole = std::f64::consts::PI * 4.0;
    is_right(&b, volume + 200.0 - 5.0 * hole);
    for d in [1.5, 3.0] {
        let (_, left) = over_a_fold(&plan_moved(-d), -60.0, [0.3, -0.3]);
        is_right(
            &with_face_moved(&b, [25.0, -12.5, 10.0], -d),
            left + 40.0 * (5.0 + d) - (5.0 - d) * hole,
        );
    }
}

/// Two blocks that meet at one corner beside a column, the lower one's top falling along x, the
/// upper one's underside falling along y: the corner has the same four edges as a fold's, but its
/// faces go on otherwise. The wall under the first top is moved out 1.5. Read as a fold it came out
/// 0.44 too small. Each volume is a column, the lower block with the integral of its top, and the
/// upper block without that of its underside.
#[test]
fn a_wall_between_two_leaning_steps_moves_as_the_steps_do() {
    let (top, under) = (-35.0_f64.to_radians().tan(), 32.0_f64.to_radians().tan());
    let along_x = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::Z,
    };
    let along_y = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(0.0, 1.0, 0.0),
        y: Vec3::Z,
    };
    let lower = [
        [-10.0, -25.0],
        [0.0, -25.0],
        [0.0, 0.0],
        [-10.0, -10.0 * top],
    ];
    let upper = [
        [-10.0, -10.0 * under],
        [0.0, 0.0],
        [0.0, 25.0],
        [-10.0, 25.0],
    ];
    // (x cross y points along -y for the first plane, along x for the second)
    let lower = prism(&along_x, &lower, -10.0, 0.0);
    let upper = prism(&along_y, &upper, 0.0, 10.0);
    let column = block([-10.0, 0.0], [-10.0, 0.0], [-25.0, 25.0]);
    let b = combine(
        combine(column, lower, BooleanOp::Union),
        upper,
        BooleanOp::Union,
    );
    let volume = |a: f64| {
        (10.0 + a) * 10.0 * 50.0
            + (10.0 + a) * 10.0 * 25.0
            + top * 10.0 * (a * a - 100.0) / 2.0
            + (10.0 - a) * 10.0 * 25.0
            + under * (10.0 - a) * 50.0
    };
    is_right(&b, volume(0.0));
    is_right(&with_face_moved(&b, [0.0, 5.0, -12.5], 1.5), volume(1.5));
}

/// A pocket whose roof folds steeply at its corner, its second front wall moved 3.4 away from its
/// middle. The strip runs on through the pocket and would bite into the wall at its far side too,
/// a piece of its own that the move must leave alone.
#[test]
fn a_pocket_s_wall_moved_past_a_steep_fold_leaves_the_far_wall() {
    let (slope, before, after, d) = (-0.2_f64, 1.8, -1.3, 3.4);
    let side = Plane {
        origin: Vec3::new(20.0, 0.0, 40.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::Z,
    };
    let plan = [
        [0.0, 0.0],
        [20.0, 0.0],
        [40.0, 20.0 * slope],
        [40.0, 30.0],
        [0.0, 30.0],
    ];
    let roof = [
        [-20.0, -40.0],
        [20.0, -40.0],
        [20.0, 20.0 * after],
        [0.0, 0.0],
        [-20.0, -20.0 * before],
    ];
    let tool = combine(
        prism(&Plane::XY, &plan, -10.0, 60.0),
        prism(&side, &roof, -100.0, 100.0),
        BooleanOp::Intersect,
    );
    let whole = block([-10.0, 50.0], [-40.0, 30.0], [-60.0, 100.0]);
    let b = combine(whole, tool, BooleanOp::Subtract);
    let height = |x: f64| 40.0 + (x - 20.0) * if x < 20.0 { before } else { after };
    let left = |d: f64| {
        let shift = d * slope.hypot(1.0);
        let front = |x: f64| (slope * (x - 20.0) - shift).min(0.0);
        let section = |x: f64| (30.0 - front(x)) * height(x);
        let simpson = |a: f64, b: f64| {
            (b - a) / 6.0 * (section(a) + 4.0 * section((a + b) / 2.0) + section(b))
        };
        let corner = 20.0 + shift / slope;
        let pocket = simpson(0.0, corner) + simpson(corner, 20.0) + simpson(20.0, 40.0);
        60.0 * 70.0 * 160.0 - pocket
    };
    is_right(&b, left(0.0));
    let moved = with_face_moved(&b, [30.0, 10.0 * slope, 10.0], -d);
    is_right(&moved, left(d));
}

/// The same wall with a round hole moved out and with a round post moved in: the strip goes round
/// both, so the hole reaches the new wall and the post the wall behind it. Radius 2, 5 long each; the
/// strip gave up there, and the corner was closed on the wrong half of the fold as before. Moved out
/// at the second fold, the corner can be read in two ways and the general move fails: refused.
#[test]
fn a_wall_that_ends_at_a_fold_moves_out_round_a_hole_and_in_round_a_post() {
    let length = 725.0_f64.sqrt();
    let on_wall = Plane {
        origin: Vec3::new(25.0, -12.5, 0.0),
        x: Vec3::new(10.0 / length, -25.0 / length, 0.0),
        y: Vec3::Z,
    };
    let ring = Region2 {
        outer: Loop2::circle(Vec2::new(-6.0, 40.0), 2.0),
        holes: vec![],
    };
    let circle = std::f64::consts::PI * 4.0;
    let slopes = [0.3, -0.3];
    for turn in [-60.0, 10.0] {
        for (from, to, op, side) in [
            (-5.0, 9.0, BooleanOp::Subtract, 1.0),
            (-1.0, 5.0, BooleanOp::Union, -1.0),
        ] {
            let (b, volume) = over_a_fold(&plan_moved(0.0), turn, slopes);
            let tool = extrude_planar_regions(&on_wall, std::slice::from_ref(&ring), from, to);
            let b = combine(b, tool.unwrap(), op);
            is_right(&b, volume - side * 5.0 * circle);
            for d in [0.4, 1.5, 3.0] {
                // out: the hole is longer by `d`; in: so is the post
                let (_, bare) = over_a_fold(&plan_moved(side * d), turn, slopes);
                let (at, want) = ([25.0, -12.5, 10.0], bare - side * (5.0 + d) * circle);
                if turn > 0.0 && side > 0.0 {
                    is_right_or_refused(&b, at, d, want);
                } else {
                    is_right(&with_face_moved(&b, at, side * d), want);
                }
            }
        }
    }
}

/// The same wall moved out with a rib on it that hangs down past the floor, so that the wall's edge
/// goes round the rib, and a round hole through the rib's side. The rib is 4 by 60 and 5 long, and
/// goes 1 into the block, where it hangs out under the floor. The
/// strip takes from it what lies above the floor, that is what lies above it up to z = 60 less the
/// half over z = 30. The hole of radius 2 is 2 deep in the block and cuts the segment past a line 1
/// from its middle out of the rib. It goes on to the new wall whole.
#[test]
fn a_wall_that_ends_at_a_fold_moves_out_past_a_rib_that_reaches_the_floor() {
    let length = 725.0_f64.sqrt();
    let along = [10.0 / length, -25.0 / length];
    let on_wall = Plane {
        origin: Vec3::new(25.0, -12.5, 0.0),
        x: Vec3::new(along[0], along[1], 0.0),
        y: Vec3::Z,
    };
    let (turn, slopes) = (-60.0_f64, [0.3, -0.3]);
    let across = [turn.to_radians().cos(), turn.to_radians().sin()];
    let (b, volume) = over_a_fold(&plan_moved(0.0), turn, slopes);
    let rib = prism(
        &on_wall,
        &[[-1.0, -30.0], [3.0, -30.0], [3.0, 30.0], [-1.0, 30.0]],
        -1.0,
        5.0,
    );
    // the wall's outward normal, seen from above
    let out = [along[1], -along[0]];
    let at = |u: f64, v: f64| {
        [
            25.0 + along[0] * u + out[0] * v,
            -12.5 + along[1] * u + out[1] * v,
        ]
    };
    // what lies over the floor and under z = 60, over the rib's 4 from `v` to `w` out of the wall
    let over = |v: f64, w: f64| {
        let foot = [at(-1.0, v), at(-1.0, w), at(3.0, w), at(3.0, v)];
        over_a_folded_floor(&foot, [20.0, 0.0], across, slopes)
    };
    let hangs = 4.0 * 90.0 - over(-1.0, 0.0);
    let ribbed = combine(b, rib, BooleanOp::Union);
    is_right(&ribbed, volume + 1200.0 + hangs);
    let ring = Region2 {
        outer: Loop2::circle(Vec2::new(4.0, 20.0), 2.0),
        holes: vec![],
    };
    let drill = extrude_planar_regions(&on_wall, &[ring], -2.0, 9.0).unwrap();
    let b = combine(ribbed, drill, BooleanOp::Subtract);
    let circle = std::f64::consts::PI * 4.0;
    let segment = 4.0 * 0.5_f64.acos() - 3.0_f64.sqrt();
    is_right(&b, volume + 1200.0 + hangs - 2.0 * circle - 5.0 * segment);
    for d in [0.4, 1.5, 3.0] {
        let (_, more) = over_a_fold(&plan_moved(d), turn, slopes);
        let taken = over(0.0, d) - 4.0 * d * 30.0;
        is_right(
            &with_face_moved(&b, [22.0, -5.0, 10.0], d),
            more + 1200.0 + hangs - taken - (2.0 + d) * circle - (5.0 - d) * segment,
        );
    }
}

/// No fold at all: the front wall y = 0 of a block with a slanted side, `x = 20 + y / 2`, moved out
/// 4, so that its corner slides from x = 20 to 18, into the rib over x from 16 to 19 that stands on
/// it. The block's section is then `20 * 44 + (40^2 - 4^2) / 4 = 1276`. Of the rib's 3 by 5 the
/// block takes 6 up to y = -2 and 5 from there to y = -4; 4 stay outside, over its height of 4.
/// The wall came out too small with no message (tangency-labs/solidcraft#42393).
#[test]
fn a_wall_whose_corner_slides_into_its_own_rib_moves_out() {
    let plan = [[0.0, 0.0], [20.0, 0.0], [40.0, 40.0], [0.0, 40.0]];
    let b = combine(
        prism(&Plane::XY, &plan, 0.0, 30.0),
        block([16.0, 19.0], [-5.0, 1.0], [10.0, 14.0]),
        BooleanOp::Union,
    );
    is_right(&b, 1200.0 * 30.0 + 60.0);
    is_right(
        &with_face_moved(&b, [5.0, 0.0, 20.0], 4.0),
        1276.0 * 30.0 + 16.0,
    );
}

/// The top and the floor both fold at the wall's corner, on lines 10 degrees apart, and the wall
/// moves 3 into the block. The corner's second reading would need a strip that something is in the
/// way of, so it is none; the move the general way fits neither and was 16.5 off with no message
/// (tangency-labs/solidcraft#42393). What lies under the top is its height over the plan, 60 less
/// what lies between it and z = 60.
#[test]
fn a_wall_between_two_folds_a_little_apart_moves_in() {
    let (turn, slopes) = (20.0_f64, [0.3, -0.3]);
    let (turn_above, above) = (30.0_f64, [-0.3, 0.3]);
    let across = [turn_above.to_radians().cos(), turn_above.to_radians().sin()];
    let side = Plane {
        origin: Vec3::new(20.0, 0.0, 0.0),
        x: Vec3::new(across[0], across[1], 0.0),
        y: Vec3::Z,
    };
    let below_the_top = [
        [-90.0, 60.0 - 90.0 * above[0]],
        [-90.0, -200.0],
        [90.0, -200.0],
        [90.0, 60.0 + 90.0 * above[1]],
        [0.0, 60.0],
    ];
    let floor_across = [turn.to_radians().cos(), turn.to_radians().sin()];
    let floor_side = Plane {
        origin: Vec3::new(20.0, 0.0, 0.0),
        x: Vec3::new(floor_across[0], floor_across[1], 0.0),
        y: Vec3::Z,
    };
    let over_the_floor = [
        [-90.0, -90.0 * slopes[0]],
        [0.0, 0.0],
        [90.0, 90.0 * slopes[1]],
        [90.0, 200.0],
        [-90.0, 200.0],
    ];
    let made = |d: f64| {
        let plan = plan_moved(d);
        let b = combine(
            combine(
                prism(&Plane::XY, &plan, -480.0, 480.0),
                prism(&floor_side, &over_the_floor, -450.0, 450.0),
                BooleanOp::Intersect,
            ),
            prism(&side, &below_the_top, -450.0, 450.0),
            BooleanOp::Intersect,
        );
        let mut area = 0.0;
        for (p, q) in plan.iter().zip(plan.iter().cycle().skip(1)) {
            area += (p[0] * q[1] - q[0] * p[1]) / 2.0;
        }
        // (`over_a_folded_floor` is 60 less the height, over the plan)
        let volume = over_a_folded_floor(&plan, [20.0, 0.0], floor_across, slopes) + 60.0 * area
            - over_a_folded_floor(&plan, [20.0, 0.0], across, above);
        is_right(&b, volume);
        (b, volume)
    };
    let (b, _) = made(0.0);
    is_right(
        &with_face_moved(&b, [25.0, -12.5, 30.0], -3.0),
        made(-3.0).1,
    );
}

/// The block of [`plan_moved`] with its front wall y = 0 moved out by `d` instead: its corner at
/// (20, 0) slides along the wall from (20, 0) to (30, -25), carried on.
fn plan_with_front_moved(d: f64) -> [[f64; 2]; 5] {
    let [_, _, far, behind, left] = plan_moved(0.0);
    [[0.0, -d], [20.0 + 0.4 * d, -d], far, behind, left]
}

/// The front wall moved 3 into the block where the fold runs almost along the wall beside it. The
/// move the general way has the right volume here, but its faces run through each other, so it does
/// not stand (tangency-labs/solidcraft#42393).
#[test]
fn a_wall_moved_in_beside_a_fold_along_the_next_wall_has_no_crossing_faces() {
    // (the wall beside it is square to the direction 21.80 degrees from x)
    let turn = 22.101_409_486_351_812;
    for slopes in [[-0.25, 0.0], [0.25, -0.25]] {
        let (b, _) = over_a_fold(&plan_with_front_moved(0.0), turn, slopes);
        let (want, left) = over_a_fold(&plan_with_front_moved(-3.0), turn, slopes);
        let moved = with_face_moved(&b, [10.0, 0.0, 30.0], -3.0);
        is_right(&moved, left);
        has_the_corners_of(&moved, &want);
    }
}

/// The front wall moved 3 out, so that its corner stops 0.056 past the fold: there the floor is
/// 0.0141 lower than at the fold. The move the general way left the corner at the fold's height, too
/// little to see in the volume (tangency-labs/solidcraft#42393).
#[test]
fn a_corner_that_stops_just_past_a_fold_lies_on_the_floor() {
    let turn = 20.801_409_486_351_812;
    let slopes = [0.0, -0.25];
    let (b, _) = over_a_fold(&plan_with_front_moved(0.0), turn, slopes);
    let (want, more) = over_a_fold(&plan_with_front_moved(3.0), turn, slopes);
    let moved = with_face_moved(&b, [10.0, 0.0, 30.0], 3.0);
    is_right(&moved, more);
    has_the_corners_of(&moved, &want);
    let past = 1.2 * f64::to_radians(turn).cos() - 3.0 * f64::to_radians(turn).sin();
    assert!((past - 0.0564).abs() < 1e-4, "{past}");
    let low = [21.2, -3.0, -0.25 * past];
    assert!(
        corners(&moved).iter().any(|&p| apart(p, low) < 1e-6),
        "no corner at {low:?}"
    );
}

/// Two blocks whose floor and top both fold steeply at the inside corner (20, 0), so steeply that the
/// corner can be read as two blocks that meet there as well. The move the general way fails, and the
/// strip of the reading that looked better was cut off, or added, unseen: 10 mm3 too much off the
/// first block, 5,238 too little on the second (tangency-labs/solidcraft#42393). Such a move is
/// refused, or right.
///
/// By hand, over any plan: the volume from the floor up to z = 60, less the one from the top up to
/// z = 60.
#[test]
fn a_corner_read_in_two_ways_is_not_guessed() {
    // the slope of the slanted wall, the turn of the fold, the height at it, the slopes of floor and
    // top, the wall and its move, and the volume before and after
    let cases = [
        (
            (-1.595, -32.84, 11.641),
            ([0.011, -2.524], [-1.49, 2.292]),
            (false, -2.264),
            [85_419.950_675_226, 84_301.725_160_413],
        ),
        (
            (-2.517, -8.398, 18.491),
            ([3.603, -2.479], [0.0, -2.619]),
            (true, 13.369),
            [74_741.592_161, 94_532.097_498_779],
        ),
    ];
    for ((slant, turn, height), (floor, top), (slanted, d), [before, after]) in cases {
        let turn = f64::to_radians(turn);
        let across = [turn.cos(), turn.sin()];
        let plan = |front: f64, side: f64| {
            let side = side * f64::hypot(1.0, slant);
            [
                [0.0, -front],
                [20.0 + (side - front) / slant, -front],
                [40.0, slant * 20.0 - side],
                [40.0, 40.0],
                [0.0, 40.0],
            ]
        };
        let by_hand = |plan: &[[f64; 2]]| {
            let above = |slopes| over_a_folded_floor(plan, [20.0, 0.0], across, slopes);
            let area = above([0.0, 0.0]) / 60.0;
            above(floor) - (above(top) - height * area)
        };
        let old = plan(0.0, 0.0);
        let want = by_hand(&if slanted { plan(0.0, d) } else { plan(d, 0.0) });
        assert!((by_hand(&old) - before).abs() < 1e-5, "{}", by_hand(&old));
        assert!((want - after).abs() < 1e-5, "{want}");

        let side = Plane {
            origin: Vec3::new(20.0, 0.0, 0.0),
            x: Vec3::new(across[0], across[1], 0.0),
            y: Vec3::Z,
        };
        let ends = [
            [-68.0, -68.0 * floor[0]],
            [0.0, 0.0],
            [68.0, 68.0 * floor[1]],
            [68.0, height + 68.0 * top[1]],
            [0.0, height],
            [-68.0, height - 68.0 * top[0]],
        ];
        let b = combine(
            prism(&Plane::XY, &old, -800.0, 800.0),
            prism(&side, &ends, -450.0, 450.0),
            BooleanOp::Intersect,
        );
        is_right(&b, before);
        let at: [f64; 2] = if slanted {
            [30.0, slant * 10.0]
        } else {
            [10.0, 0.0]
        };
        let past = (at[0] - 20.0) * across[0] + at[1] * across[1];
        let half = usize::from(past > 0.0);
        let middle = (height + past * (floor[half] + top[half])) / 2.0;
        is_right_or_refused(&b, [at[0], at[1], middle], d, want);
    }
}

/// A wall beside a fold, moved straight by Move Face, gives the body that Offset Face gives, whether
/// the strip or the general move makes it (tangency-labs/solidcraft#42393).
#[test]
fn move_face_and_offset_face_move_a_wall_beside_a_fold_alike() {
    for (turn, slopes) in [
        (20.801_409_486_351_812, [0.0, -0.25]),
        (-20.0, [-0.1, -0.7]),
        (10.0, [-0.3, 0.3]),
    ] {
        for d in [-3.0, 3.0] {
            let (b, _) = over_a_fold(&plan_with_front_moved(0.0), turn, slopes);
            let at = [10.0, 0.0, 30.0];
            let offset = with_face_moved(&b, at, d);
            let order = b.to_record().unwrap().1;
            let face = b.face_at(&order, at, 1e-3).unwrap().expect("the wall");
            let (none, up) = ([0.0; 3], [0.0, 0.0, 1.0]);
            transform_face(&b, &order, face, [0.0, -d, 0.0], none, up, 0.0).unwrap();
            is_right(&b, offset.volume(1e-10).unwrap());
            has_the_corners_of(&b, &offset);
        }
    }
}

/// The round of radius 2 about `x`, `y` and along z, from `low` to `high`.
fn round(x: f64, y: f64, low: f64, high: f64) -> Body {
    make_cylinder([x, y, low], 2.0, high - low).unwrap()
}

/// The part of the disc of radius 2 about `x` that lies before `edge`.
fn disc_before(x: f64, edge: f64) -> f64 {
    let h = ((edge - x) / 2.0).clamp(-1.0, 1.0);
    4.0 * (std::f64::consts::FRAC_PI_2 + h.asin() + h * (1.0 - h * h).sqrt())
}

/// The integral of `area` from `low` to `high` (Simpson).
fn sum(area: impl Fn(f64) -> f64, low: f64, high: f64) -> f64 {
    let step = (high - low) / 4000.0;
    let at = |i: u32| area(low + step * f64::from(i));
    let inner = (1..4000).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * at(i));
    (at(0) + inner.sum::<f64>() + at(4000)) * step / 3.0
}

/// A plate's top with holes in it moved out, and with posts on it moved in: each hole and post goes
/// on. (tangency-labs/solidcraft#42393: nothing reaches them, so no strip is made for each.)
#[test]
fn a_plate_with_holes_moves_out_and_one_with_posts_moves_in() {
    let circle = std::f64::consts::PI * 4.0;
    let plate = || block([0.0, 40.0], [0.0, 40.0], [0.0, 20.0]);
    let places = [8.0, 20.0, 32.0];
    let (mut drilled, mut studded) = (plate(), plate());
    for x in places {
        for y in places {
            drilled = combine(drilled, round(x, y, 12.0, 21.0), BooleanOp::Subtract);
            studded = combine(studded, round(x, y, 19.0, 25.0), BooleanOp::Union);
        }
    }
    let at = [14.0, 14.0, 20.0];
    for d in [0.5, 3.0] {
        let want = 1600.0 * (20.0 + d) - 9.0 * circle * (8.0 + d);
        is_right(&with_face_moved(&drilled, at, d), want);
        let want = 1600.0 * (20.0 - d) + 9.0 * circle * (5.0 + d);
        is_right(&with_face_moved(&studded, at, -d), want);
    }
}

/// A slot that widens upwards beside a hole, the top moved out: from 2.1 on the slot runs into the
/// hole. And a block whose side leans, with a post on its top, the top moved in: the side runs into
/// the post.
#[test]
fn a_moved_wall_whose_sides_run_into_a_hole_or_a_post() {
    let up = Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Z,
    };
    let circle = std::f64::consts::PI * 4.0;

    // the slot: half as wide as it is high above z = 16, so 2 to each side at the top
    let slot = |h: f64| (h - 16.0) * 0.5;
    let b = block([-20.0, 20.0], [-10.0, 10.0], [0.0, 20.0]);
    let tool = prism(&up, &[[0.0, 16.0], [2.5, 21.0], [-2.5, 21.0]], -3.0, 3.0);
    let b = combine(b, tool, BooleanOp::Subtract);
    let b = combine(b, round(5.5, 0.0, 10.0, 21.0), BooleanOp::Subtract);
    let start = 16000.0 - 48.0 - 10.0 * circle;
    is_right(&b, start);
    for d in [1.0, 2.0, 5.0] {
        let gone = |z: f64| 12.0 * slot(z) + circle - disc_before(5.5, slot(z));
        let want = start + 800.0 * d - sum(gone, 20.0, 20.0 + d);
        let at = [-15.0, 0.0, 20.0];
        if d < 3.0 {
            is_right(&with_face_moved(&b, at, d), want);
        } else {
            is_right_or_refused(&b, at, d, want);
        }
    }

    // the side goes from x = 10 at the foot to x = 20 at the top
    let side = |z: f64| 10.0 + 0.5 * z;
    let plan = [[-20.0, 0.0], [10.0, 0.0], [20.0, 20.0], [-20.0, 20.0]];
    let b = prism(&up, &plan, -10.0, 10.0);
    let b = combine(b, round(16.5, 0.0, 19.0, 25.0), BooleanOp::Union);
    let start = 14000.0 + 5.0 * circle;
    is_right(&b, start);
    for d in [1.0, 2.0, 6.0] {
        let gone = |z: f64| 20.0 * (20.0 + side(z)) - disc_before(16.5, side(z));
        let want = start - sum(gone, 20.0 - d, 20.0);
        let at = [-15.0, 0.0, 20.0];
        if d < 3.0 {
            is_right(&with_face_moved(&b, at, -d), want);
        } else {
            is_right_or_refused(&b, at, -d, want);
        }
    }
}

/// A wall with a rib and a post on it, moved in until its end passes the ridge of the roof, which lies
/// further along the next wall. Nothing reaches the post, but the usual move is refused, so the strip
/// is made all the same.
#[test]
fn a_wall_with_a_post_moves_in_past_a_ridge_further_along() {
    let front = Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Z,
    };
    // the front wall ends at x = 37.5, and the next one goes back by a third; the ridge is at x = 42
    let (end, ridge) = (37.5, 42.0);
    let roof = |x: f64| 30.0 + (x - ridge) * if x < ridge { 0.09 } else { 0.63 };
    let plan = [
        [0.0, 0.0],
        [end, 0.0],
        [60.0, 7.5],
        [60.0, 40.0],
        [0.0, 40.0],
    ];
    let b = prism(&Plane::XY, &plan, 0.0, 60.0);
    let outline = [
        [-5.0, 0.0],
        [65.0, 0.0],
        [65.0, roof(65.0)],
        [ridge, 30.0],
        [-5.0, roof(-5.0)],
    ];
    let b = combine(
        b,
        prism(&front, &outline, -50.0, 50.0),
        BooleanOp::Intersect,
    );
    let b = combine(
        b,
        block([23.5, 26.5], [-14.0, 10.0], [3.0, 15.0]),
        BooleanOp::Union,
    );
    let ring = Region2 {
        outer: Loop2::circle(Vec2::new(14.5, 13.0), 2.5),
        holes: vec![],
    };
    // (the plane's normal is -y)
    let post = extrude_planar_regions(&front, &[ring], -12.0, 8.0).unwrap();
    let b = combine(b, post, BooleanOp::Union);
    let circle = std::f64::consts::PI * 6.25;

    // both the roof and the depth are straight between these places
    let volume = |d: f64| {
        let turn = end + 3.0 * d;
        let deep = |x: f64| 40.0 - d.max((x - end) / 3.0);
        let mut at = [0.0, turn, ridge, 60.0];
        at.sort_by(f64::total_cmp);
        let bare: f64 = at
            .windows(2)
            .map(|w| {
                let (p, q) = (w[0], w[1]);
                let m = (p + q) / 2.0;
                let [p2, m2, q2] = [p, m, q].map(|x| roof(x) * deep(x));
                (q - p) / 6.0 * (p2 + 4.0 * m2 + q2)
            })
            .sum();
        bare + 36.0 * (14.0 + d) + circle * (8.0 + d)
    };
    is_right(&b, volume(0.0));
    for d in [1.0, 2.0, 3.0] {
        is_right(&with_face_moved(&b, [5.0, 0.0, 8.0], -d), volume(d));
    }
}

/// Where each corner of `b` lies.
fn corners(b: &Body) -> Vec<[f64; 3]> {
    let record = b.to_record().unwrap().0;
    record.vertices.iter().map(|v| v.point).collect()
}

/// How far `p` lies from `q`.
fn apart(p: [f64; 3], q: [f64; 3]) -> f64 {
    (p[0] - q[0]).hypot(p[1] - q[1]).hypot(p[2] - q[2])
}

/// `b` has a corner wherever `want` has one, and no other.
fn has_the_corners_of(b: &Body, want: &Body) {
    let (has, wants) = (corners(b), corners(want));
    for (these, those, which) in [(&has, &wants, "too many"), (&wants, &has, "missing")] {
        for &p in these {
            assert!(
                those.iter().any(|&q| apart(p, q) < 1e-6),
                "a corner {which}: {p:?}"
            );
        }
    }
}
