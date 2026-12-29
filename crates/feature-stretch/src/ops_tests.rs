//! Stretch's suite: what it builds and what it refuses, on bodies made from primitives and
//! booleans with the SolidCraft kernel, every size and volume derived by hand.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::f64::consts::PI;

use solidcraft_kernel::{Body, BoolOp, PrismCrossing as Crossing};
use solidcraft_math::{Loop2, Plane, Region2, Vec2, Vec3};

use super::{Refused, stretch};
use crate::plan::Refusal;

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn bx(o: [f64; 3], size: [f64; 3]) -> Body {
    let a = Vec3::from(o);
    solidcraft_kernel::box_solid(a, a + Vec3::from(size)).unwrap()
}

/// A cylinder standing on `base` along +Z.
fn cyl(base: [f64; 3], r: f64, h: f64) -> Body {
    solidcraft_kernel::cylinder(Vec3::from(base), Vec3::Z, r, h).unwrap()
}

/// A cone frustum on the origin along +Z: radius `r0` at the bottom, `r1` at `h`.
fn cone(r0: f64, r1: f64, h: f64) -> Body {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(r0, 0.0), Vec2::new(r1, h), Vec2::new(0.0, h)]);
    solidcraft_kernel::revolve(&plane, &[Region2 { outer, holes: vec![] }], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 2.0 * PI)
        .unwrap()
        .pop()
        .unwrap()
}

fn minus(a: &Body, b: &Body) -> Body {
    solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap()
}

fn union(bodies: &[&Body]) -> Body {
    solidcraft_kernel::union_all(bodies).unwrap()
}

fn bounds(b: &Body) -> ([f64; 3], [f64; 3]) {
    let m = solidcraft_kernel::measure(b).unwrap();
    (m.bbox.min.into(), m.bbox.max.into())
}

