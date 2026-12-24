//! Shelled blocks with a round hole whose wall only just passes the open top
//! (tangency-labs/solidcraft#37585): the inset of the hole and the plane of the opening cross at
//! a small angle, which was refused or left most of the hollow solid without a word.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::{make_box, make_cylinder, shell, BooleanOp, CheckLevel};

/// The volume left of a 33 x 13 x 17 block with a hole of radius 2 along z, `at` from its end and
/// its wall `past` the open top at y = 13, shelled by 2.7.
fn shelled(at: f64, past: f64) -> Result<f64, String> {
    let block = make_box([0.0; 3], [33.0, 13.0, 17.0]).unwrap();
    let hole = make_cylinder([at, 13.0 - 4.7 + past, -1.0], 2.0, 19.0).unwrap();
    let mut b = boolean(block, hole, BooleanOp::Subtract).unwrap().unwrap();
    let order = b.to_record().unwrap().1;
    let open = b.face_at(&order, [1.0, 13.0, 8.0], 1e-3).unwrap();
    shell(&b, &order, &[open.expect("the top")], -2.7).map_err(|e| e.to_string())?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{at} {past}: {}", report.text);
    Ok(b.volume(1e-10).unwrap())
}

/// By hand: the block less its hole is 7293 - 68 pi, and the hollow is 11.6 deep over the part of
/// the rectangle 27.6 x 10.3 that is farther than 4.7 from the hole's axis. Near the end the
/// circle also passes the inner side, 2.3 from the axis, and leaves a corner of its own. There
/// 0.03 and 0.04 past the top gave 7074.847 with that corner alone; the others were refused.
#[test]
fn a_block_with_a_hole_just_under_its_open_top_is_hollowed_on_both_sides() {
    let mut failed = Vec::new();
    for (at, volumes) in [
        (
            28.0,
            [4424.5712, 4424.4846, 4424.3725, 4424.2397, 4424.0893],
        ),
        (
            12.0,
            [4586.6905, 4586.6039, 4586.4918, 4586.3591, 4586.2086],
        ),
    ] {
        for (past, volume) in [0.01, 0.02, 0.03, 0.04, 0.05].into_iter().zip(volumes) {
            match shelled(at, past) {
                Ok(v) if (v - volume).abs() < 0.01 => {}
                got => failed.push(format!("{at} {past}: {got:?}, not {volume}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
