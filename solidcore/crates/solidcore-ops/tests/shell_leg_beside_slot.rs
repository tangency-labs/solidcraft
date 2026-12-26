//! Shelled blocks where a wall with a slot through it also has a leg or strip thinner than two
//! walls (tangency-labs/solidcraft#37404): that wall's inset crosses itself beside its hole, and
//! the hollow behind it is made as well. Every volume is by hand: the bodies are boxes less
//! boxes, whose sharp inset is the box moved in by the wall, less each cut moved out by it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, shell, Body, BooleanOp, CheckLevel};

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

/// The four corners of the `size` rectangle about `mid`, turned `degrees`, counterclockwise.
#[allow(clippy::disallowed_methods)] // a test's part, not ops geometry
fn slot(mid: [f64; 2], size: [f64; 2], degrees: f64) -> [[f64; 2]; 4] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|[u, v]| {
        let (x, y) = (u * size[0], v * size[1]);
        [mid[0] + x * cos - y * sin, mid[1] + x * sin + y * cos]
    })
}

/// The prism of `corners`, counterclockwise, from `from` up to `to`.
fn prism(corners: [[f64; 2]; 4], [from, to]: [f64; 2]) -> Body {
    let sides: Vec<Curve> = (0..4)
        .map(|i| {
            let ([ax, ay], [bx, by]) = (corners[i], corners[(i + 1) % 4]);
            Curve::Line {
                start: [ax, ay, from],
                end: [bx, by, from],
            }
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    extrude(&sides, up, to - from, 0.0, DraftCorner::Curvature, true).unwrap()
}

/// Three blocks whose turned slots part the hollow, one piece of which does not close and is
/// dropped while another still opens the same face. They came out as sound solids with that
/// piece left solid and no word: 16750.876 where 12271.377 is right, and 8504.458 for 4001.159. The
/// third left a pocket of 8 mm2 beside its open bottom solid: 7829.6, where 7728 to 7732 is right,
/// by whether slots that overlap are grown one by one or together. The right volumes are the
/// block's less the hollow's, layer by layer from the outlines grown by the wall. Refused is fine too; a body with any other volume is not.
#[test]
fn a_piece_of_the_hollow_lost_behind_far_corners_is_not_left_solid() {
    let through = [-1.0, 23.0];
    let first = [
        (slot([21.0, 7.0], [12.0, 9.0], 0.0), through),
        (slot([31.0, 10.0], [11.0, 3.0], 90.0), through),
        (slot([38.0, 11.0], [18.0, 5.0], 90.0), [12.5006, 23.0]),
        (slot([28.0, 14.0], [24.0, 6.0], -30.0), through),
    ];
    let second = [
        (slot([16.0, 14.0], [17.0, 2.0], 255.0), [11.5738, 23.0]),
        (slot([11.0, 17.0], [13.0, 2.0], -30.0), [11.5738, 23.0]),
        (slot([17.0, 8.0], [15.0, 6.0], 60.0), through),
        (slot([9.0, 16.0], [25.0, 3.0], 0.0), through),
    ];
    let third = [
        (slot([13.3, 17.9], [11.9, 2.5], 45.6), [-1.0, 8.7]),
        (slot([20.2, 10.9], [20.7, 3.1], 289.3), [-1.0, 16.6]),
        (slot([11.5, 10.4], [14.6, 9.6], 79.7), [7.5, 13.2]),
    ];
    let blocks = [
        (
            [56.9914, 21.9373, 21.0925],
            &first[..],
            [3.846, 18.902, 0.0],
            2.4218,
            12_271.4,
        ),
        (
            [30.0, 24.0, 20.0],
            &second[..],
            [18.013, 2.449, 20.0],
            1.0,
            4_001.2,
        ),
        (
            [26.0, 27.0, 15.6],
            &third[..],
            [6.790_527, 6.789_551, 0.0],
            3.0,
            7_730.0,
        ),
    ];
    for (size, slots, open, wall, want) in blocks {
        let mut b = make_box([0.0; 3], size).unwrap();
        for &(corners, height) in slots {
            let tool = prism(corners, height);
            b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
        }
        let order = b.to_record().unwrap().1;
        let open = b
            .face_at(&order, open, 1e-3)
            .unwrap()
            .expect("the open face");
        if shell(&b, &order, &[open], -wall).is_ok() {
            let got = b.volume(1e-10).unwrap();
            assert!(
                (got - want).abs() < 1e-3 * want,
                "{size:?}: {got} not {want}"
            );
        }
    }
}
