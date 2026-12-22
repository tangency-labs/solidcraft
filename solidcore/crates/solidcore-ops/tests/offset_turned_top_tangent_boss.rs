//! A block's top turned about one of its edges where a boss stands tangent to a side
//! (tangency-labs/solidcraft#34027, SCX's truth catalogue entry 229): the top's new vertex on
//! the boss's tangent line is that line's crossing with the turned top, and the boss's
//! boundary with the top, a closed edge, starts there.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use std::f64::consts::PI;

use solidcore_ops::boolean::boolean;
use solidcore_ops::offset::transform_face;
use solidcore_ops::{make_box, make_cylinder, Body, BooleanOp, CheckLevel};

/// A 20 x 20 x 10 block with a boss of radius 5 and height 15 standing on its floor at
/// (15, 10), so the boss's side touches the block's side x = 20 along the line x = 20,
/// y = 10.
fn block_with_boss() -> Body {
    let block = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
    let boss = make_cylinder([15.0, 10.0, 0.0], 5.0, 15.0).unwrap();
    boolean(block, boss, BooleanOp::Union).unwrap().unwrap()
}

/// The top turned by `deg` about the line y = 0, z = 10 (the plane z = 10 + y tan(deg)). The
/// block grows by the wedge 20 * 20 * 20 tan / 2 = 4000 tan, and the boss above the block
/// keeps its disc of 25 pi from the top's height at its centre, 10 + 10 tan, to 15 (the
/// turned top cuts the cylinder in an ellipse symmetric about the centre's height):
/// 4000 + 4000 tan + 25 pi (5 - 10 tan). Before, the top's vertex on the tangent line was
/// solved from two tangential neighbours, 0.076 off it at 5 degrees, and the move refused.
#[test]
fn a_top_turned_over_a_tangent_boss_meets_its_tangent_line() {
    for deg in [1.0_f64, 5.0, -5.0] {
        let b = block_with_boss();
        let order = b.to_record().unwrap().1;
        let top = b
            .face_at(&order, [2.0, 2.0, 10.0], 1e-3)
            .unwrap()
            .expect("the top");
        let moved = transform_face(
            &b,
            &order,
            top,
            [0.0; 3],
            [0.0, 0.0, 10.0],
            [1.0, 0.0, 0.0],
            deg.to_radians(),
        )
        .unwrap_or_else(|e| panic!("{deg} deg: {e}"));
        assert!(moved, "{deg} deg: nothing moved");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{deg} deg: {}", report.text);
        let t = deg.to_radians().tan();
        let want = 4000.0 + 4000.0 * t + 25.0 * PI * (5.0 - 10.0 * t);
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-6 * want,
            "{deg} deg: {got} against {want}"
        );
    }
}
