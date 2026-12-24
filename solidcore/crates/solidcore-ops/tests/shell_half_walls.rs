//! A wall of exactly half the width of a narrow part of the body
//! (tangency-labs/solidcraft#36836): the insets of the narrow part's two sides land on one
//! plane, so the part holds no cavity and stays solid, as it does under any thicker wall. And
//! hollows that end one wall under the opening. Every volume is by hand: the bodies are boxes
//! less boxes, whose sharp inset is the box moved in by the wall, less each cut moved out by it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::{make_box, shell, Body, BooleanOp, CheckLevel, Error};

/// A box: its lowest corner and its sizes.
type Block = ([f64; 3], [f64; 3]);

/// `first` less `cuts`.
fn cut(first: Block, cuts: &[Block]) -> Body {
    let mut b = make_box(first.0, first.1).unwrap();
    for &(at, size) in cuts {
        let tool = make_box(at, size).unwrap();
        b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    b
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

/// The issue's part, a 64 x 20 x 20 block with a 5 x 5 notch along two bottom edges that stops
/// 4 before one end, shelled 2 with the top open: 25600 - 2 * 60 * 25 = 22600, less a cavity of
/// 60 * 16 * 18 - 2 * 60 * 5 * 5 = 14280. The notches moved out by 2 end at the end's inset,
/// x = -2. Turned and mirrored every way: which faces come first decided how it was refused.
#[test]
fn a_wall_of_half_the_narrow_end_builds_every_way_round() {
    let block = ([-64.0, -10.0, 0.0], [64.0, 20.0, 20.0]);
    let notches = [
        ([-64.0, -10.0, 0.0], [60.0, 5.0, 5.0]),
        ([-64.0, 5.0, 0.0], [60.0, 5.0, 5.0]),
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
            let b = cut(
                turned(block, axes, sign),
                &notches.map(|n| turned(n, axes, sign)),
            );
            let open = turned(([-30.0, 0.0, 20.0], [0.0; 3]), axes, sign).0;
            match shelled(&b, open, 2.0) {
                Ok(v) if (v - 8320.0).abs() < 1e-7 => {}
                got => failed.push(format!("{axes:?} {sign:?}: {got:?}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Just under half and just over it, the same part as before: at 1.9 the cavity reaches 0.2
/// into the end beside each notch, at 2.5 not at all.
#[test]
fn walls_beside_half_the_narrow_end_are_unchanged() {
    for (wall, want) in [(1.9, 7948.156), (2.5, 10062.5)] {
        let b = cut(
            ([-64.0, -10.0, 0.0], [64.0, 20.0, 20.0]),
            &[
                ([-64.0, -10.0, 0.0], [60.0, 5.0, 5.0]),
                ([-64.0, 5.0, 0.0], [60.0, 5.0, 5.0]),
            ],
        );
        let got = shelled(&b, [-30.0, 0.0, 20.0], wall).unwrap();
        assert!((got - want).abs() < 1e-7, "{wall}: {got} against {want}");
    }
}

/// A slot 2 high cut nearly through a 24 x 16 x 14 block, 4 under its open top: under a wall of
/// 2 the hollow above the slot is 2 deep and starts one wall under the opening. It was taken for
/// no hollow and left solid. The hollow above is 20 * 12 * 2 = 480; the one below is
/// 20 * 12 * 4 = 960 less 4 * 4 * 1 that the small cut, moved out by 2, takes from its corner.
#[test]
fn a_hollow_one_wall_deep_under_the_opening_is_kept() {
    let b = cut(
        ([0.0; 3], [24.0, 16.0, 14.0]),
        &[
            ([0.0, 3.0, 8.0], [23.0, 13.0, 2.0]),
            ([20.0, 12.0, 7.0], [2.0, 4.0, 2.0]),
        ],
    );
    assert!((b.volume(1e-10).unwrap() - 4770.0).abs() < 1e-8);
    let got = shelled(&b, [12.0, 8.0, 14.0], 2.0).unwrap();
    assert!((got - (4770.0 - 944.0 - 480.0)).abs() < 1e-7, "{got}");
}

/// Half-width walls where the merge fails to close a pocket of the cavity
/// (tangency-labs/solidcraft#37129): each was refused before, and is refused or right, never
/// built with the pocket solid.
#[test]
fn a_half_wall_never_leaves_a_pocket_solid() {
    let block = ([0.0; 3], [24.0, 16.0, 14.0]);
    let cases: [(&[Block], f64); 2] = [
        (
            &[
                ([5.0, 1.0, 4.0], [11.0, 15.0, 2.0]),
                ([11.0, 4.0, 6.0], [11.0, 12.0, 2.0]),
                ([0.0, 11.0, 6.0], [24.0, 5.0, 4.0]),
            ],
            3406.0,
        ),
        (
            &[
                ([0.0, 11.0, 8.0], [24.0, 3.0, 3.0]),
                ([4.0, 12.0, 0.0], [20.0, 4.0, 6.0]),
                ([1.0, 0.0, 8.0], [21.0, 12.0, 2.0]),
            ],
            3198.0,
        ),
    ];
    for (cuts, want) in cases {
        if let Ok(got) = shelled(&cut(block, cuts), [12.0, 8.0, 14.0], 2.0) {
            assert!((got - want).abs() < 1e-7, "{got} against {want}");
        }
    }
}

/// A 22 x 24 x 11 block, shelled 2 with the top open, with a closed hollow of 10 x 6 x 3 that a
/// slot of 2 x 11 x 2 from the back touches along one edge only (x = 14, z = 6). The hollow made
/// through the moved faces lost the walls round the closed one: 2896 for 3592 by hand. The shell is
/// right or refused, and a wall a hundredth thinner or thicker is as it was.
#[test]
fn a_closed_hollow_touching_a_slot_along_an_edge_keeps_its_walls() {
    let part = cut(
        ([0.0; 3], [22.0, 24.0, 11.0]),
        &[
            ([4.0, 11.0, 6.0], [10.0, 6.0, 3.0]),
            ([14.0, 13.0, 4.0], [2.0, 11.0, 2.0]),
        ],
    );
    for (wall, right) in [(1.99, 3574.359), (2.0, 3592.0), (2.01, 3605.505)] {
        match shelled(&part, [11.4, 12.4, 11.0], wall) {
            Ok(got) => assert!((got - right).abs() < 1e-3, "{wall}: {got}, right {right}"),
            Err(e) => assert!(wall == 2.0, "{wall}: refused: {e:?}"),
        }
    }
}
