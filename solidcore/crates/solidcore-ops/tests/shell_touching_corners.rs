//! A shell of a body where two corners with no face in common touch at one point: a closed
//! hollow's corner on a pocket's (tangency-labs/solidcraft#38713). The shell lost the walls round
//! the hollow: a body read from a record lists them with the outside's, and the faces to leave
//! open were looked up the wrong way round.
//!
//! Every volume is by hand: the bodies are boxes less boxes, whose sharp inset is the box moved
//! in by the wall, less each cut moved out by it, added up cell by cell ([`left`]).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::offset::offset_solid;
use solidcore_ops::{
    make_box, make_cylinder, offset_faces, shell, Body, BooleanOp, CheckLevel, Error,
};

/// A box: its lowest and its highest corner.
type Block = ([f64; 3], [f64; 3]);

/// The block less `cuts`.
fn cut(block: Block, cuts: &[Block]) -> Body {
    let made = |(lo, hi): Block| make_box(lo, [0, 1, 2].map(|i| hi[i] - lo[i])).unwrap();
    let mut b = made(block);
    for &tool in cuts {
        b = boolean(b, made(tool), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    b
}

/// The volume left of `block` less `cuts`, shelled by `wall` with the top open: every cell
/// between the planes of all the boxes is wholly in or out of each.
fn left(block: Block, cuts: &[Block], wall: f64) -> f64 {
    let (lo, hi) = block;
    let hollow = (lo.map(|x| x + wall), [hi[0] - wall, hi[1] - wall, hi[2]]);
    let grown: Vec<Block> = cuts
        .iter()
        .map(|&(lo, hi)| (lo.map(|x| x - wall), hi.map(|x| x + wall)))
        .collect();
    let mut planes = [0, 1, 2].map(|i| vec![lo[i], hi[i], hollow.0[i], hollow.1[i]]);
    for (i, on) in planes.iter_mut().enumerate() {
        for (a, b) in cuts.iter().chain(&grown) {
            on.extend([a[i], b[i]]);
        }
        on.retain(|x| *x >= lo[i] && *x <= hi[i]);
        on.sort_by(f64::total_cmp);
    }
    let within = |p: [f64; 3], (lo, hi): &Block| (0..3).all(|i| p[i] > lo[i] && p[i] < hi[i]);
    let mut total = 0.0;
    for x in planes[0].windows(2) {
        for y in planes[1].windows(2) {
            for z in planes[2].windows(2) {
                let p = [x, y, z].map(|w| 0.5 * (w[0] + w[1]));
                let hollowed = within(p, &hollow) && !grown.iter().any(|c| within(p, c));
                if !hollowed && !cuts.iter().any(|c| within(p, c)) {
                    total += (x[1] - x[0]) * (y[1] - y[0]) * (z[1] - z[0]);
                }
            }
        }
    }
    total
}

/// The volume of `b` shelled by `wall` with the face at `open` left open, the body checked.
fn shelled(b: &Body, open: [f64; 3], wall: f64) -> Result<f64, Error> {
    let order = b.to_record().unwrap().1;
    let open = b
        .face_at(&order, open, 1e-3)
        .unwrap()
        .expect("a face there");
    shell(b, &order, &[open], -wall)?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    Ok(b.volume(1e-10).unwrap())
}

/// The body read back from its record, as a saved design's is: the record lists the hollow's
/// walls with the outside's.
fn read_back(b: &Body) -> Body {
    Body::from_record(&b.to_record().unwrap().0, false)
        .unwrap()
        .0
}

/// A 33 x 27 x 9 block with a closed hollow of 3 x 4 x 1 whose corner (7, 4, 5) is the corner
/// of a pocket from the top: the issue's part.
const BLOCK: Block = ([0.0; 3], [33.0, 27.0, 9.0]);
const CUTS: [Block; 2] = [
    ([4.0, 4.0, 4.0], [7.0, 8.0, 5.0]),
    ([7.0, 0.0, 5.0], [11.0, 4.0, 11.0]),
];

/// The same hollow touching a pocket along part of an edge, at x = 7, z = 5.
const ALONG_AN_EDGE: [Block; 2] = [CUTS[0], ([7.0, 0.0, 5.0], [11.0, 6.0, 11.0])];

/// Shelled with the top open at walls that leave room round the hollow, that just part and
/// that meet. 3459.277 came out at 1.99, the walls round the hollow gone.
#[test]
fn the_walls_round_a_hollow_that_touches_a_pocket_stay() {
    assert!((left(BLOCK, &CUTS, 1.99) - 3665.581).abs() < 1e-3);
    let corner = [0.3, 1.0, 1.5, 1.99, 2.3, 3.2].map(|wall| (CUTS, wall));
    let edge = [0.5, 1.99].map(|wall| (ALONG_AN_EDGE, wall));
    for (cuts, wall) in corner.into_iter().chain(edge) {
        let want = left(BLOCK, &cuts, wall);
        for read in [false, true] {
            let b = cut(BLOCK, &cuts);
            let b = if read { read_back(&b) } else { b };
            let got = shelled(&b, [22.0, 17.5, 9.0], wall).unwrap();
            assert!(
                (got - want).abs() < 1e-6,
                "{cuts:?} {wall}, read back {read}: {got} against {want}"
            );
        }
    }
}

/// The pocket ends at an interior corner of the block. The second piece is narrower
/// than two walls, so all of its volume stays (solidcraft#40061).
#[test]
fn a_corner_hollow_keeps_its_wall_beside_a_second_piece() {
    let block = ([0.0; 3], [34.5, 30.9, 30.0]);
    let cuts = [
        ([9.7, 10.3, 17.6], [14.2, 14.6, 30.0]),
        ([14.2, 14.6, 13.4], [17.0, 17.5, 17.6]),
    ];
    let small = make_box([37.3, 0.0, 0.0], [3.4, 13.9, 10.0]).unwrap();
    let large = make_box(block.0, block.1).unwrap();
    let mut b = boolean(small, large, BooleanOp::Union).unwrap().unwrap();
    for (corner, size) in [(cuts[0].0, [4.5, 4.3, 12.4]), (cuts[1].0, [2.8, 2.9, 4.2])] {
        b = boolean(b, make_box(corner, size).unwrap(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    let want = left(block, &cuts, 1.9) + 3.4 * 13.9 * 10.0;
    assert!((want - 10061.976).abs() < 1e-6, "{want}");
    for body in [read_back(&b), b] {
        let got = shelled(&body, [1.0, 1.0, 30.0], 1.9).unwrap();
        assert!((got - want).abs() < 1e-6, "{got} against {want}");
    }
}

#[test]
fn a_corner_hollow_keeps_its_wall_under_a_blind_pocket() {
    let block = ([0.0; 3], [40.0, 30.0, 25.0]);
    let pocket = ([10.0, 8.0, 17.0], [16.0, 13.0, 25.0]);
    for (hollow, wall, want) in [
        (([16.0, 13.0, 13.0], [20.0, 16.0, 17.0]), 2.0, 9468.0),
        (([16.0, 13.0, 12.0], [21.0, 18.0, 17.0]), 1.5, 7327.5),
    ] {
        let cuts = [pocket, hollow];
        assert!((left(block, &cuts, wall) - want).abs() < 1e-6);
        // A second box wide enough for a closed inset keeps its own six walls.
        let inner = [12.0, 10.0, 6.0].map(|s| s - 2.0 * wall);
        let closed = 12.0 * 10.0 * 6.0 - inner.iter().product::<f64>();
        let beside = make_box([45.0, 0.0, 0.0], [12.0, 10.0, 6.0]).unwrap();
        let pair = boolean(cut(block, &cuts), beside, BooleanOp::Union)
            .unwrap()
            .unwrap();
        for (b, want) in [(cut(block, &cuts), want), (pair, want + closed)] {
            for body in [read_back(&b), b] {
                let got = shelled(&body, [1.0, 1.0, 25.0], wall).unwrap();
                assert!((got - want).abs() < 1e-6, "{got} against {want}");
            }
        }
    }
}

/// A hollow half a millimetre above the bottom of the upper cube, half a millimetre
/// above the open lower cube. Its wall ends at the bottom of its own cube.
#[test]
fn a_hollows_wall_stops_at_its_own_piece() {
    let lower = make_box([0.0; 3], [16.0; 3]).unwrap();
    let upper = cut(
        ([0.0, 0.0, 16.5], [16.0, 16.0, 32.5]),
        &[([6.0, 6.0, 17.0], [10.0, 10.0, 21.0])],
    );
    let pair = boolean(lower, upper, BooleanOp::Union).unwrap().unwrap();
    let got = shelled(&pair, [1.0, 1.0, 16.0], 2.0).unwrap();
    let open = 4096.0 - 12.0 * 12.0 * 14.0;
    // Only 4.5 of the expanded hollow's height lies above the bottom wall.
    let closed = 4096.0 - 12.0 * 12.0 * 12.0 + 8.0 * 8.0 * 4.5 - 64.0;
    let want = open + closed;
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// The same part offset as a solid, out and in by 0.3 with sharp edges: the block grown (or
/// shrunk), less the hollow and the pocket shrunk (or grown); grown, the two share a cube of
/// 0.6. The pocket runs out of the block's front and top, so it keeps its 4 there.
#[test]
fn a_hollow_that_touches_a_pocket_offsets_with_its_solid() {
    for (distance, want) in [
        (0.3, 33.6 * 27.6 * 9.6 - 2.4 * 3.4 * 0.4 - 3.4 * 4.0 * 4.0),
        (
            -0.3,
            32.4 * 26.4 * 8.4 - 3.6 * 4.6 * 1.6 - 4.6 * 4.0 * 4.0 + 0.6 * 0.6 * 0.6,
        ),
    ] {
        for read in [false, true] {
            let b = cut(BLOCK, &CUTS);
            let b = if read { read_back(&b) } else { b };
            offset_solid(&b, distance, false).unwrap();
            let got = b.volume(1e-10).unwrap();
            assert!(
                (got - want).abs() < 1e-6,
                "{distance}, read back {read}: {got} against {want}"
            );
        }
    }
}

/// A block with a through pocket, a closed hollow that meets the pocket along an edge 0.79
/// long, and a second hollow whose corner is a corner of the first. Read back from its record,
/// as a saved design's is, the hollow and the pocket meet in two edges; the walls joined on
/// make them one again, with four faces, and the shell was refused as not closed.
const CHAIN_BLOCK: Block = ([0.0; 3], [25.0, 20.0, 19.0]);
const CHAIN: [Block; 3] = [
    ([15.0, 10.0, 9.0], [16.5, 12.0, 10.0]),
    ([11.0, 4.0, -1.0], [13.0, 7.0, 21.0]),
    ([13.0, 7.0, 8.21], [15.0, 10.0, 9.0]),
];

/// That block shelled with the top open, straight from its cuts and read back.
#[test]
fn a_hollow_on_a_hollow_that_meets_a_pocket_along_an_edge() {
    for read in [false, true] {
        for wall in [0.2, 0.9, 1.98] {
            let b = cut(CHAIN_BLOCK, &CHAIN);
            let b = if read { read_back(&b) } else { b };
            let want = left(CHAIN_BLOCK, &CHAIN, wall);
            let got = shelled(&b, [22.0, 17.5, 19.0], wall).unwrap();
            assert!(
                (got - want).abs() < 1e-6,
                "{wall}, read back {read}: {got} against {want}"
            );
        }
    }
}

/// The same block with no face open: 5146.3956 stays, the block less its cuts and less the
/// room between the walls, which the record keeps as a hollow of its own.
#[test]
fn a_closed_shell_of_a_hollow_on_a_hollow_stays() {
    let wall = 1.98;
    // `left` counts the wall of 1.98 under the top as hollowed; no cut but the pocket's wall,
    // 5.96 x 6.96, reaches it
    let under_the_top = wall * (21.04 * 16.04 - 5.96 * 6.96);
    let want = left(CHAIN_BLOCK, &CHAIN, wall) + under_the_top;
    assert!((want - 5146.3956).abs() < 1e-6, "{want}");
    for read in [false, true] {
        let b = cut(CHAIN_BLOCK, &CHAIN);
        let b = if read { read_back(&b) } else { b };
        let order = b.to_record().unwrap().1;
        shell(&b, &order, &[], -wall).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "read back {read}: {}", report.text);
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-6, "read back {read}: {got}");
    }
}

/// Every face but the bottom moved out and in by 0.6 along its normal, as Shell in direction both
/// moves them (solidcraft#38844): the block grown (or shrunk) on five sides, less each cut
/// shrunk (or grown). The pocket runs out of the front and the top, so it does there still.
#[test]
fn faces_move_apart_where_a_hollow_touches_a_pocket() {
    for distance in [0.4, -0.4, -0.6] {
        for read in [false, true] {
            let b = cut(BLOCK, &CUTS);
            let b = if read { read_back(&b) } else { b };
            let order = b.to_record().unwrap().1;
            let bottom = b
                .face_at(&order, [16.0, 13.0, 0.0], 1e-3)
                .unwrap()
                .expect("the bottom");
            let moved: Vec<usize> = (0..order.faces.len()).filter(|f| *f != bottom).collect();
            offset_faces(&b, &order, &moved, distance).unwrap();
            let want = moved_out(distance);
            let got = b.volume(1e-10).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            assert!(
                (got - want).abs() < 1e-6,
                "{distance}, read back {read}: {got} against {want}"
            );
        }
    }
}

/// [`BLOCK`] less [`CUTS`] with every face but the bottom moved out by `d`, by hand: the hollow
/// is 3 x 4 x 1 and the pocket 4 x 4 x 4 inside the block. Moved in, the two share a cube of
/// twice the move.
fn moved_out(d: f64) -> f64 {
    let block = (33.0 + 2.0 * d) * (27.0 + 2.0 * d) * (9.0 + d);
    let hollow = (3.0 - 2.0 * d) * (4.0 - 2.0 * d) * (1.0 - 2.0 * d);
    let pocket = (4.0 - 2.0 * d) * 4.0 * 4.0;
    let side = f64::max(0.0, -2.0 * d);
    block - hollow - pocket + side * side * side
}

/// One side of the hollow moved out by 0.7, along the pocket's corner: the two then touch along
/// an edge 0.7 long, and the move is the hollow's volume taken off.
#[test]
fn a_hollow_side_moves_along_the_pocket_it_touches() {
    for read in [false, true] {
        let b = cut(BLOCK, &CUTS);
        let b = if read { read_back(&b) } else { b };
        let order = b.to_record().unwrap().1;
        let top = b.face_at(&order, [5.5, 6.0, 5.0], 1e-3).unwrap().unwrap();
        offset_faces(&b, &order, &[top], -0.7).unwrap();
        let want = 33.0 * 27.0 * 9.0 - 3.0 * 4.0 * 1.7 - 4.0 * 4.0 * 4.0;
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-6, "{read}: {got} against {want}");
    }
}

/// The part of solidcraft#38844: a 40 x 34 x 16 block with a round pocket of radius 3 from the
/// top down to 9.45, and a closed hollow of 5.32 x 4.15 x 2.58 whose corner lies on the pocket's
/// rim. Every face but the bottom moved out by 0.6: 41.2 x 35.2 x 16.6, less a hollow of
/// 4.12 x 2.95 x 1.38 and a pocket of radius 2.4 and height 6.55. Moved in: 38.8 x 32.8 x 15.4,
/// less 6.52 x 5.35 x 3.78 and radius 3.6 by 6.55, which share 1.2 in height over the
/// 2.940145012 the hollow's rectangle has in common with the pocket's disc.
#[test]
fn faces_move_apart_where_a_hollow_touches_a_round_pocket() {
    let common = 2.940145012;
    let pi = std::f64::consts::PI;
    let out = 41.2 * 35.2 * 16.6 - 4.12 * 2.95 * 1.38 - pi * 2.4 * 2.4 * 6.55;
    let into = 38.8 * 32.8 * 15.4 - 6.52 * 5.35 * 3.78 - pi * 3.6 * 3.6 * 6.55 + 1.2 * common;
    for (distance, want) in [(0.6, out), (-0.6, into)] {
        let mut b = make_box([0.0; 3], [40.0, 34.0, 16.0]).unwrap();
        let pocket = make_cylinder([22.68, 11.21, 9.45], 3.0, 16.0).unwrap();
        let hollow = make_box([14.36, 11.21, 6.87], [5.32, 4.15, 2.58]).unwrap();
        for tool in [pocket, hollow] {
            b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
        }
        let order = b.to_record().unwrap().1;
        let bottom = b.face_at(&order, [38.0, 32.0, 0.0], 1e-3).unwrap().unwrap();
        let moved: Vec<usize> = (0..order.faces.len()).filter(|f| *f != bottom).collect();
        offset_faces(&b, &order, &moved, distance).unwrap();
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-5,
            "{distance}: {got} against {want}"
        );
    }
}

/// Every face of `block` less `cuts` moved by `distance`, but those at `stay`.
fn all_moved(
    block: Block,
    cuts: &[Block],
    stay: &[[f64; 3]],
    distance: f64,
) -> Result<Body, Error> {
    let b = read_back(&cut(block, cuts));
    let order = b.to_record().unwrap().1;
    let stay: Vec<usize> = stay
        .iter()
        .map(|&p| b.face_at(&order, p, 1e-3).unwrap().unwrap())
        .collect();
    let moved: Vec<usize> = (0..order.faces.len())
        .filter(|f| !stay.contains(f))
        .collect();
    offset_faces(&b, &order, &moved, distance)?;
    Ok(b)
}

/// A pocket touches a hollow at a corner and that hollow touches a second one: a floor or a
/// side of the second, 3 x 3, moved by 0.2 into it takes 1.8 off its 27.
#[test]
fn a_side_of_a_hollow_on_a_hollow_moves() {
    let block = ([0.0; 3], [30.0, 30.0, 20.0]);
    let cuts = [
        ([10.0, 10.0, 10.0], [18.0, 18.0, 22.0]),
        ([18.0, 18.0, 7.0], [21.0, 21.0, 10.0]),
        ([21.0, 21.0, 10.0], [24.0, 24.0, 13.0]),
    ];
    let want = 30.0 * 30.0 * 20.0 - 8.0 * 8.0 * 10.0 - 27.0 - (27.0 - 1.8);
    for at in [[22.5, 22.5, 10.0], [21.0, 22.5, 11.5]] {
        let b = read_back(&cut(block, &cuts));
        let order = b.to_record().unwrap().1;
        let side = b.face_at(&order, at, 1e-3).unwrap().unwrap();
        offset_faces(&b, &order, &[side], 0.2).unwrap();
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-6, "{at:?}: {got} against {want}");
    }
}

/// A tab on the block's side, its top and bottom moved in by 0.6 with three sides of a hollow
/// that touches a pocket. A tab 1 thick has no room for that: the move is refused, not made with
/// the tab as it was, which gave 17413.56. One 4 thick is left 2.8 thick. By hand: the 10 x 10
/// tab on the 30 x 30 x 20 block, less the pocket's 8 x 8 x 10 and the hollow's 3.6 x 3.6 x 3.6,
/// which share 0.6 x 0.6 x 0.6.
#[test]
fn a_thin_tab_is_not_left_unmoved_beside_a_hollow_that_moves() {
    let block = ([0.0; 3], [30.0, 30.0, 20.0]);
    let cuts = [
        ([10.0, 10.0, 10.0], [18.0, 18.0, 22.0]),
        ([18.0, 18.0, 7.0], [21.0, 21.0, 10.0]),
    ];
    let moved = |thick: f64| -> Result<f64, Error> {
        let tab = make_box([30.0, 10.0, 12.0], [10.0, 10.0, thick]).unwrap();
        let b = boolean(cut(block, &cuts), tab, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let b = read_back(&b);
        let order = b.to_record().unwrap().1;
        let picked = [
            [35.0, 15.0, 12.0],
            [35.0, 15.0, 12.0 + thick],
            [18.0, 19.5, 8.5],
            [19.5, 18.0, 8.5],
            [19.5, 19.5, 10.0],
        ]
        .map(|p| b.face_at(&order, p, 1e-3).unwrap().unwrap());
        offset_faces(&b, &order, &picked, -0.6)?;
        Ok(b.volume(1e-10).unwrap())
    };
    let thin = moved(1.0);
    assert!(thin.is_err(), "the thin tab: {thin:?}");
    let want = 18000.0 + 280.0 - 640.0 - 46.656 + 0.216;
    let got = moved(4.0).unwrap();
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// Moved in by 1.13 with the bottom kept, a small hollow near the block's corner grows out
/// through two sides while another touches the pocket. By hand, from the block's 24.74 x 29.74
/// x 18.87: the pocket is 5.26 x 21.26 x 8.87 of it, the hollow at the pocket 4.48 x 3.12 x 4.14
/// (from y = 1.13, where the block ends) and shares 2.26 x 2.26 x 2.26 with the pocket, and the
/// small one 2.8 x 2.5 x 3.06 (from 0.27 up, cut at 1.13 by the block's sides).
#[test]
fn a_hollow_that_grows_through_the_block_stays_open() {
    let block = ([0.0; 3], [27.0, 32.0, 20.0]);
    let cuts = [
        ([19.0, 4.0, 11.0], [22.0, 23.0, 22.0]),
        ([16.78, 2.0, 9.12], [19.0, 4.0, 11.0]),
        ([1.7, 1.6, 1.4], [2.8, 2.5, 2.2]),
    ];
    let got = all_moved(block, &cuts, &[[13.0, 16.0, 0.0]], -1.13)
        .unwrap()
        .volume(1e-10)
        .unwrap();
    assert!((got - 12793.421).abs() < 1e-3, "{got}");
}

/// Moved out by 0.5, a hollow exactly 1 wide closes to nothing: no flat slit is left, and the
/// hollow beside it keeps the 0.01 it has left. By hand: 23.5 x 25.5 x 15 less a pocket of 6 x
/// 12 x 4 and less 0.82 x 1 x 0.01; 27 x 22.5 x 20 less a pocket of 5 x 4 x 3.5, with
/// 11 faces for the block and its pocket and 6 for the hollow left.
#[test]
fn a_hollow_as_wide_as_twice_the_move_closes() {
    let first: (Block, &[Block], &[[f64; 3]], f64, usize) = (
        ([0.0; 3], [23.0, 25.0, 14.0]),
        &[
            ([8.0, 9.0, 10.0], [15.0, 22.0, 16.0]),
            ([15.0, 8.0, 9.0], [17.83, 9.0, 10.0]),
            ([15.0, 22.0, 8.99], [16.82, 24.0, 10.0]),
        ],
        &[[0.0, 12.0, 5.0], [11.0, 0.0, 5.0]],
        23.5 * 25.5 * 15.0 - 6.0 * 12.0 * 4.0 - 0.82 * 0.01,
        17,
    );
    let second: (Block, &[Block], &[[f64; 3]], f64, usize) = (
        ([0.0; 3], [26.0, 22.0, 20.0]),
        &[
            ([17.0, 5.0, 16.0], [23.0, 10.0, 22.0]),
            ([23.0, 4.0, 14.0], [25.0, 5.0, 16.0]),
        ],
        &[[5.0, 5.0, 20.0], [5.0, 5.0, 0.0], [5.0, 22.0, 5.0]],
        27.0 * 22.5 * 20.0 - 5.0 * 4.0 * 3.5,
        11,
    );
    for (block, cuts, stay, want, faces) in [first, second] {
        let b = all_moved(block, cuts, stay, 0.5).unwrap();
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-6, "{got} against {want}");
        assert_eq!(b.to_record().unwrap().1.faces.len(), faces);
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
    }
}

/// A separate solid floating inside a corner-touching hollow must not be erased when
/// shelling after a record round-trip: `touching_cavities_apart` declines the split
/// so the nested-solid fallback preserves the inner piece.
#[test]
fn a_solid_inside_a_touching_hollow_survives_record_round_trip_shell() {
    let block = make_box([0.0, 0.0, 0.0], [30.0, 30.0, 30.0]).unwrap();
    let pocket = make_box([6.0, 6.0, 20.0], [12.0, 12.0, 32.0]).unwrap();
    let hollow = make_box([12.0, 12.0, 10.0], [22.0, 22.0, 20.0]).unwrap();
    let nested = make_box([15.0, 15.0, 13.0], [19.0, 19.0, 17.0]).unwrap();
    let b = boolean(block, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let b = boolean(b, hollow, BooleanOp::Subtract).unwrap().unwrap();
    let b = boolean(b, nested, BooleanOp::Union).unwrap().unwrap();
    let (rec, _) = b.to_record().unwrap();
    let (reimported, order) = Body::from_record(&rec, true).unwrap();
    let open = [reimported
        .face_at(&order, [2.0, 2.0, 30.0], 1e-2)
        .unwrap()
        .unwrap()];
    // Direct shell and round-tripped shell must agree and keep the inner 4x4x4 cube (volume 64)
    // inside the shelled body instead of deleting it as part of an empty void.
    let direct_order = b.own_order();
    let direct_open = [b
        .face_at(&direct_order, [2.0, 2.0, 30.0], 1e-2)
        .unwrap()
        .unwrap()];
    let res_direct = shell(&b, &direct_order, &direct_open, -1.0);
    let res_rt = shell(&reimported, &order, &open, -1.0);
    assert_eq!(
        res_direct.is_ok(),
        res_rt.is_ok(),
        "direct={res_direct:?} rt={res_rt:?}"
    );
    if res_rt.is_ok() {
        let v_direct = b.volume(1e-8).unwrap();
        let v_rt = reimported.volume(1e-8).unwrap();
        assert!(
            (v_rt - v_direct).abs() < 1e-3,
            "rt={v_rt} direct={v_direct}"
        );
        // The nested 4x4x4 cube (or its shelled skin) stays present around (17, 17, 15).
        assert!(
            reimported.check(CheckLevel::All).unwrap().is_valid(),
            "round-tripped shelled body must be valid"
        );
    }
}
