//! Stretch's suite: what it builds and what it refuses, on bodies made from primitives and
//! booleans, with every size and volume derived by hand.

use std::f64::consts::PI;

use super::*;
use crate::body::{make_box, make_cone, make_cylinder};
use crate::boolean::{boolean, union_all};
use crate::BooleanOp;

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn bounds(b: &Body) -> ([f64; 3], [f64; 3]) {
    b.bounds().unwrap()
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-9).unwrap()
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn minus(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
}

/// What crosses, when a stretch is refused for a face that crosses its band.
fn crossing(r: &std::result::Result<Body, Refused>) -> Option<Crossing> {
    match r {
        Err(
            Refused::Stretch(Refusal::Crosses { crossing, .. })
            | Refused::Shrink {
                why: Refusal::Crosses { crossing, .. },
                ..
            },
        ) => Some(*crossing),
        _ => None,
    }
}

/// An L: a 40 x 20 x 10 slab with a 20 x 20 x 10 block on its left half (x 0…20, z 10…20), so
/// a flat step square to x stands at x = 20.
fn ell() -> Body {
    union_all(vec![
        make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap(),
        make_box([0.0, 0.0, 10.0], [20.0, 20.0, 10.0]).unwrap(),
    ])
    .unwrap()
}

#[test]
fn a_cylinder_stretched_along_its_axis_keeps_its_radius() {
    // Radius 5, height 20 along z: +15 at z = 10 makes it 35 tall, π 25 35 in volume.
    let c = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let out = stretch(&c, [0.0, 0.0, 10.0], Z, 15.0).unwrap().unwrap();
    let (lo, hi) = bounds(&out);
    assert!(close(hi[2] - lo[2], 35.0, 1e-6), "{lo:?} {hi:?}");
    assert!(close(hi[0] - lo[0], 10.0, 1e-6), "{lo:?} {hi:?}");
    assert!(
        close(volume(&out), PI * 25.0 * 35.0, 1e-4),
        "{}",
        volume(&out)
    );
}

#[test]
fn a_hole_along_the_direction_stays_round_and_the_volume_grows_by_the_section() {
    // A 40 x 20 x 10 block with a 6 mm hole down through it: along z the hole runs with the
    // stretch, so 10 more along z adds the holed section (800 - 9π) times 10.
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    let hole = make_cylinder([20.0, 10.0, -5.0], 3.0, 20.0).unwrap();
    let holed = minus(block, hole);
    let before = volume(&holed);
    let out = stretch(&holed, [0.0, 0.0, 5.0], Z, 10.0).unwrap().unwrap();
    assert!(
        close(volume(&out), before + (800.0 - 9.0 * PI) * 10.0, 1e-4),
        "{}",
        volume(&out)
    );
    assert!(close(bounds(&out).1[2], 20.0, 1e-6));
}

#[test]
fn an_open_box_grows_by_its_wall_section() {
    // A 40 x 30 x 20 box hollowed to 2 mm walls and floor, open at the top. Its section square to
    // x is a U: 30 x 20 less the 26 x 18 opening = 132; 10 mm along x adds 1320.
    let outer = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    let inner = make_box([2.0, 2.0, 2.0], [36.0, 26.0, 20.0]).unwrap();
    let open = minus(outer, inner);
    let before = volume(&open);
    let out = stretch(&open, [20.0, 0.0, 0.0], X, 10.0).unwrap().unwrap();
    assert!(
        close(volume(&out), before + 1320.0, 1e-4),
        "{} vs {}",
        volume(&out),
        before + 1320.0
    );
    assert!(close(bounds(&out).1[0], 50.0, 1e-6));
}

