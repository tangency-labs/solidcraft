//! Corners of four faces with two inside and two outside edges by turns, where the rule of
//! tangency-labs/solidcraft#39690 refused a draft and built a pocket wrong with no message. Every
//! volume is by hand. Then one wall of a corner moved where an end face of the part, or the corner's
//! other wall, changes slope a little beside the corner (#33940).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, offset_faces, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::PI;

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

/// The corner's x.
const S: f64 = 20.0;
/// The part runs from x = 0 to here,
const END: f64 = 40.0;
/// and from its two walls to y = here.
const BACK: f64 = 30.0;

/// The height at `x` of a face that has the height `base` at the crease, the slope `left` before
/// it and `right` after it.
fn height(base: f64, crease: f64, [left, right]: [f64; 2], x: f64) -> f64 {
    base + (x - crease) * if x < crease { left } else { right }
}

/// The part: walls y = 0 (x < 20) and y = `slope` (x - 20) in front, y = 30 behind, between a
/// lower face through z = 0 and an upper one through z = 40 at x = `crease` with the slopes
/// `lower` and `upper`.
fn part(slope: f64, crease: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    let far = slope * (END - S);
    let plan = [[0.0, 0.0], [S, 0.0], [END, far], [END, BACK], [0.0, BACK]];
    let walls = prism(&Plane::XY, &plan, -200.0, 300.0);
    let mut side = Vec::new();
    for x in [-5.0, crease, END + 5.0] {
        if x != crease || lower[0] != lower[1] {
            side.push([x, height(0.0, crease, lower, x)]);
        }
    }
    for x in [END + 5.0, crease, -5.0] {
        if x != crease || upper[0] != upper[1] {
            side.push([x, height(40.0, crease, upper, x)]);
        }
    }
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let between = prism(&upright, &side, -100.0, 100.0);
    combine(walls, between, BooleanOp::Intersect)
}

/// The volume of [`part`] with the front walls moved out by `out`: over x it is `30 - front(x)`
/// deep and `upper(x) - lower(x)` high, `front` the lower of the two walls' lines at an inside
/// corner (`slope < 0`) and the higher at an outside one. Between the ends, the crease and the
/// walls' new corner both are straight in x, so Simpson's rule on each piece is exact.
fn by_hand(slope: f64, crease: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    let second = out[1] * (1.0 + slope * slope).sqrt();
    let front = |x: f64| {
        let (a, b) = (-out[0], slope * (x - S) - second);
        if slope < 0.0 {
            a.min(b)
        } else {
            a.max(b)
        }
    };
    let section = |x: f64| {
        (BACK - front(x)) * (height(40.0, crease, upper, x) - height(0.0, crease, lower, x))
    };
    let corner = (S + (second - out[0]) / slope).clamp(0.0, END);
    let (mut from, mut volume) = (0.0, 0.0);
    for to in [corner.min(crease), corner.max(crease), END] {
        volume +=
            (to - from) / 6.0 * (section(from) + 4.0 * section((from + to) / 2.0) + section(to));
        from = to;
    }
    volume
}

const FLAT: [f64; 2] = [0.0, 0.0];

