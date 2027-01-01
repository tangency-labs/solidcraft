//! The prism queries Stretch reads (`band`, `longest_run_middle`): what crosses a slab (the
//! body given, its caps at the two levels), where,
//! and the middle of the longest run that keeps one section, on bodies from primitives and
//! booleans with every level derived by hand.
#![allow(clippy::unwrap_used, clippy::panic)]

use super::{band, longest_run_middle, Crossing};
use crate::body::{make_box, make_cone, make_cylinder, make_sphere};
use crate::boolean::{boolean, union_all};
use crate::{Body, BooleanOp};

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn minus(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
}

fn on(p: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> bool {
    (0..3).all(|i| p[i] >= lo[i] - 1e-6 && p[i] <= hi[i] + 1e-6)
}

#[test]
fn a_plain_block_is_a_prism_between_any_two_levels() {
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    // The body is the slab: its end faces are the caps at the two levels.
    assert_eq!(band(&block, X, 0.0, 40.0, 1e-9).unwrap(), None);
    assert_eq!(band(&block, Z, 0.0, 10.0, 1e-9).unwrap(), None);
    // An end face between the levels is a step.
    assert_eq!(
        band(&block, X, -5.0, 40.0, 1e-9).unwrap().map(|c| c.0),
        Some(Crossing::Step)
    );
    assert!(band(&block, [0.0; 3], 1.0, 2.0, 1e-9).is_err());
}

#[test]
fn a_step_a_sideways_hole_a_slope_a_cone_and_a_ball_are_named_on_their_faces() {
    // An L: a 20 x 20 x 10 block on the left half of a 40 x 20 x 10 slab, its step at x = 20.
    let l = union_all(vec![
        make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap(),
        make_box([0.0, 0.0, 10.0], [20.0, 20.0, 10.0]).unwrap(),
    ])
    .unwrap();
    assert_eq!(
        band(&l, X, 0.0, 40.0, 1e-9).unwrap().map(|c| c.0),
        Some(Crossing::Step)
    );
    // A hole straight down at (20, 10), radius 3: across x it is a sideways round, named at a
    // point on its face (not its axis's origin, below the block).
    let holed = minus(
        make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap(),
        make_cylinder([20.0, 10.0, -5.0], 3.0, 20.0).unwrap(),
    );
    let (crossing, at) = band(&holed, X, 0.0, 40.0, 1e-9).unwrap().unwrap();
    assert_eq!(crossing, Crossing::SidewaysRound);
    assert!(on(at, [17.0, 7.0, 0.0], [23.0, 13.0, 10.0]), "{at:?}");
    // Along z the same hole runs with the direction.
    assert_eq!(band(&holed, Z, 0.0, 10.0, 1e-9).unwrap(), None);
    let turned = make_box([-10.0, -5.0, 0.0], [20.0, 10.0, 10.0]).unwrap();
    turned
        .transform(&crate::affine::rotation([0.0; 3], Z, std::f64::consts::PI / 6.0).unwrap())
        .unwrap();
    assert_eq!(
        band(&turned, X, -2.0, 2.0, 1e-9).unwrap().map(|c| c.0),
        Some(Crossing::SlopedFace)
    );
    let cone = make_cone([0.0; 3], 10.0, 4.0, 20.0).unwrap();
    assert_eq!(
        band(&cone, Z, 0.0, 20.0, 1e-9).unwrap().map(|c| c.0),
        Some(Crossing::CurvedFace)
    );
    let ball = make_sphere([0.0; 3], 10.0).unwrap();
    assert_eq!(
        band(&ball, X, -2.0, 2.0, 1e-9).unwrap().map(|c| c.0),
        Some(Crossing::CurvedFace)
    );
}

#[test]
fn the_longest_run_middle_skips_a_hole_and_is_measured_from_a_face() {
    // A 40 mm block with a hole down through it at x = 10 (7 to 13): the plain runs along x are 0
    // to 7 and 13 to 40; the longest's middle is at 26.5.
    let holed = minus(
        make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap(),
        make_cylinder([10.0, 10.0, -5.0], 3.0, 20.0).unwrap(),
    );
    let at = longest_run_middle(&holed, X, None).unwrap().unwrap();
    assert!((at - 26.5).abs() < 1e-6, "{at}");
    // From a face at x = 40 the same cut is 13.5 behind it.
    let at = longest_run_middle(&holed, X, Some([40.0, 3.0, 3.0]))
        .unwrap()
        .unwrap();
    assert!((at + 13.5).abs() < 1e-6, "{at}");
    // Along z the hole runs with the direction: the whole height is one run.
    let at = longest_run_middle(&holed, Z, None).unwrap().unwrap();
    assert!((at - 5.0).abs() < 1e-6, "{at}");
    // A cylinder along z is round all the way across x: no run, so the middle, 5 from its side.
    let c = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let at = longest_run_middle(&c, X, None).unwrap().unwrap();
    assert!((at - 5.0).abs() < 1e-6, "{at}");
}
