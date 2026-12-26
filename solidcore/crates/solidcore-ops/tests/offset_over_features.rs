//! A face moved until the fillet that follows it rolls over a pin or a hole on the face beside
//! it: the fillet is put back round the pin or hole, which stays. Each result is compared with
//! the same shape made the other way round: moved first, filleted, and the pin joined or the
//! hole cut last.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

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