/// The first wall moved out at an inside corner, the top creased 1 mm past it: up to the crease
/// (0.4 mm) the part is right. 9 mm out the crease has to end on the moved wall, which the move
/// can't build: it says so and leaves the part as it was, and never runs the first half of the
/// top on past the crease.
#[test]
fn a_crease_past_an_inside_corner_is_not_run_over() {
    let (slope, crease, upper) = (-0.5, 21.0, [-2.9, 0.1]);
    for (d, builds) in [(0.4, true), (9.0, false)] {
        let b = part(slope, crease, FLAT, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        let moved = offset_faces(&b, &order, &[f.expect("a wall")], d);
        assert_eq!(moved.is_ok(), builds, "{d}");
        let out = if builds { d } else { 0.0 };
        is_right(&b, by_hand(slope, crease, FLAT, upper, [out, 0.0]));
    }
}

/// The first wall moved out at an outside corner, the top creased in a valley 8 mm before it: the
/// walls' new corner reaches the crease at 4 mm, and past it the second wall meets the first half
/// of the top.
#[test]
fn a_wall_moves_out_past_a_valley_beside_an_outside_corner() {
    let (slope, crease, upper) = (0.5, 12.0, [0.0, 0.3]);
    for d in [3.0, 4.0, 6.0] {
        let b = part(slope, crease, FLAT, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        offset_faces(&b, &order, &[f.expect("a wall")], d).unwrap();
        is_right(&b, by_hand(slope, crease, FLAT, upper, [d, 0.0]));
    }
}

/// The first wall moved out at an outside corner by just what brings the new corner to the crease,
/// the top and the bottom both creased there, so steep before it that their first halves cross
/// 20 / 2.9 mm behind the crease, before the old corner. The part between them past the second wall
/// is not the wall's: the move is built without it, or refused with the part left as it was.
#[test]
fn a_wall_moved_to_a_crease_of_top_and_bottom_takes_nothing_past_the_other_wall() {
    let (slope, upper) = (0.5, [-2.9, 0.1]);
    let lower = [2.9, -0.1];
    for (crease, d) in [(12.0, 4.0), (8.0, 6.0)] {
        let b = part(slope, crease, lower, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        let moved = offset_faces(&b, &order, &[f.expect("a wall")], d);
        let out = if moved.is_ok() { d } else { 0.0 };
        is_right(&b, by_hand(slope, crease, lower, upper, [out, 0.0]));
    }
}

/// The block x 0 to 40, y 0 to 30, z 0 to the lower of 38 + x and 40 + y / 2 with a leg in front
/// of its wall y = 0, up to x = 40: `side` is the leg's other side, from that wall to the leg's
/// end. `round` stands in for the last piece of the side.
fn legged(side: &[[f64; 2]], round: Option<Seg2>) -> Body {
    let mut corners = vec![[0.0, 0.0]];
    corners.extend(side);
    corners.extend([[40.0, side.last().unwrap()[1]], [40.0, 30.0], [0.0, 30.0]]);
    let corners: Vec<Vec2> = corners.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let mut outer = Loop2::polygon(&corners);
    if let Some(round) = round {
        *outer.segs.get_mut(side.len() - 1).unwrap() = round;
    }
    let region = Region2 {
        outer,
        holes: vec![],
    };
    let mut body = extrude_planar_regions(&Plane::XY, &[region], 0.0, 100.0).unwrap();
    let left = [[-5.0, -5.0], [45.0, -5.0], [45.0, 83.0], [-5.0, 33.0]];
    let front = [[-20.0, -5.0], [40.0, -5.0], [40.0, 60.0], [-20.0, 30.0]];
    for (x, under) in [([1.0, 0.0], left), ([0.0, 1.0], front)] {
        let plane = Plane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            x: Vec3::new(x[0], x[1], 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
        };
        let under = prism(&plane, &under, -100.0, 100.0);
        body = combine(body, under, BooleanOp::Intersect);
    }
    body
}

/// The wall beside a leg moved out by more than 4 mm, where the slope 38 + x ends on it, and to or
/// past the place where the leg's side turns: a valley, a ridge just there, a round.
///
/// By hand: the block out to y = -d less the 17^3 / 3 the slope takes off it, and the leg from
/// there on. Its section at y = -u is (40 - side) (40 - u / 2), exact by Simpson's rule for a
/// straight side; the round of radius 4 about (24, -6) leaves its square less a quarter disc.
#[test]
fn a_wall_moves_out_past_the_place_where_the_leg_beside_it_turns() {
    let leg = |from: f64, lean: f64| {
        let at = |u: f64| (20.0 + lean * (u - 5.0)) * (40.0 - u / 2.0);
        (12.0 - from) / 6.0 * (at(from) + 4.0 * at((from + 12.0) / 2.0) + at(12.0))
    };
    let round = Seg2::Arc {
        center: Vec2::new(24.0, -6.0),
        radius: 4.0,
        start: PI,
        sweep: PI / 2.0,
    };
    let cases = [
        (
            "a valley",
            legged(&[[20.0, 0.0], [20.0, -5.0], [14.0, -12.0]], None),
            7.0,
            leg(7.0, 6.0 / 7.0),
        ),
        (
            "to a ridge",
            legged(&[[20.0, 0.0], [20.0, -5.0], [26.0, -12.0]], None),
            5.0,
            leg(5.0, -6.0 / 7.0),
        ),
        (
            "to a round",
            legged(&[[20.0, 0.0], [20.0, -6.0], [24.0, -10.0]], Some(round)),
            6.0,
            2880.0 - 576.0 + 148.0 * PI - 32.0 / 3.0,
        ),
    ];
    let mut refused = Vec::new();
    for (name, b, d, leg) in cases {
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        if let Err(e) = offset_faces(&b, &order, &[f.expect("a wall")], d) {
            refused.push(format!("{name}: {e}"));
            continue;
        }
        let block = 40.0 * (40.0 * (30.0 + d) + (900.0 - d * d) / 4.0);
        is_right(&b, block - 17.0_f64.powi(3) / 3.0 + leg);
    }
    assert!(refused.is_empty(), "{refused:#?}");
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

/// A part with the walls y = 0 (x < 20) and y = `slope` (x - 20) in front and y = 30 behind, from
/// x = 0 to 40, whose bottom and top fold where the two walls meet: they pass z = 0 and z = 40 at
/// x = 20, with the slopes `lower` and `upper` before and after it. And its volume: its section at x
/// is a square in x at most on each side of 20, so Simpson's rule is exact.
fn folded_at_both_ends(slope: f64, lower: [f64; 2], upper: [f64; 2]) -> (Body, f64) {
    let height = |base: f64, [left, right]: [f64; 2], x: f64| {
        base + (x - 20.0) * if x < 20.0 { left } else { right }
    };
    let far = slope * 20.0;
    let plan = [
        [0.0, 0.0],
        [20.0, 0.0],
        [40.0, far],
        [40.0, 30.0],
        [0.0, 30.0],
    ];
    let side = [
        [-5.0, height(0.0, lower, -5.0)],
        [20.0, 0.0],
        [45.0, height(0.0, lower, 45.0)],
        [45.0, height(40.0, upper, 45.0)],
        [20.0, 40.0],
        [-5.0, height(40.0, upper, -5.0)],
    ];
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let b = combine(
        prism(&Plane::XY, &plan, -60.0, 100.0),
        prism(&upright, &side, -100.0, 100.0),
        BooleanOp::Intersect,
    );
    let section = |x: f64| {
        let front = (slope * (x - 20.0)) * if x < 20.0 { 0.0 } else { 1.0 };
        (30.0 - front) * (height(40.0, upper, x) - height(0.0, lower, x))
    };
    let half = |a: f64| 20.0 / 6.0 * (section(a) + 4.0 * section(a + 10.0) + section(a + 20.0));
    (b, half(0.0) + half(20.0))
}

/// Each wall in turn moved out or in and back by as much, where the bottom and the top both fold at
/// the walls' corner: the part is as it was, with as many faces.
///
/// After the first move a short edge stands at each fold, and the move back closes it to a point.
/// The wall closes one at each end, which was refused as an edge that vanishes
/// (tangency-labs/solidcraft#39955).
#[test]
fn a_wall_moved_beside_two_folds_goes_back() {
    let ends = [([0.4, -0.2], [-0.2, 0.7]), ([-0.3, 0.1], [0.25, 0.45])];
    let mut wrong = Vec::new();
    for slope in [-0.5_f64, 0.5] {
        let length = (1.0 + slope * slope).sqrt();
        let walls = [
            ([5.0, 0.0, 20.0], [0.0, -1.0]),
            ([35.0, 15.0 * slope, 20.0], [slope / length, -1.0 / length]),
        ];
        // at the inside corner the first move in is refused
        let moves: &[f64] = if slope < 0.0 {
            &[0.3, 1.5, 3.0]
        } else {
            &[-1.5, -0.3, 0.3, 3.0]
        };
        for (lower, upper) in ends {
            let (start, want) = folded_at_both_ends(slope, lower, upper);
            is_right(&start, want);
            let faces = start.to_record().unwrap().0.faces.len();
            for &d in moves {
                for ([px, py, pz], [x, y]) in walls {
                    let what = format!("slope {slope}, {lower:?} {upper:?}, y {py} by {d}");
                    let b = start.copy().unwrap();
                    let there = [px + d * x, py + d * y, pz];
                    let by = |at: [f64; 3], d: f64| {
                        let order = b.to_record().unwrap().1;
                        let f = b.face_at(&order, at, 1e-3).unwrap().expect("a wall");
                        offset_faces(&b, &order, &[f], d)
                    };
                    let done = by([px, py, pz], d).and_then(|()| by(there, -d));
                    if let Err(e) = done {
                        wrong.push(format!("{what}: {e}"));
                        continue;
                    }
                    is_right(&b, want);
                    let left = b.to_record().unwrap().0.faces.len();
                    if left != faces {
                        wrong.push(format!("{what}: {left} faces, not {faces}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A part cut 18.4 high out of a block of 1000: its wall is a small piece of the plane it lies
/// on, of which the search for room behind the wall found one point, beside an edge, and moving
/// the wall back in after it had moved out 0.827 was refused for want of room
/// (tangency-labs/solidcraft#39955).
///
/// The lower face falls by half of the way past the crease, so the volume is the plan's area
/// times the height, and half the first moment of the plan's piece past the crease.
#[test]
fn a_wall_that_is_a_small_piece_of_its_plane_goes_back() {
    let top = 18.448_392_965_707_612;
    let along = [0.961_799_568_742_818_8, -0.273_754_615_606_984_4];
    let plan = [
        [-17.432_492_503_388_04, 0.0],
        [0.0, 0.0],
        [33.132_722_541_690_17, -20.523_647_087_161_37],
        [33.646_674_145_920_56, 44.113_496_572_961_33],
        [-17.067_069_384_602_384, 44.113_496_572_961_33],
    ];
    let block = prism(&Plane::XY, &plan, -500.0, 500.0);
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(along[0], along[1], 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let side = [
        [-250.0, 0.0],
        [0.0, 0.0],
        [250.0, -125.0],
        [250.0, top],
        [-250.0, top],
    ];
    let b = combine(
        block,
        prism(&upright, &side, -350.0, 350.0),
        BooleanOp::Intersect,
    );

    // a polygon's area, and its first moment over the way past the crease
    let past = |p: [f64; 2]| p[0] * along[0] + p[1] * along[1];
    let sums = |points: &[[f64; 2]]| {
        let next = points.iter().cycle().skip(1);
        points
            .iter()
            .zip(next)
            .fold([0.0; 2], |[area, moment], (&p, &q)| {
                let twice = p[0] * q[1] - q[0] * p[1];
                [
                    area + twice / 2.0,
                    moment + twice * (past(p) + past(q)) / 6.0,
                ]
            })
    };
    let mut beyond = Vec::new();
    for (&p, &q) in plan.iter().zip(plan.iter().cycle().skip(1)) {
        let (a, b) = (past(p), past(q));
        if a >= 0.0 {
            beyond.push(p);
        }
        if a * b < 0.0 {
            let t = a / (a - b);
            beyond.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
        }
    }
    let want = sums(&plan)[0] * top + sums(&beyond)[1] / 2.0;
    for (y, d) in [(0.0, 0.827), (-0.827, -0.827)] {
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [-8.7, y, 9.2], 1e-3).unwrap();
        offset_faces(&b, &order, &[f.expect("the wall")], d).unwrap();
    }
    is_right(&b, want);
}
