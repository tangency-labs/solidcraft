//! A face moved until the fillet that follows it rolls over a pin or a hole on the face beside
//! it: the fillet is put back round the pin or hole, which stays. Each result is compared with
//! the same shape made the other way round: moved first, filleted, and the pin joined or the
//! hole cut last.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
)]

use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::datum::{face_analytic, Analytic};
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
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, at, 1e-3).unwrap().expect("a face there");
    offset_faces(&b, &order, &[f], d)?;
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

/// `b` turned by `degrees` about the line along z through `at`.
fn turned(b: Body, at: [f64; 2], degrees: f64) -> Body {
    let (s, c) = solidcore::math::det::sin_cos(degrees.to_radians());
    let [x, y] = at;
    b.transform(&[
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x - c * x + s * y, y - s * x - c * y, 0.0, 1.0],
    ])
    .unwrap();
    b
}

/// A block 44.76 x `width` x 19.122, its corner at x 44.76 rounded 3.722 by joining a cylinder whose
/// seam lies at `seam` degrees, and a hole of radius 0.998 drilled along `bore` degrees through
/// (41.038, 37.4): the round's axis while the block is 41.122 wide (#38221).
fn drilled_corner(width: f64, seam: f64, bore: f64) -> Body {
    let (r, high) = (3.722, 19.122);
    let axis = [44.76 - r, width - r];
    let block = joined(
        make_box([0.0; 3], [44.76, width, high]).unwrap(),
        make_box([axis[0], axis[1], -1.0], [r + 1.0, r + 1.0, high + 2.0]).unwrap(),
        BooleanOp::Subtract,
    );
    let round = make_cylinder([axis[0], axis[1], 0.0], r, high).unwrap();
    let block = joined(block, turned(round, axis, seam), BooleanOp::Union);
    // a cylinder along z stood on its side along x, then turned to the hole's direction
    let drill = make_cylinder([0.0, 0.0, -300.0], 0.998, 600.0).unwrap();
    drill
        .transform(&[
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [41.038, 37.4, 11.866, 1.0],
        ])
        .unwrap();
    let drill = turned(drill, [41.038, 37.4], bore);
    joined(block, drill, BooleanOp::Subtract)
}

/// `b` has a wall of radius 0.998, and every one is about the line of [`drilled_corner`]'s hole:
/// through (41.038, 37.4, 11.866), along `bore` degrees in a plane of constant z.
fn hole_where_drilled(what: &str, b: &Body, bore: f64) {
    let (sin, cos) = solidcore::math::det::sin_cos(bore.to_radians());
    let record = b.to_record().unwrap().0;
    let mut walls = 0;
    for f in 0..record.faces.len() {
        let Ok(Analytic::Cylinder {
            origin: [x, y, z],
            axis: [u, v, w],
            radius,
        }) = face_analytic(&record, f)
        else {
            continue;
        };
        if (radius - 0.998).abs() > 1e-6 {
            continue;
        }
        walls += 1;
        let aside = (y - 37.4) * cos - (x - 41.038) * sin;
        assert!(
            aside.abs() < 1e-6 && (z - 11.866).abs() < 1e-6,
            "{what}: the hole's axis passes {aside} beside its line, at z {z}"
        );
        assert!(
            (u * sin - v * cos).abs() < 1e-9 && w.abs() < 1e-9,
            "{what}: the hole runs along {u}, {v}, {w}"
        );
    }
    assert!(walls > 0, "{what}: no hole of radius 0.998");
}

/// #38221: a corner rounded by joining a whole cylinder is two faces, split at the cylinder's seam,
/// and a hole through the round cuts that seam in two. The round follows the side moved, as when the
/// block is drawn at its new width. At 32.6 degrees and 41.122 moved in by 0.345 it stayed behind,
/// and left 34697.811 for 34680.825. With the round off, that hole opens on the end x 44.76 up to
/// y 37.4 + 3.722 tan 32.6266 + 0.998 / cos 32.6266 = 40.968, past the side's new place 40.777, so
/// the move is made with it filled. At 20 degrees it reaches 39.817 only, and stays open. Either way
/// the hole keeps its radius and stays on the line it was drilled along.
#[test]
fn a_round_split_at_its_seam_by_a_hole_follows_its_side() {
    let mut failed = Vec::new();
    for bore in [20.0, 32.626_6, 45.0] {
        for d in [-0.345, 0.5] {
            let what = format!("hole at {bore}, moved {d}");
            let want = drilled_corner(41.122 + d, bore + 3.0, bore);
            match moved(
                drilled_corner(41.122, bore + 3.0, bore),
                [4.0, 41.122, 17.8],
                d,
            ) {
                Ok(got) => {
                    hole_where_drilled(&what, &got, bore);
                    let (got, want) = (got.volume(1e-10).unwrap(), want.volume(1e-10).unwrap());
                    if (got - want).abs() >= 1e-4 {
                        failed.push(format!("{what}: {got} against {want}"));
                    }
                }
                Err(e) => failed.push(format!("{what}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
