//! A face moved until the fillet that follows it rolls over a pin or a hole on the face beside
//! it: the fillet is put back round the pin or hole, which stays. Each result is compared with
//! the same shape made the other way round: moved first, filleted, and the pin joined or the
//! hole cut last. So is a face moved away from the chamfer of a hole's slanted rim that ends on it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore::math::det;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::{
    boolean::boolean, make_box, make_cone, make_cylinder, offset_faces, Body, BooleanOp,
    CheckLevel, Error,
};

/// The top of the plate every case stands on.
const TOP: f64 = 12.0;

fn joined(a: Body, b: Body, op: BooleanOp) -> Body {
    boolean(a, b, op).unwrap().unwrap()
}

/// `b` with the edge at `at` rounded 2.
fn rounded(b: Body, at: [f64; 3]) -> Body {
    let edge = solidcore_ops::pick::edges(&b, &[at], 1e-6)
        .unwrap()
        .unwrap()[0];
    blend(&b, Blend::Round, &[edge], &[2.0], &[], Corners::Filled).unwrap();
    b
}

/// `b` with its face at `at` moved `d` along its normal.
fn moved(b: Body, at: [f64; 3], d: f64) -> Result<Body, Error> {
    moved_together(b, &[at], d)
}

/// `b` with its faces at `picks` moved `d` along their normals in one go.
fn moved_together(b: Body, picks: &[[f64; 3]], d: f64) -> Result<Body, Error> {
    let order = b.to_record().unwrap().1;
    let at = |&p| b.face_at(&order, p, 1e-3).unwrap().expect("a face there");
    let faces: Vec<_> = picks.iter().map(at).collect();
    offset_faces(&b, &order, &faces, d)?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    Ok(b)
}

