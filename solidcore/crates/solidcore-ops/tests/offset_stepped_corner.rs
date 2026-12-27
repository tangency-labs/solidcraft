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
use solidcore_ops::{draft, offset_faces, session, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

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

/// How far the parts of [`over_a_bend`] reach: along x to both ends, up and back.
const BEND: [f64; 4] = [200.0, 240.0, 250.0, 400.0];

/// A body over y > `front`, from the bottom up to z = 250, for x from -200 to 240: the front is
/// y = 0 before x = 0 and y = `slope` x after it, and the bottom, level at x = 0, falls along an
/// arc of radius `radii[0]` before x = 0 and of `radii[1]` after it (it rises where the radius is
/// below zero, and is flat where it is 0). `hollow` cuts that body out of a block around it.
fn over_a_bend(slope: f64, radii: [f64; 2], hollow: bool) -> Body {
    let [left, right, top, back] = BEND;
    let plan = [
        [-left, 0.0],
        [0.0, 0.0],
        [right, slope * right],
        [right, back],
        [-left, back],
    ];
    let (from, to) = (-left - 60.0, right + 60.0);
    let point = |x: f64, z: f64| Vec2::new(x, z);
    let fall = |x: f64| {
        let radius = radii[usize::from(x > 0.0)];
        if radius == 0.0 {
            0.0
        } else {
            radius - radius.signum() * (radius * radius - x * x).sqrt()
        }
    };
    // the bottom's piece from x = `a` to `b`
    let piece = |a: f64, b: f64| {
        let radius = radii[usize::from(a + b > 0.0)];
        if radius == 0.0 {
            return Seg2::Line {
                a: point(a, 0.0),
                b: point(b, 0.0),
            };
        }
        let angle = |x: f64| (radius - fall(x)).atan2(x);
        Seg2::Arc {
            center: point(0.0, -radius),
            radius: radius.abs(),
            start: angle(a),
            sweep: angle(b) - angle(a),
        }
    };
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line {
        a: point(a[0], a[1]),
        b: point(b[0], b[1]),
    };
    let side = Region2 {
        outer: Loop2 {
            segs: vec![
                piece(from, 0.0),
                piece(0.0, to),
                line([to, -fall(to)], [to, top]),
                line([to, top], [from, top]),
                line([from, top], [from, -fall(from)]),
            ],
        },
        holes: vec![],
    };
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let body = combine(
        prism(&Plane::XY, &plan, -300.0, 300.0),
        extrude_planar_regions(&upright, &[side], -500.0, 500.0).unwrap(),
        BooleanOp::Intersect,
    );
    if hollow {
        let around = block([-250.0, 290.0], [-100.0, 450.0], [-100.0, 300.0]);
        combine(around, body, BooleanOp::Subtract)
    } else {
        body
    }
}

/// The volume of [`over_a_bend`]'s body with its first front wall moved out by `out[0]` and its
/// second by `out[1]`. The walls then meet at x = c, and each piece of the body between the two
/// ends, x = 0 and c has a depth linear in x times a height that is constant or an arc's:
/// with s = sqrt(R^2 - x^2), the integral of s is (x s + R^2 asin(x / R)) / 2, and that of x s
/// is -s^3 / 3.
fn volume_over_a_bend(slope: f64, radii: [f64; 2], out: [f64; 2], hollow: bool) -> f64 {
    let [left, right, top, back] = BEND;
    let second = -out[1] * (1.0 + slope * slope).sqrt();
    let c = (-out[0] - second) / slope;
    assert!(-left < c && c < right, "the walls meet at x = {c}");
    let mut ends = [-left, c.min(0.0), c.max(0.0), right];
    ends.sort_by(f64::total_cmp);
    let mut volume = 0.0;
    for e in ends.windows(2) {
        let middle = (e[0] + e[1]) / 2.0;
        // depth: back - (a + b x)
        let (a, b) = if middle < c {
            (-out[0], 0.0)
        } else {
            (second, slope)
        };
        let radius = radii[usize::from(middle > 0.0)];
        let (size, sign) = (radius.abs(), radius.signum());
        let upto = |x: f64| {
            let depth = (back - a) * x - b * x * x / 2.0;
            if radius == 0.0 {
                return top * depth;
            }
            // height: top + fall = top + radius - sign s
            let s = (size * size - x * x).sqrt();
            let under = (x * s + size * size * (x / size).asin()) / 2.0;
            (top + radius) * depth - sign * ((back - a) * under + b * s.powi(3) / 3.0)
        };
        volume += upto(e[1]) - upto(e[0]);
    }
    if hollow {
        540.0 * 550.0 * 400.0 - volume
    } else {
        volume
    }
}

/// (tangency-labs/solidcraft#41630) Two front walls turn by a few degrees just where the bottom
/// turns from flat to round. One of them moves by 2, so that they meet beside that line, over the
/// flat part or over the round one. The bottom's two parts still meet along their line, which now
/// ends on one wall, and the other wall's foot runs over both. Before, the bottom's flat part ran
/// on to the new corner, 7.71 off in the first case and with no message, or the move was refused.
#[test]
fn a_wall_moves_over_a_bottom_that_turns_from_flat_to_round() {
    // the issue's own part and its volume
    let turn = -10.0_f64 / 240.0;
    let of_issue = volume_over_a_bend(turn, [0.0, 1200.0], [0.0, -2.0], false);
    assert!((of_issue - 44_975_230.30).abs() < 0.01, "{of_issue}");

    let mut failures = Vec::new();
    for degrees in [-2.385_944_f64, -1.0, 5.0] {
        let slope = degrees.to_radians().tan();
        for radii in [[0.0, 1200.0], [0.0, -1200.0], [1500.0, 0.0]] {
            for hollow in [false, true] {
                for (wall, out) in [(0, -2.0), (0, 2.0), (1, -2.0), (1, 2.0)] {
                    let case = format!("{degrees} deg, {radii:?}, {hollow}, wall {wall} by {out}");
                    let b = over_a_bend(slope, radii, hollow);
                    is_right(&b, volume_over_a_bend(slope, radii, [0.0; 2], hollow));
                    let order = b.to_record().unwrap().1;
                    let x: f64 = [-100.0, 120.0][wall];
                    let at = [x, slope * x.max(0.0), 100.0];
                    let face = b.face_at(&order, at, 1e-3).unwrap().expect("a wall");
                    // out of the body is into the block around the hollow
                    let distance = if hollow { -out } else { out };
                    if let Err(e) = offset_faces(&b, &order, &[face], distance) {
                        failures.push(format!("{case}: {e}"));
                        continue;
                    }
                    let mut moved = [0.0; 2];
                    moved[wall] = out;
                    let want = volume_over_a_bend(slope, radii, moved, hollow);
                    let (got, report) =
                        (b.volume(1e-10).unwrap(), b.check(CheckLevel::All).unwrap());
                    if !report.is_valid() || (got - want).abs() > 1e-8 * want {
                        failures.push(format!("{case}: {got}, not {want} {}", report.text));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A body from x = -20 to 20 with its back at y = 30, whose front and bottom and top each change
/// at x = 0. The front starts as y = 0 and goes on by `front`, up to (20, `end`); the bottom is
/// z = 0 in two halves, the second level or an arc of radius 300 that rises; the top is z = 20
/// before x = 0 and rises by `rise` x after it.
fn over_a_split_bottom(front: Seg2, end: f64, round: bool, rise: f64) -> Body {
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line {
        a: Vec2::new(a[0], a[1]),
        b: Vec2::new(b[0], b[1]),
    };
    let extruded = |plane: &Plane, segs: Vec<Seg2>, from: f64, to: f64| {
        let region = Region2 {
            outer: Loop2 { segs },
            holes: vec![],
        };
        extrude_planar_regions(plane, &[region], from, to).unwrap()
    };
    let plan = vec![
        line([-20.0, 0.0], [0.0, 0.0]),
        front,
        line([20.0, end], [20.0, 30.0]),
        line([20.0, 30.0], [-20.0, 30.0]),
        line([-20.0, 30.0], [-20.0, 0.0]),
    ];
    let turn = (30.0_f64 / 300.0).asin();
    let lift = if round {
        300.0 - 300.0 * turn.cos()
    } else {
        0.0
    };
    let second = if round {
        Seg2::Arc {
            center: Vec2::new(0.0, 300.0),
            radius: 300.0,
            start: -std::f64::consts::FRAC_PI_2,
            sweep: turn,
        }
    } else {
        line([0.0, 0.0], [30.0, 0.0])
    };
    let high = 20.0 + 30.0 * rise;
    let mut side = vec![
        line([-30.0, 0.0], [0.0, 0.0]),
        second,
        line([30.0, lift], [30.0, high]),
    ];
    if rise == 0.0 {
        side.push(line([30.0, high], [-30.0, 20.0]));
    } else {
        side.push(line([30.0, high], [0.0, 20.0]));
        side.push(line([0.0, 20.0], [-30.0, 20.0]));
    }
    side.push(line([-30.0, 20.0], [-30.0, 0.0]));
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    combine(
        extruded(&Plane::XY, plan, -10.0, 60.0),
        extruded(&upright, side, -60.0, 60.0),
        BooleanOp::Intersect,
    )
}

/// Moves the front of [`over_a_split_bottom`] before x = 0 out by 1, from the volume `before` to
/// `after`.
fn its_front_moves(b: &Body, before: f64, after: f64) {
    is_right(b, before);
    let order = b.to_record().unwrap().1;
    let wall = b.face_at(&order, [-10.0, 0.0, 10.0], 1e-3).unwrap();
    offset_faces(b, &order, &[wall.expect("a wall")], 1.0).unwrap();
    is_right(b, after);
}

/// (tangency-labs/solidcraft#41630, bherbruck's part) A flat bottom split in two along x = 0, where
/// a flat wall and an arc wall of radius 100 meet. The flat wall moves out by 1, so that the arc
/// wall grows past its old end, along an arc: the bottom's other half lies in the same plane and
/// had the straight line between that arc's ends taken for its foot, and the move refused.
#[test]
fn an_arc_wall_over_a_split_bottom_grows_past_its_old_end() {
    // as the app has them: the arc wall is a cylinder, which runs on round its axis
    let fixes = solidcore::kernel::UpstreamFixes::NAMES;
    session::set_thread_fixes(fixes.iter().copied()).unwrap();
    // the arc starts at the origin with slope 0.2
    let (radius, slope) = (100.0_f64, 0.2_f64);
    let long = (1.0 + slope * slope).sqrt();
    let (cx, cy) = (-radius * slope / long, radius / long);
    let front = |x: f64| cy - (radius * radius - (x - cx) * (x - cx)).sqrt();
    let end = front(20.0);
    let start = (-cy).atan2(-cx);
    let arc = Seg2::Arc {
        center: Vec2::new(cx, cy),
        radius,
        start,
        sweep: (end - cy).atan2(20.0 - cx) - start,
    };
    // the area under the arc from x = `a` to 20
    let under = |a: f64| {
        let upto = |x: f64| {
            let (u, s) = (x - cx, cy - front(x));
            cy * x - (u * s + radius * radius * (u / radius).asin()) / 2.0
        };
        upto(20.0) - upto(a)
    };
    // the moved wall y = -1 meets the arc at x = c
    let c = cx + (radius * radius - (cy + 1.0) * (cy + 1.0)).sqrt();
    let before = 20.0 * (1200.0 - under(0.0));
    let after = 20.0 * (1200.0 + (c + 20.0) - under(c));
    assert!((after - 23_250.578).abs() < 0.001, "{after}");
    its_front_moves(&over_a_split_bottom(arc, end, false, 0.0), before, after);
}

/// (tangency-labs/solidcraft#41630, bherbruck's part) The same with a wall that falls away by
/// y = -0.2 x and a top that rises from a fold at x = 0. The new corner stands at x = 5, where the
/// top has risen by 1: the fold runs on to the moved wall, over a round bottom and over a split flat
/// one. The top had run on level to the corner, which left out a corner of 5 x 1 x 1.
#[test]
fn a_top_s_fold_runs_on_over_a_split_bottom() {
    let front = Seg2::Line {
        a: Vec2::new(0.0, 0.0),
        b: Vec2::new(20.0, -4.0),
    };
    // depth times height: 30 x 20 before x = 0, (30 + 0.2 x) (20 + 0.2 x) after it, and the moved
    // wall adds 1 x 20 before x = 0 and (1 - 0.2 x) (20 + 0.2 x) from there to x = 5
    let whole = 12_000.0 + 12_000.0 + 10.0 * 200.0 + 0.04 * 8_000.0 / 3.0;
    let added = 400.0 + 100.0 - 3.8 * 12.5 - 0.04 * 125.0 / 3.0;
    // under the arc: 300 - s with s = sqrt(300^2 - x^2), whose integral is
    // (x s + 300^2 asin(x / 300)) / 2 and that of x s is -s^3 / 3
    let s = |x: f64| (90_000.0 - x * x).sqrt();
    let (plain, first) = (
        |x: f64| 300.0 * x - (x * s(x) + 90_000.0 * (x / 300.0).asin()) / 2.0,
        |x: f64| 150.0 * x * x + (s(x).powi(3) - 27_000_000.0) / 3.0,
    );
    let taken = 30.0 * plain(20.0) + 0.2 * first(20.0);
    let taken_more = plain(5.0) - 0.2 * first(5.0);
    for round in [false, true] {
        let (before, after) = if round {
            (whole - taken, whole + added - taken - taken_more)
        } else {
            (whole, whole + added)
        };
        if round {
            assert!((after - 26_410.717).abs() < 0.001, "{after}");
        }
        its_front_moves(&over_a_split_bottom(front, -4.0, round, 0.2), before, after);
    }
}
