//! Shelled blocks with slots that overlap (tangency-labs/solidcraft#37129): the inset of a
//! slot's floor or wall crosses an outer wall's inset beside the edge the two share too, and the
//! hollow behind that crossing is made as well. Every volume is by hand: the bodies are boxes
//! less boxes, whose sharp inset is the box moved in by the wall, less each cut moved out by it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::{make_box, shell, BooleanOp, CheckLevel};

/// A box: its lowest corner and its sizes.
type Block = ([f64; 3], [f64; 3]);

/// `block` with its axes reordered by `axes` and mirrored where `sign` is -1.
fn turned(block: Block, axes: [usize; 3], sign: [f64; 3]) -> Block {
    let (at, size) = block;
    let size_of = axes.map(|a| size[a]);
    let mut from = [0.0; 3];
    for i in 0..3 {
        let a = at[axes[i]];
        from[i] = if sign[i] < 0.0 { -a - size_of[i] } else { a };
    }
    (from, size_of)
}

/// A 24 x 16 x 14 block with a slot 20 x 15 x 2 from one side and a slot 19 x 10 x 3 from the
/// next, on one floor at 8, shelled 1.9 with the top open. The body is 5376 - 600 - 570 + 324 =
/// 4530 (the slots share 18 x 9 x 2). The hollow is two: 20.2 x 12.2 x 4.2 = 1035.048 under the
/// slots, and 20.2 x 12.2 x 2.1 - 19 x 10 x 1 = 327.524 over them, so 3167.428 is left. The
/// lower one stayed solid (4202.476), without a word. Turned and mirrored every way.
#[test]
fn a_block_with_two_slots_that_meet_is_hollowed_on_both_sides_of_them() {
    let block = ([0.0, 0.0, 0.0], [24.0, 16.0, 14.0]);
    let slots = [
        ([1.0, 0.0, 8.0], [20.0, 15.0, 2.0]),
        ([0.0, 6.0, 8.0], [19.0, 10.0, 3.0]),
    ];
    let mut failed = Vec::new();
    for axes in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for bits in 0..8 {
            let sign = [1, 2, 4].map(|bit| if bits & bit == 0 { 1.0 } else { -1.0 });
            let (at, size) = turned(block, axes, sign);
            let mut b = make_box(at, size).unwrap();
            for slot in slots {
                let (at, size) = turned(slot, axes, sign);
                let tool = make_box(at, size).unwrap();
                b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
            }
            let order = b.to_record().unwrap().1;
            let top = turned(([12.0, 8.0, 14.0], [0.0; 3]), axes, sign).0;
            let open = b.face_at(&order, top, 1e-3).unwrap().expect("the top");
            let got = shell(&b, &order, &[open], -1.9).map(|()| b.volume(1e-10).unwrap());
            match got {
                Ok(v) if (v - 3167.428).abs() < 1e-7 => {
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{axes:?} {sign:?}: {}", report.text);
                }
                got => failed.push(format!("{axes:?} {sign:?}: {got:?}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
