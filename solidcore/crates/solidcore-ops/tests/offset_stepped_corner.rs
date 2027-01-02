//! Corners of four faces with two inside and two outside edges by turns, where the rule of
//! tangency-labs/solidcraft#39690 refused a draft and built a pocket wrong with no message. Every
//! volume is by hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, offset_faces, Body, BooleanOp, CheckLevel};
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

/// A block whose top and bottom each change slope along one line across its plan.
struct Folded {
    /// The plan, counterclockwise, a wall over each edge.
    plan: Vec<[f64; 2]>,
    /// The line: the turn of its normal from x, in degrees, and its distance from the origin.
    line: (f64, f64),
    /// The top's height on the line and its slopes before and after it; the bottom's.
    top: [f64; 3],
    bottom: [f64; 3],
}

impl Folded {
    /// How far `p` is past the line.
    fn past(&self, p: [f64; 2]) -> f64 {
        let (sine, cosine) = self.line.0.to_radians().sin_cos();
        p[0] * cosine + p[1] * sine - self.line.1
    }

    fn body(&self) -> Body {
        let (sine, cosine) = self.line.0.to_radians().sin_cos();
        let across = Vec3::new(cosine, sine, 0.0);
        let upright = Plane {
            origin: across * self.line.1,
            x: across,
            y: Vec3::new(0.0, 0.0, 1.0),
        };
        let ([top, up, on], [bottom, below, after]) = (self.top, self.bottom);
        let side = [
            [-90.0, bottom - 90.0 * below],
            [0.0, bottom],
            [90.0, bottom + 90.0 * after],
            [90.0, top + 90.0 * on],
            [0.0, top],
            [-90.0, top - 90.0 * up],
        ];
        combine(
            prism(&Plane::XY, &self.plan, -600.0, 600.0),
            prism(&upright, &side, -450.0, 450.0),
            BooleanOp::Intersect,
        )
    }

    /// The volume over the plan `plan`: on each side of the line the height is linear, so each
    /// triangle of that side counts its area times the mean height of its corners.
    fn volume(&self, plan: &[[f64; 2]]) -> f64 {
        let mut volume = 0.0;
        for (sign, slope) in [(-1.0, 1), (1.0, 2)] {
            let mut piece = Vec::new();
            for (i, &a) in plan.iter().enumerate() {
                let b = plan[(i + 1) % plan.len()];
                let (from, to) = (sign * self.past(a), sign * self.past(b));
                if from >= 0.0 {
                    piece.push(a);
                }
                if (from >= 0.0) != (to >= 0.0) {
                    let t = from / (from - to);
                    piece.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
                }
            }
            let height = |p: [f64; 2]| {
                let slopes = self.top[slope] - self.bottom[slope];
                self.top[0] - self.bottom[0] + self.past(p) * slopes
            };
            let Some(&o) = piece.first() else { continue };
            for w in piece.windows(2) {
                let (p, q) = (w[0], w[1]);
                let twice = (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
                volume += twice / 6.0 * (height(o) + height(p) + height(q));
            }
        }
        volume
    }

    /// The plan with wall `wall` moved out by `out`.
    fn moved(&self, wall: usize, out: f64) -> Vec<[f64; 2]> {
        let n = self.plan.len();
        let at = |i: usize| self.plan[i % n];
        let (a, b) = (at(wall), at(wall + 1));
        let along = [b[0] - a[0], b[1] - a[1]];
        let long = along[0].hypot(along[1]);
        // where the wall's new line crosses the line from `p` to `q`
        let meets = |p: [f64; 2], q: [f64; 2]| {
            let height =
                |r: [f64; 2]| ((r[0] - a[0]) * along[1] - (r[1] - a[1]) * along[0]) / long - out;
            let t = height(p) / (height(p) - height(q));
            [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]
        };
        let mut plan = self.plan.clone();
        plan[wall] = meets(at(wall + n - 1), a);
        plan[(wall + 1) % n] = meets(b, at(wall + 2));
        plan
    }

    /// Moves wall `wall` out by `out` with Offset Face and checks the volume.
    fn moves(&self, wall: usize, out: f64) {
        let b = self.body();
        is_right(&b, self.volume(&self.plan));
        let order = b.to_record().unwrap().1;
        let (p, q) = (self.plan[wall], self.plan[(wall + 1) % self.plan.len()]);
        let middle = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
        let past = self.past(middle);
        let height = |z: [f64; 3]| z[0] + past * if past < 0.0 { z[1] } else { z[2] };
        let z = (height(self.top) + height(self.bottom)) / 2.0;
        let face = b
            .face_at(&order, [middle[0], middle[1], z], 1e-3)
            .unwrap()
            .expect("a wall");
        let moved = offset_faces(&b, &order, &[face], out);
        assert!(moved.is_ok(), "wall {wall} by {out}: {moved:?}");
        is_right(&b, self.volume(&self.moved(wall, out)));
    }
}

/// The top's fold starts in the inside corner of two walls and runs 0.28 degrees off the second,
/// so five faces meet in the corner, and beside that wall the slope is a strip that is 0.24 wide
/// at its far end. Moved in, the wall's upright edge rises past the strip's plane to the flat
/// behind the fold, and past 0.2364 the strip is gone. Before, the edge ended at the strip's plane
/// and the flat was left hanging over it (109644.970 at 1.5).
#[test]
fn a_wall_beside_a_fold_that_starts_in_the_corner_moves_past_the_strip() {
    let plan = [
        [0.0, 0.0],
        [21.073, 0.0],
        [44.525, -42.486],
        [44.525, 40.0],
        [0.0, 40.0],
    ];
    let part = Folded {
        plan: plan.to_vec(),
        line: (29.18, 18.398_674_443),
        top: [37.186_137_528, -1.0, 0.0],
        bottom: [0.0, 0.0, -1.0],
    };
    let by_hand = part.volume(&part.moved(1, -1.5));
    assert!((by_hand - 109_556.592_7).abs() < 1e-3, "{by_hand}");
    // where the strip's far end closes
    let gone = 0.236_395_516_111_027_6;
    for out in [
        -0.05, -0.23, -gone, -0.3, -0.5, -1.5, -1.641, 0.05, 0.5, 1.5,
    ] {
        part.moves(1, out);
    }
}

/// The same corner with a ridge in the top and a valley in the bottom, and each of its two walls
/// moved both ways.
#[test]
fn both_walls_beside_a_ridge_that_starts_in_the_corner_move() {
    let part = Folded {
        plan: vec![
            [0.0, 0.0],
            [20.0, 0.0],
            [30.0, -25.0],
            [30.0, 45.0],
            [0.0, 45.0],
        ],
        line: (30.0, 20.0 * 30.0_f64.to_radians().cos()),
        top: [60.0, 0.4, -0.2],
        bottom: [0.0, -0.3, 0.5],
    };
    for wall in [0, 1] {
        for out in [-1.5, -0.4, 0.4, 1.5] {
            part.moves(wall, out);
        }
    }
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