fn volume(b: &Body) -> f64 {
    solidcraft_kernel::measure(b).unwrap().volume
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn made(r: std::result::Result<Body, Refused>) -> Body {
    r.unwrap_or_else(|why| panic!("refused: {why:?}"))
}

/// What crosses, when a stretch is refused for a face that crosses its band.
fn crossing(r: &std::result::Result<Body, Refused>) -> Option<Crossing> {
    match r {
        Err(Refused::Stretch(Refusal::Crosses { crossing, .. }) | Refused::Shrink { why: Refusal::Crosses { crossing, .. }, .. }) => Some(*crossing),
        _ => None,
    }
}

/// An L: a 40 x 20 x 10 slab with a 20 x 20 x 10 block on its left half, its step at x = 20.
fn ell() -> Body {
    union(&[&bx([0.0; 3], [40.0, 20.0, 10.0]), &bx([0.0, 0.0, 10.0], [20.0, 20.0, 10.0])])
}

#[test]
fn a_block_grows_and_shrinks_and_its_far_side_moves() {
    let block = bx([0.0; 3], [40.0, 20.0, 10.0]);
    let out = made(stretch(&block, [20.0, 0.0, 0.0], X, 15.0, false).unwrap());
    let (lo, hi) = bounds(&out);
    assert!(close(lo[0], 0.0, 1e-9) && close(hi[0], 55.0, 1e-6), "{lo:?} {hi:?}");
    assert!(close(volume(&out), 11000.0, 1e-6));
    let out = made(stretch(&block, [20.0, 0.0, 0.0], X, -5.0, false).unwrap());
    assert!(close(bounds(&out).1[0], 35.0, 1e-6) && close(volume(&out), 7000.0, 1e-6));
    // Toward -x the near side moves and the far side stays.
    let out = made(stretch(&block, [10.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 5.0, false).unwrap());
    let (lo, hi) = bounds(&out);
    assert!(close(lo[0], -5.0, 1e-6) && close(hi[0], 40.0, 1e-6), "{lo:?} {hi:?}");
}

#[test]
fn a_cylinder_and_a_hole_along_the_direction_keep_their_size() {
    // Radius 5, height 20 along z: +15 at z = 10 makes it 35 tall, π 25 35 in volume.
    let c = cyl([0.0; 3], 5.0, 20.0);
    let out = made(stretch(&c, [0.0, 0.0, 10.0], Z, 15.0, false).unwrap());
    let (lo, hi) = bounds(&out);
    assert!(close(hi[2] - lo[2], 35.0, 1e-6) && close(hi[0] - lo[0], 10.0, 1e-6), "{lo:?} {hi:?}");
    assert!(close(volume(&out), PI * 25.0 * 35.0, 1e-4), "{}", volume(&out));
    // A 6 mm hole down a 40 x 20 x 10 block: 10 more along z adds (800 - 9π) × 10.
    let holed = minus(&bx([0.0; 3], [40.0, 20.0, 10.0]), &cyl([20.0, 10.0, -5.0], 3.0, 20.0));
    let before = volume(&holed);
    let out = made(stretch(&holed, [0.0, 0.0, 5.0], Z, 10.0, false).unwrap());
    assert!(close(volume(&out), before + (800.0 - 9.0 * PI) * 10.0, 1e-4), "{}", volume(&out));
}

#[test]
fn an_open_box_and_a_hollow_grow_by_their_section() {
    // 40 x 30 x 20, 2 mm walls and floor, open at the top: its section square to x is 30 x 20
    // less the 26 x 18 opening = 132, so 10 mm along x adds 1320.
    let open = minus(&bx([0.0; 3], [40.0, 30.0, 20.0]), &bx([2.0, 2.0, 2.0], [36.0, 26.0, 20.0]));
    let before = volume(&open);
    let out = made(stretch(&open, [20.0, 0.0, 0.0], X, 10.0, false).unwrap());
    assert!(close(volume(&out), before + 1320.0, 1e-4), "{}", volume(&out));
    // A closed void 20 x 10 x 10 at x 10…30 inside a 40 x 20 x 20 block: 10 more at x = 20 adds
    // 10 × (400 - 100).
    let hollow = minus(&bx([0.0; 3], [40.0, 20.0, 20.0]), &bx([10.0, 5.0, 5.0], [20.0, 10.0, 10.0]));
    let out = made(stretch(&hollow, [20.0, 0.0, 0.0], X, 10.0, false).unwrap());
    assert!(close(volume(&out), 14000.0 + 3000.0, 1e-4), "{}", volume(&out));
}

#[test]
fn a_step_is_cut_beside_and_a_shrink_into_it_says_how_far_it_can_go() {
    let l = ell();
    let before = volume(&l);
    // At x = 30, past the step: the 20 x 10 slab's section.
    let out = made(stretch(&l, [30.0, 0.0, 0.0], X, 10.0, false).unwrap());
    assert!(close(volume(&out), before + 2000.0, 1e-4), "{}", volume(&out));
    // At x = 10, in the tall part: 20 x 20.
    let out = made(stretch(&l, [10.0, 0.0, 0.0], X, 10.0, false).unwrap());
    assert!(close(volume(&out), before + 4000.0, 1e-4), "{}", volume(&out));
    // From x = 15, 10 mm would take out the step at 20; up to it is 5.
    match stretch(&l, [15.0, 0.0, 0.0], X, -10.0, false).unwrap() {
        Err(Refused::Shrink { why: Refusal::Crosses { crossing: Crossing::Step, .. }, most }) => {
            assert!(most <= 5.0 + 1e-9 && most > 5.0 - 10.0 / 2048.0, "{most}");
        }
        other => panic!("{other:?}"),
    }
    let out = made(stretch(&l, [15.0, 0.0, 0.0], X, -4.0, false).unwrap());
    assert!(close(volume(&out), before - 1600.0, 1e-4), "{}", volume(&out));
}

#[test]
fn slopes_cones_balls_and_sideways_rounds_are_refused_by_name() {
    let turned = bx([-10.0, -5.0, 0.0], [20.0, 10.0, 10.0]);
    let turned = solidcraft_kernel::transform(&turned, Vec3::ZERO, Vec3::ZERO, Vec3::Z, PI / 6.0).unwrap();
    assert_eq!(crossing(&stretch(&turned, [0.0; 3], X, 5.0, false).unwrap()), Some(Crossing::SlopedFace));
    let r = stretch(&cone(10.0, 4.0, 20.0), [0.0, 0.0, 10.0], Z, 5.0, false).unwrap();
    assert_eq!(crossing(&r), Some(Crossing::CurvedFace), "{r:?}");
    let ball = solidcraft_kernel::sphere(Vec3::ZERO, 10.0).unwrap();
    assert_eq!(crossing(&stretch(&ball, [0.0; 3], X, 5.0, false).unwrap()), Some(Crossing::CurvedFace));
    assert_eq!(crossing(&stretch(&cyl([0.0; 3], 5.0, 20.0), [0.0, 0.0, 10.0], X, 5.0, false).unwrap()), Some(Crossing::SidewaysRound));
}

#[test]
fn rounds_along_the_direction_stretch_and_rounds_across_it_are_refused() {
    // The four edges along x rounded r 2: the section is 200 less 4 (4 - π).
    let block = bx([0.0; 3], [40.0, 20.0, 10.0]);
    let along: Vec<Vec3> = [[20.0, 0.0, 0.0], [20.0, 20.0, 0.0], [20.0, 0.0, 10.0], [20.0, 20.0, 10.0]].map(Vec3::from).to_vec();
    let rounded = solidcraft_kernel::fillet(&block, &along, 2.0).unwrap();
    let before = volume(&rounded);
    let section = 200.0 - 4.0 * (4.0 - PI);
    for d in [10.0, -10.0, 300.0] {
        let out = made(stretch(&rounded, [20.0, 0.0, 0.0], X, d, false).unwrap());
        assert!(close(volume(&out), before + section * d, 1e-3), "{d}: {}", volume(&out));
    }
    // Rounds on the far end's top and bottom edges (along y): a cut through them at x = 39 is
    // refused, the point named on the part; a cut at 20 moves them with the end.
    let ends: Vec<Vec3> = [[40.0, 10.0, 0.0], [40.0, 10.0, 10.0]].map(Vec3::from).to_vec();
    let rounded = solidcraft_kernel::fillet(&block, &ends, 2.0).unwrap();
    let r = stretch(&rounded, [39.0, 0.0, 0.0], X, 10.0, false).unwrap();
    assert_eq!(crossing(&r), Some(Crossing::SidewaysRound), "{r:?}");
    let out = made(stretch(&rounded, [20.0, 0.0, 0.0], X, 10.0, false).unwrap());
    assert!(close(bounds(&out).1[0], 50.0, 1e-6));
}

#[test]
fn bad_input_is_refused_and_nothing_to_do_changes_nothing() {
    let block = bx([0.0; 3], [40.0, 20.0, 10.0]);
    let refused = |at: [f64; 3], n: [f64; 3], d: f64| stretch(&block, at, n, d, false).unwrap().err();
    assert_eq!(refused([50.0, 0.0, 0.0], X, 5.0), Some(Refused::Stretch(Refusal::Misses)));
    assert_eq!(refused([0.0, 0.0, 0.0], X, 5.0), Some(Refused::Stretch(Refusal::Misses)));
    assert_eq!(refused([20.0, 0.0, 0.0], [0.0; 3], 5.0), Some(Refused::Stretch(Refusal::Argument)));
    assert_eq!(refused([f64::NAN, 0.0, 0.0], X, 5.0), Some(Refused::Stretch(Refusal::Argument)));
    assert_eq!(refused([20.0, 0.0, 0.0], X, f64::INFINITY), Some(Refused::Stretch(Refusal::Argument)));
    let same = made(stretch(&block, [20.0, 0.0, 0.0], X, 0.0, false).unwrap());
    assert!(close(volume(&same), 8000.0, 1e-6));
    // A cut within two microns of the side that stays leaves no band: refused, never a hang.
    assert_eq!(refused([1e-4, 0.0, 0.0], X, 5.0), Some(Refused::Stretch(Refusal::Misses)));
    let out = made(stretch(&block, [2e-3, 0.0, 0.0], X, 5.0, false).unwrap());
    assert!(close(bounds(&out).1[0], 45.0, 1e-6));
    // Under a micron a shrink is made; one leaving under a micron is too deep.
    let out = made(stretch(&block, [20.0, 0.0, 0.0], X, -5e-4, false).unwrap());
    assert!(close(bounds(&out).1[0], 40.0 - 5e-4, 1e-9));
    assert!(matches!(refused([20.0, 0.0, 0.0], X, -(20.0 - 1e-6)), Some(Refused::Stretch(Refusal::TooDeep { .. }))));
}

#[test]
fn three_axes_in_turn_and_a_long_stretch_stay_one_valid_solid() {
    let block = bx([0.0; 3], [40.0, 20.0, 10.0]);
    let a = made(stretch(&block, [20.0, 0.0, 0.0], X, 5.0, false).unwrap());
    let b = made(stretch(&a, [0.0, 10.0, 0.0], Y, 6.0, false).unwrap());
    let c = made(stretch(&b, [0.0, 0.0, 5.0], Z, 7.0, false).unwrap());
    assert!(close(volume(&c), 45.0 * 26.0 * 17.0, 1e-4), "{}", volume(&c));
    // 2000 mm on a 40 mm block: the band doubled, scaled once, one valid solid.
    let out = made(stretch(&block, [20.0, 0.0, 0.0], X, 2000.0, false).unwrap());
    assert!(close(bounds(&out).1[0], 2040.0, 1e-5) && close(volume(&out), 2040.0 * 200.0, 1e-3));
    solidcraft_kernel::check_kept(&out).unwrap();
    assert_eq!(solidcraft_kernel::measure(&out).unwrap().shells, 1);
}

#[test]
fn a_two_piece_body_moves_the_piece_past_the_cut_whole() {
    // Two blocks side by side, both crossed by the cut, stretch together.
    let two = union(&[&bx([0.0; 3], [40.0, 20.0, 10.0]), &bx([0.0, 40.0, 0.0], [40.0, 20.0, 10.0])]);
    let out = made(stretch(&two, [20.0, 0.0, 0.0], X, 10.0, false).unwrap());
    assert!(close(volume(&out), 20000.0, 1e-4) && close(bounds(&out).1[0], 50.0, 1e-6));
    // A second block wholly past the cut (x 50…90) moves 10 with the part ahead, once.
    let staggered = union(&[&bx([0.0; 3], [40.0, 20.0, 10.0]), &bx([50.0, 40.0, 0.0], [40.0, 20.0, 10.0])]);
    let out = made(stretch(&staggered, [20.0, 0.0, 0.0], X, 10.0, false).unwrap());
    assert!(close(volume(&out), 8000.0 + 2000.0 + 8000.0, 1e-4), "{}", volume(&out));
    assert!(close(bounds(&out).1[0], 100.0, 1e-6), "{:?}", bounds(&out));
}

/// A right triangle with legs of 20 along +X and +Y, drawn 10 up along +Z: its long side slopes
/// across both X and Y.
fn wedge() -> Body {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(0.0, 20.0)]);
    solidcraft_kernel::extrude(&plane, &[Region2 { outer, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap()
}

#[test]
fn a_straight_fill_lengthens_across_a_sloped_face_with_the_section_at_the_cut() {
    let w = wedge();
    assert_eq!(crossing(&stretch(&w, [0.0, 10.0, 0.0], Y, 10.0, false).unwrap()), Some(Crossing::SlopedFace));
    // The section at y = 10 is 10 wide and 10 high: the gap adds 100 mm² × 10 mm.
    let out = made(stretch(&w, [0.0, 10.0, 0.0], Y, 10.0, true).unwrap());
    let (min, max) = bounds(&out);
    assert!(close(max[1], 30.0, 1e-6) && close(min[1], 0.0, 1e-6) && close(max[0], 20.0, 1e-6), "{min:?} {max:?}");
    assert!(close(volume(&out), 2000.0 + 1000.0, 1e-6), "{}", volume(&out));
}

#[test]
fn a_straight_fill_shrinks_across_a_sloped_face_leaving_a_step() {
    // The slice from y = 5 to 10 holds ∫₅¹⁰ (20 − y) dy × 10 = 625 mm³.
    let out = made(stretch(&wedge(), [0.0, 5.0, 0.0], Y, -5.0, true).unwrap());
    let (_, max) = bounds(&out);
    assert!(close(max[1], 15.0, 1e-6), "{max:?}");
    assert!(close(volume(&out), 2000.0 - 625.0, 1e-6), "{}", volume(&out));
}

#[test]
fn a_straight_fill_draws_a_cone_on_straight_at_the_cut() {
    // The frustum is 7 across at z = 10: the gap adds a cylinder π · 7² × 5.
    let out = made(stretch(&cone(10.0, 4.0, 20.0), [0.0, 0.0, 10.0], Z, 5.0, true).unwrap());
    let want = 1040.0 * PI + 245.0 * PI;
    assert!(close(volume(&out), want, 1e-3), "{} {want}", volume(&out));
    assert!(close(bounds(&out).1[2], 25.0, 1e-6));
}

#[test]
fn a_straight_fill_keeps_the_band_where_the_body_is_a_prism() {
    // Where the body's own band builds, the straight fill makes the same part.
    let block = minus(&bx([0.0; 3], [40.0, 20.0, 10.0]), &cyl([10.0, 10.0, 0.0], 3.0, 10.0));
    let a = made(stretch(&block, [20.0, 0.0, 0.0], X, 15.0, false).unwrap());
    let b = made(stretch(&block, [20.0, 0.0, 0.0], X, 15.0, true).unwrap());
    assert!(close(volume(&a), volume(&b), 1e-9) && bounds(&a) == bounds(&b));
}
