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
use solidcore_ops::{make_box, shell, Body, BooleanOp, CheckLevel, Error};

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