/// A feature with its middle at `(x, y)` on the plate's top: the tool, how it goes on, and the
/// tool that makes it last, once the fillet stands over its place.
type Feature = (&'static str, BooleanOp, fn(f64, f64) -> [Body; 2]);

const FEATURES: [Feature; 6] = [
    ("round pin", BooleanOp::Union, |x, y| {
        [10.0; 2].map(|z| make_cylinder([x, y, z], 0.4, 8.0).unwrap())
    }),
    ("low square pin", BooleanOp::Union, |x, y| {
        [0.3; 2].map(|h| square(x, y, 10.0, 2.0 + h))
    }),
    ("blind hole", BooleanOp::Subtract, |x, y| {
        [4.0, 8.0].map(|h| make_cylinder([x, y, 8.0], 0.4, h + 1.0).unwrap())
    }),
    ("square pocket", BooleanOp::Subtract, |x, y| {
        [4.0, 8.0].map(|h| square(x, y, 8.0, h + 1.0))
    }),
    ("countersink", BooleanOp::Subtract, |x, y| {
        [1.0, 5.0].map(|h| {
            joined(
                make_cone([x, y, TOP - 0.3], 0.1, 0.4, 0.3).unwrap(),
                make_cylinder([x, y, TOP], 0.4, h).unwrap(),
                BooleanOp::Union,
            )
        })
    }),
    ("through hole", BooleanOp::Subtract, |x, y| {
        [13.0, 17.0].map(|h| make_cylinder([x, y, -1.0], 0.4, h + 1.0).unwrap())
    }),
];

/// A post 0.8 square and `h` tall from `z`, its middle at `(x, y)`.
fn square(x: f64, y: f64, z: f64, h: f64) -> Body {
    make_box([x - 0.4, y - 0.4, z], [0.8, 0.8, h]).unwrap()
}

fn same_volume(what: &str, got: &Body, want: &Body) {
    let (got, want) = (got.volume(1e-10).unwrap(), want.volume(1e-10).unwrap());
    assert!((got - want).abs() < 1e-4, "{what}: {got} against {want}");
}

/// A straight wall on the plate, its foot along y 10 rounded, moved toward a feature 2.45 in
/// front of it.
#[test]
fn a_wall_moved_over_a_feature_keeps_it() {
    let wall = |y: f64| {
        let b = joined(
            make_box([0.0; 3], [20.0, 30.0, TOP]).unwrap(),
            make_box([0.0, 0.0, TOP], [20.0, y, 9.0]).unwrap(),
            BooleanOp::Union,
        );
        rounded(b, [1.0, y, TOP])
    };
    for (what, op, tools) in FEATURES {
        for d in [1.0, 1.5] {
            let [before, after] = tools(10.0, 12.45);
            let got = moved(joined(wall(10.0), before, op), [1.0, 10.0, 18.0], d)
                .unwrap_or_else(|e| panic!("{what} at {d}: {e}"));
            same_volume(what, &got, &joined(wall(10.0 + d), after, op));
        }
    }
}

/// A round boss on the plate, its foot rounded, grown toward a feature 2.45 from it: the same
/// for a round that goes the whole way about.
#[test]
fn a_round_boss_grown_over_a_feature_keeps_it() {
    let boss = |r: f64| {
        let b = joined(
            make_box([-20.0, -20.0, 0.0], [40.0, 40.0, TOP]).unwrap(),
            make_cylinder([0.0, 0.0, 10.0], r, 12.0).unwrap(),
            BooleanOp::Union,
        );
        rounded(b, [-r, 0.0, TOP])
    };
    let mut failed = Vec::new();
    // on the seam of the boss and its round (along x), beside it, and well clear of it
    for (x, y) in [(7.45, 0.0), (7.446, 0.25), (0.0, 7.45)] {
        for (what, op, tools) in FEATURES {
            let what = format!("{what} at {x}, {y}");
            let [before, after] = tools(x, y);
            match moved(joined(boss(5.0), before, op), [-5.0, 0.0, 18.0], 1.0) {
                Ok(got) => same_volume(&what, &got, &joined(boss(6.0), after, op)),
                Err(e) => failed.push(format!("{what}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The integral of `height(t)` over a circle of radius `r` whose middle is `off` from a wall, `t`
/// the distance from the wall: over the circle's chord there, summed over its half angle.
#[allow(clippy::disallowed_methods)] // the volumes by hand, not the kernel's
fn over_circle(off: f64, r: f64, height: impl Fn(f64) -> f64) -> f64 {
    let n = 20_000;
    let step = std::f64::consts::PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let (sin, cos) = det::sin_cos(a);
            2.0 * r * r * sin * sin * height(off - r * cos) * step
        })
        .sum()
}

/// How long the walls of [`walled_boss`] are, and where they stand before they move.
const LENGTH: f64 = 24.6;
const WALL: f64 = 10.0;

/// A hole beside a boss's middle: how far along the wall, its radius, and its floor's height over
/// the plate.
type Hole = [f64; 3];

/// The plate with a wall 7 high up to `wall`, and a boss of radius `r` and height `high`, its middle
/// at `y`, with `holes` in its top.
fn walled_boss(wall: f64, y: f64, (r, high): (f64, f64), holes: &[Hole]) -> Body {
    let plate = joined(
        make_box([0.0; 3], [LENGTH, 30.0, TOP]).unwrap(),
        make_box([0.0, 0.0, TOP], [LENGTH, wall, 7.0]).unwrap(),
        BooleanOp::Union,
    );
    let boss = make_cylinder([6.346, y, TOP - 1.0], r, 1.0 + high).unwrap();
    let mut b = joined(plate, boss, BooleanOp::Union);
    for &[aside, radius, floor] in holes {
        let drill = make_cylinder([6.346 + aside, y, TOP + floor], radius, 30.0).unwrap();
        b = joined(b, drill, BooleanOp::Subtract);
    }
    b
}

/// The foot of the wall of [`walled_boss`] at `wall` rounded `r`.
fn round_foot(b: &Body, wall: f64, r: f64) -> Result<(), Error> {
    let foot = solidcore_ops::pick::edges(b, &[[1.0, wall, TOP]], 1e-6)
        .unwrap()
        .unwrap()[0];
    blend(b, Blend::Round, &[foot], &[r], &[], Corners::Filled).map(|_| ())
}

/// A wall moved until its foot's round covers a low boss with a hole in its top: the hole goes on
/// up through the round (solidcraft#40857). The round used to fill it with no message, since the
/// boss itself is still there inside it. The part of the issue, whose hole ends in the boss; one
/// whose hole ends in the floor; one whose boss stands partly out of the round; and two holes in
/// one boss. By hand: the plate, the moved wall and its round, what of the boss stands clear of the
/// round, less each hole up to the higher of the two.
#[test]
fn a_wall_moved_over_a_low_boss_keeps_the_holes_in_it_open() {
    // the round, how far the wall moves, the boss's middle from the wall it had, its radius and
    // height, and each hole's place beside the boss's middle, radius and floor
    let cases: [(&str, [f64; 5], &[Hole]); 5] = [
        (
            "the issue's part",
            [3.358, 3.402, 4.869_412, 1.054_41, 0.099],
            &[[0.0, 0.577_82, 0.036_036]],
        ),
        (
            "a boss 0.4 high well inside a round of 6",
            [6.0, 5.0, 7.7, 1.0, 0.4],
            &[[0.0, 0.5, 0.2]],
        ),
        (
            "a hole that ends in the floor",
            [2.0, 1.5, 2.45, 0.4, 0.08],
            &[[0.0, 0.2, -1.0]],
        ),
        (
            "a boss partly out of the round, its hole clear of it",
            [2.0, 1.2, 2.45, 0.4, 0.2],
            &[[0.0, 0.1, 0.05]],
        ),
        (
            "two holes",
            [3.0, 3.0, 4.2, 0.7, 0.1],
            &[[0.35, 0.2, 0.03], [-0.35, 0.15, 0.05]],
        ),
    ];
    for (what, [r, d, from_wall, boss, high], holes) in cases {
        let b = walled_boss(WALL, WALL + from_wall, (boss, high), holes);
        round_foot(&b, WALL, r).unwrap();
        let got = moved(b, [1.0, WALL, 18.5], d)
            .unwrap_or_else(|e| panic!("{what}: {e}"))
            .volume(1e-10)
            .unwrap();
        let round = |t: f64| {
            if t < r {
                r - det::sqrt(r * r - (r - t) * (r - t))
            } else {
                0.0
            }
        };
        let off = from_wall - d;
        let bare = LENGTH * (30.0 * TOP + 7.0 * (WALL + d))
            + (1.0 - std::f64::consts::FRAC_PI_4) * r * r * LENGTH;
        let clear = over_circle(off, boss, |t| (high - round(t)).max(0.0));
        let bored: f64 = holes
            .iter()
            .map(|&[_, radius, floor]| over_circle(off, radius, |t| round(t).max(high) - floor))
            .sum();
        let want = bare + clear - bored;
        assert!((got - want).abs() < 1e-5, "{what}: {got} against {want}");
    }
}

/// A round that reaches only a sliver of the hole's mouth, 0.013 of its radius of 0.679, but is still
/// 0.119 higher than the hole's floor there. It used to run on down into the hole, with no message.
/// Trimming it there isn't built yet, so the move and the fillet both refuse, naming the hole.
#[test]
fn a_round_that_grazes_a_hole_in_a_low_boss_does_not_run_down_into_it() {
    let (r, d, off) = (3.6426, 3.5692, 3.1295);
    let boss = (0.9522, 0.196_14);
    let holes = [[0.0, 0.6791, 0.077_39]];
    let b = walled_boss(WALL, WALL + d + off, boss, &holes);
    round_foot(&b, WALL, r).unwrap();
    let e = moved(b, [1.0, WALL, 18.0], d).unwrap_err().to_string();
    assert!(e.contains("would remove the hole at"), "the move: {e}");
    let b = walled_boss(WALL + d, WALL + d + off, boss, &holes);
    let e = round_foot(&b, WALL + d, r).unwrap_err().to_string();
    assert!(e.contains("would remove the hole"), "the fillet: {e}");
}

/// A block 45 by 30 whose top, at `top`, falls off at 45 degrees below x = `line`, with holes
/// through it: each `[x, y, radius, chamfer]`, the chamfer on its rim in the slope (0: none).
fn sloped_block(line: f64, top: f64, holes: &[[f64; 4]]) -> Body {
    let mut b = make_box([0.0; 3], [45.0, 30.0, top]).unwrap();
    let chamfered = |b: Body, at: [f64; 3], size: f64| {
        let edge = solidcore_ops::pick::edges(&b, &[at], 1e-3)
            .unwrap()
            .unwrap()[0];
        blend(&b, Blend::Chamfer, &[edge], &[size], &[], Corners::Filled).unwrap();
        b
    };
    b = chamfered(b, [0.0, 15.0, top], line);
    for &[x, y, r, _] in holes {
        let tool = make_cylinder([x, y, -1.0], r, top + 2.0).unwrap();
        b = joined(b, tool, BooleanOp::Subtract);
    }
    for &[x, y, r, size] in holes {
        if size > 0.0 {
            b = chamfered(b, [x - r, y, x - r + top - line], size);
        }
    }
    b
}

/// The top moved up beside a hole that opens in it and in the slope, its rim in the slope
/// chamfered: the slope grows up past the hole, and the chamfer with it, at the size it has. The
/// chamfer's surface was carried on in straight lines instead: the chamfer came out a little off,
/// and once the slope's upper edge passed the hole's widest place the move was refused. So were many
/// moves down, which trim the chamfer.
#[test]
fn a_top_moved_beside_a_chamfered_slanted_rim_takes_the_chamfer_along() {
    // (name, where the slope starts, holes, moves)
    type Case<'a> = (&'a str, f64, &'a [[f64; 4]], &'a [f64]);
    let hole = [12.0, 14.0, 3.3, 1.3];
    let small = [12.0, 24.0, 2.6, 0.6];
    let plain = [35.0, 15.0, 4.0, 0.0];
    // (up: the slope's upper edge short of the holes' widest places, and past them)
    let up: &[f64] = &[0.4, 1.0, 3.0, 3.5];
    // (down: that edge still past the hole's widest place, then short of it)
    let down: &[f64] = &[-0.5, -1.5, -2.5];
    let cases: [Case; 4] = [
        ("one hole", 10.0, &[hole], up),
        ("two sizes", 10.0, &[hole, small], up),
        ("a plain hole in the top", 10.0, &[hole, plain], up),
        ("mostly in the slope", 12.6, &[[11.75, 9.3, 3.0, 0.5]], down),
    ];
    let mut failed = Vec::new();
    for (what, line, holes, moves) in cases {
        for &d in moves {
            let what = format!("{what}, by {d}");
            // (a chamfer that is only trimmed keeps its fitted net)
            let near = if d > 0.0 { 1e-6 } else { 2e-5 };
            match moved(sloped_block(line, 15.0, holes), [43.0, 28.0, 15.0], d) {
                Ok(got) => {
                    let want = sloped_block(line + d, 15.0 + d, holes);
                    let [got, want] = [got, want].map(|b| b.volume(1e-10).unwrap());
                    let off = (got - want).abs();
                    if off.is_nan() || off > near {
                        failed.push(format!("{what}: {got} against {want}"));
                    }
                }
                Err(e) => failed.push(format!("{what}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// How deep the plates below are.
const DEEP: f64 = 10.0;

/// A plate 40 x 40 with its corner at (40, 0) rounded 10, its side at x 40 moved `d`.
fn plate(d: f64) -> Body {
    let b = make_box([0.0; 3], [40.0 + d, 40.0, DEEP]).unwrap();
    corner_rounded(b, [40.0 + d, 0.0, DEEP / 2.0], 10.0)
}

/// An angle plate with arms 20 wide and 40 long, its inside corner rounded 6, its side at y 20
/// moved `d`.
fn angle_plate(d: f64) -> Body {
    let arm = make_box([0.0; 3], [40.0, 20.0 + d, DEEP]).unwrap();
    let other = make_box([0.0; 3], [20.0, 40.0, DEEP]).unwrap();
    let b = joined(arm, other, BooleanOp::Union);
    corner_rounded(b, [20.0, 20.0 + d, DEEP / 2.0], 6.0)
}

fn corner_rounded(b: Body, at: [f64; 3], r: f64) -> Body {
    let edge = solidcore_ops::pick::edges(&b, &[at], 1e-6)
        .unwrap()
        .unwrap()[0];
    blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled).unwrap();
    b
}

/// `b` with holes drilled through it, each at `(x, y)` with its radius.
fn drilled(b: Body, holes: &[[f64; 3]]) -> Body {
    holes.iter().fold(b, |b, &[x, y, r]| {
        let drill = make_cylinder([x, y, -1.0], r, DEEP + 2.0).unwrap();
        joined(b, drill, BooleanOp::Subtract)
    })
}

/// A side moved with the round on its corner cut in two, or cut off the side, by a hole: the round
/// goes with the side, and the hole stays (tangency-labs/solidcraft#41611).
#[test]
fn a_corner_round_that_a_hole_opens_follows_its_side() {
    let cases: [(&[[f64; 3]], &[f64]); 5] = [
        // open to both sides of the round
        (&[[36.0, 4.0, 3.0]], &[2.0, -1.0]),
        // moved until the hole is closed again
        (&[[36.0, 4.0, 3.0]], &[5.0]),
        // the line where the round meets the moved side is gone
        (&[[38.0, 8.0, 4.0]], &[2.0, -0.5]),
        // the line where it meets the other side is gone
        (&[[32.0, 2.0, 4.0]], &[2.0, -1.0]),
        // the corner opened by two holes
        (&[[33.5, 2.0, 1.2], [38.0, 6.5, 1.2]], &[1.0]),
    ];
    for (holes, moves) in cases {
        for &d in moves {
            let b = moved(drilled(plate(0.0), holes), [40.0, 34.0, 5.0], d).unwrap();
            let want = drilled(plate(d), holes);
            same_volume(&format!("{holes:?} moved {d}"), &b, &want);
        }
    }
}

/// The same in an inside corner.
#[test]
fn an_inside_corner_round_that_a_hole_opens_follows_its_side() {
    for hole in [
        [23.0, 23.0, 2.0],
        [22.0, 24.0, 3.0],
        [20.5, 20.5, 4.0],
        [25.0, 18.5, 2.0],
    ] {
        for d in [2.0, -2.0] {
            let b = moved(drilled(angle_plate(0.0), &[hole]), [36.0, 20.0, 5.0], d).unwrap();
            let want = drilled(angle_plate(d), &[hole]);
            same_volume(&format!("{hole:?} moved {d}"), &b, &want);
        }
    }
}

/// Where such a hole cannot be filled and drilled again, the move is refused and the part stays as
/// it was: the round is never left behind.
#[test]
fn a_round_that_cannot_follow_past_its_hole_refuses_the_move() {
    let rounded_top = || {
        let b = plate(0.0);
        let at = [40.0, 34.0, DEEP];
        corner_rounded(b, at, 2.0)
    };
    let hole = [36.0, 4.0, 3.0];
    let b = drilled(rounded_top(), &[hole]);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [40.0, 34.0, 5.0], 1e-3).unwrap().unwrap();
    let before = b.volume(1e-10).unwrap();
    let refused = offset_faces(&b, &order, &[f], 2.0).unwrap_err().to_string();
    assert!(
        refused.contains("a hole cuts through the round"),
        "{refused}"
    );
    assert!((b.volume(1e-10).unwrap() - before).abs() < 1e-9);
}

/// A round picked together with its sides moves as one of them: a hole that opens it is no reason to
/// refuse the move, as the round is not left behind.
#[test]
fn a_round_that_a_hole_opens_moves_when_it_is_picked_with_its_sides() {
    let hole = [36.0, 4.0, 3.0];
    // the two sides, and what the hole leaves of the round at either end of it
    let picks = [
        [40.0, 34.0, 5.0],
        [6.0, 0.0, 5.0],
        [39.903, 8.608, 5.0],
        [31.392, 0.097, 5.0],
    ];
    for d in [1.0, -1.0] {
        let got = moved_together(drilled(plate(0.0), &[hole]), &picks, d).unwrap();
        let grown = make_box([0.0, -d, 0.0], [40.0 + d, 40.0 + d, DEEP]).unwrap();
        let grown = corner_rounded(grown, [40.0 + d, -d, DEEP / 2.0], 10.0 + d);
        same_volume(&format!("moved {d}"), &got, &drilled(grown, &[hole]));
    }
}