#[test]
fn a_cut_clear_of_a_step_stretches_and_one_through_it_finds_a_band_clear_of_it() {
    let l = ell();
    let before = volume(&l);
    // At x = 30 the band halves until it is clear of the step at x = 20: the section there is the
    // 20 x 10 slab, so 10 more adds 2000.
    let out = stretch(&l, [30.0, 0.0, 0.0], X, 10.0).unwrap().unwrap();
    assert!(
        close(volume(&out), before + 2000.0, 1e-4),
        "{}",
        volume(&out)
    );
    // At x = 10, in the tall part, the section is 20 x 20.
    let out = stretch(&l, [10.0, 0.0, 0.0], X, 10.0).unwrap().unwrap();
    assert!(
        close(volume(&out), before + 4000.0, 1e-4),
        "{}",
        volume(&out)
    );
}

#[test]
fn a_shrink_across_a_step_is_refused_with_the_most_it_can_take() {
    // From x = 15, 10 mm would take out the step at x = 20; up to the step is 5 mm.
    let refused = stretch(&ell(), [15.0, 0.0, 0.0], X, -10.0).unwrap().err();
    match refused {
        Some(Refused::Shrink {
            why:
                Refusal::Crosses {
                    crossing: Crossing::Step,
                    ..
                },
            most,
        }) => {
            assert!(most <= 5.0 + 1e-9 && most > 5.0 - 10.0 / 2048.0, "{most}");
        }
        other => panic!("{other:?}"),
    }
    // Up to the step, it builds: 4 mm out of the 20 x 20 part.
    let l = ell();
    let before = volume(&l);
    let out = stretch(&l, [15.0, 0.0, 0.0], X, -4.0).unwrap().unwrap();
    assert!(
        close(volume(&out), before - 1600.0, 1e-4),
        "{}",
        volume(&out)
    );
}

#[test]
fn a_sloped_face_and_a_cone_are_refused_and_named() {
    // A block turned 30° about z: every side face is sloped to x.
    let turned = make_box([-10.0, -5.0, 0.0], [20.0, 10.0, 10.0]).unwrap();
    turned
        .transform(&crate::affine::rotation([0.0; 3], Z, PI / 6.0).unwrap())
        .unwrap();
    let r = stretch(&turned, [0.0; 3], X, 5.0).unwrap();
    assert_eq!(crossing(&r), Some(Crossing::SlopedFace), "{r:?}");
    // A cone narrowing along z: its face is no wall along z.
    let cone = make_cone([0.0; 3], 10.0, 4.0, 20.0).unwrap();
    let r = stretch(&cone, [0.0, 0.0, 10.0], Z, 5.0).unwrap();
    assert_eq!(crossing(&r), Some(Crossing::CurvedFace), "{r:?}");
}

#[test]
fn a_cylinder_cut_across_its_axis_is_refused_as_a_sideways_round() {
    let c = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let r = stretch(&c, [0.0, 0.0, 10.0], X, 5.0).unwrap();
    assert_eq!(crossing(&r), Some(Crossing::SidewaysRound), "{r:?}");
}

#[test]
fn bad_input_is_refused_and_nothing_to_do_changes_nothing() {
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    let refused = |at: [f64; 3], n: [f64; 3], d: f64| stretch(&block, at, n, d).unwrap().err();
    assert_eq!(
        refused([50.0, 0.0, 0.0], X, 5.0),
        Some(Refused::Stretch(Refusal::Misses))
    );
    assert_eq!(
        refused([0.0, 0.0, 0.0], X, 5.0),
        Some(Refused::Stretch(Refusal::Misses))
    );
    assert_eq!(
        refused([20.0, 0.0, 0.0], [0.0; 3], 5.0),
        Some(Refused::Stretch(Refusal::Argument))
    );
    assert_eq!(
        refused([f64::NAN, 0.0, 0.0], X, 5.0),
        Some(Refused::Stretch(Refusal::Argument))
    );
    assert_eq!(
        refused([20.0, 0.0, 0.0], X, f64::INFINITY),
        Some(Refused::Stretch(Refusal::Argument))
    );
    let same = stretch(&block, [20.0, 0.0, 0.0], X, 0.0).unwrap().unwrap();
    assert!(close(volume(&same), 8000.0, 1e-6));
    // The body handed in is unchanged by a stretch.
    let _ = stretch(&block, [20.0, 0.0, 0.0], X, 10.0).unwrap().unwrap();
    assert!(close(volume(&block), 8000.0, 1e-6));
}

