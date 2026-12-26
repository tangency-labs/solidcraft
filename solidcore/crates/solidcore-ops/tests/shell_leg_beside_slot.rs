//! Shelled blocks where a wall with a slot through it also has a leg or strip thinner than two
//! walls (tangency-labs/solidcraft#37404): that wall's inset crosses itself beside its hole, and
//! the hollow behind it is made as well. Every volume is by hand: the bodies are boxes less
//! boxes, whose sharp inset is the box moved in by the wall, less each cut moved out by it.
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

/// The volume left of a 24 x 16 x 14 block less `cuts`, shelled by `wall` with the top open.
fn shelled(cuts: &[Block], wall: f64, axes: [usize; 3], sign: [f64; 3]) -> Result<f64, String> {
    let (at, size) = turned(([0.0; 3], [24.0, 16.0, 14.0]), axes, sign);
    let mut b = make_box(at, size).unwrap();
    for &cut in cuts {
        let (at, size) = turned(cut, axes, sign);
        let tool = make_box(at, size).unwrap();
        b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    let order = b.to_record().unwrap().1;
    let top = turned(([12.0, 8.0, 14.0], [0.0; 3]), axes, sign).0;
    let open = b.face_at(&order, top, 1e-3).unwrap().expect("the top");
    shell(&b, &order, &[open], -wall).map_err(|e| e.to_string())?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{axes:?} {sign:?}: {}", report.text);
    Ok(b.volume(1e-10).unwrap())
}

/// A slot 8 x 12 x 2 on a floor at 8 from the front, and one 6 x 16 x 4 along the bottom that
/// leaves a leg 5 wide, shelled 2.7. The body is 5376 - 192 - 384 = 4800. The hollow is two:
/// 7.6 x 10.6 x 2.6 = 209.456 under the upper slot, and 5.6 x 10.6 x 7.3 + 13 x 10.6 x 1.3 =
/// 612.468 beside and over it, so 3978.076 is left. The upper one stayed solid (4590.544),
/// without a word. Turned and mirrored every way.
#[test]
fn a_block_with_a_slot_and_a_thin_leg_is_hollowed_beside_the_slot() {
    let cuts = [
        ([5.0, 0.0, 8.0], [8.0, 12.0, 2.0]),
        ([13.0, 0.0, 0.0], [6.0, 16.0, 4.0]),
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
            match shelled(&cuts, 2.7, axes, sign) {
                Ok(v) if (v - 3978.076).abs() < 1e-7 => {}
                got => failed.push(format!("{axes:?} {sign:?}: {got:?}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Three slots that leave a strip 2 thick at the back of the block, shelled 1.3: 2109.892 is
/// left, where 5178.312 was, with the open hollow solid. By hand from the insets of the boxes
/// (21.4 x 13.4 x 12.7 less the three cuts grown by 1.3).
#[test]
fn a_block_with_three_slots_is_hollowed_through_its_open_top() {
    let cuts = [
        ([22.0, 2.0, 0.0], [2.0, 2.0, 9.0]),
        ([10.0, 13.0, 0.0], [2.0, 2.0, 10.0]),
        ([18.0, 0.0, 5.0], [2.0, 15.0, 3.0]),
    ];
    let same = ([0, 1, 2], [1.0; 3]);
    let got = shelled(&cuts, 1.3, same.0, same.1).unwrap();
    assert!((got - 2109.892).abs() < 1e-7, "{got}");
}