#[test]
fn toward_minus_x_the_near_side_moves_and_the_far_side_stays() {
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    let out = stretch(&block, [10.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 5.0)
        .unwrap()
        .unwrap();
    let (lo, hi) = bounds(&out);
    assert!(
        close(lo[0], -5.0, 1e-6) && close(hi[0], 40.0, 1e-6),
        "{lo:?} {hi:?}"
    );
}

#[test]
fn three_axes_in_turn_give_the_box_of_all_three() {
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    let a = stretch(&block, [20.0, 0.0, 0.0], X, 5.0).unwrap().unwrap();
    let b = stretch(&a, [0.0, 10.0, 0.0], Y, 6.0).unwrap().unwrap();
    let c = stretch(&b, [0.0, 0.0, 5.0], Z, 7.0).unwrap().unwrap();
    let (lo, hi) = bounds(&c);
    assert!(
        close(hi[0] - lo[0], 45.0, 1e-6)
            && close(hi[1] - lo[1], 26.0, 1e-6)
            && close(hi[2] - lo[2], 17.0, 1e-6)
    );
    assert!(
        close(volume(&c), 45.0 * 26.0 * 17.0, 1e-4),
        "{}",
        volume(&c)
    );
}

#[test]
fn a_very_long_stretch_stays_one_solid_of_the_right_size() {
    // 2000 mm on a 40 mm block: many passes of at most 8x the band.
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    let out = stretch(&block, [20.0, 0.0, 0.0], X, 2000.0)
        .unwrap()
        .unwrap();
    assert!(close(bounds(&out).0[0], 0.0, 1e-9));
    assert!(close(bounds(&out).1[0], 2040.0, 1e-5));
    assert!(
        close(volume(&out), 2040.0 * 200.0, 1e-3),
        "{}",
        volume(&out)
    );
    assert!(out.check(crate::CheckLevel::All).unwrap().is_valid());
}

#[test]
fn with_no_plain_run_the_proposal_is_half_the_body() {
    // A cylinder along z is round all the way across x: no run along x keeps one section, so the
    // proposal is half its width, 5 from its side.
    let c = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let at = proposed_cut(&c, X, None).unwrap().unwrap();
    assert!(close(at, 5.0, 1e-6), "{at}");
    // Along its axis the whole height is one run: the middle, 10.
    let at = proposed_cut(&c, Z, None).unwrap().unwrap();
    assert!(close(at, 10.0, 1e-6), "{at}");
    // The L has two plain runs along x as long as each other, x 0…20 and 20…40: either middle.
    let at = proposed_cut(&ell(), X, None).unwrap().unwrap();
    assert!(close(at, 30.0, 1e-6) || close(at, 10.0, 1e-6), "{at}");
}

#[test]
fn a_long_stretch_with_a_hole_along_it_keeps_the_hole_whole() {
    // The 6 mm hole runs down z; 300 mm along z takes several passes, each a copy of the holed
    // band. The section is 800 - 9π all the way up.
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    let holed = minus(block, make_cylinder([20.0, 10.0, -5.0], 3.0, 20.0).unwrap());
    let out = stretch(&holed, [0.0, 0.0, 5.0], Z, 300.0).unwrap().unwrap();
    assert!(close(bounds(&out).1[2], 310.0, 1e-6));
    assert!(
        close(volume(&out), (800.0 - 9.0 * PI) * 310.0, 1e-3),
        "{}",
        volume(&out)
    );
    assert!(out.check(crate::CheckLevel::All).unwrap().is_valid());
}
