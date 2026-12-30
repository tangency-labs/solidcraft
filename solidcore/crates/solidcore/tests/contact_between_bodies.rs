//! #3144: whether two bodies meet, decided by a certified bracket of their boundary distance
//! (`query::contact`), against closed forms: boxes touching on a face, apart by 1e-9,
//! overlapping in a face, an edge resting on a face, interpenetrating, one inside the other,
//! far apart; spheres apart and crossing; a cylinder crossing a box's face and one against a
//! side along a line; a peg through a hole that it clears.

#![allow(clippy::unwrap_used, clippy::panic, clippy::float_cmp)] // test

use solidcore::boolean::api_brep::boolean_difference;
use solidcore::geom::certified::Verdict;
use solidcore::kernel::{CancelToken, Kernel};
use solidcore::math::det;
use solidcore::primitive::api_primitives::{
    create_box, create_cylinder, create_cylinder_surface, create_planar_circle, create_plane,
    create_sphere, create_torus,
};
use solidcore::query::contact::{boundary_distance, interiors_disjoint, meets, penetration};
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::sheet::sheet_on;
use solidcore::{Brep, Point3};

fn k() -> Kernel {
    Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    }
}

fn cube(k: &mut Kernel, at: [f64; 3], size: f64) -> Brep {
    create_box(k, Point3::new(at[0], at[1], at[2]), size, size, size).unwrap()
}

/// `b` turned by `angle` about the x axis, then moved by `by`.
fn turned_about_x(k: &mut Kernel, b: &mut Brep, angle: f64, by: [f64; 3]) {
    let (c, s) = (det::cos(angle), det::sin(angle));
    // row vectors (`p' = p A + t`): A's rows are the images of x, y and z, t the fourth row
    let m = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, s, 0.0],
        [0.0, -s, c, 0.0],
        [by[0], by[1], by[2], 1.0],
    ];
    transform_matrix(k, b, &m, true).unwrap();
}

/// Asserts the verdict at `tol`, the bracket shown on failure.
fn verdict_is(k: &Kernel, a: &mut Brep, b: &mut Brep, tol: f64, want: Verdict) {
    let c = meets(k, a, b, tol).unwrap();
    assert!(c.lower <= c.upper, "{c:?}");
    assert_eq!(c.verdict, want, "at {tol}: {c:?}");
}

/// The bracket of the boundary distance, asserted to hold `exact`.
fn holds(k: &Kernel, a: &mut Brep, b: &mut Brep, exact: f64) {
    let c = boundary_distance(k, a, b, 1e-6).unwrap();
    assert_eq!(c.verdict, Verdict::Yes, "{c:?}");
    assert!(c.lower <= exact && exact <= c.upper, "{exact} not in {c:?}");
    assert!(c.upper - c.lower <= 1e-6 * c.upper.max(1.0), "{c:?}");
}

#[test]
fn boxes_touching_on_a_face_meet_at_any_tolerance() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    let mut b = cube(&mut k, [1.0, 0.0, 0.0], 1.0);
    let c = meets(&k, &mut a, &mut b, 1e-12).unwrap();
    assert_eq!(c.verdict, Verdict::Yes, "{c:?}");
    let [p, q] = c.witness.unwrap();
    assert!(
        p.distance(q) <= 1e-12 && (p.x - 1.0).abs() <= 1e-12,
        "{c:?}"
    );
}

#[test]
fn boxes_apart_by_a_nanometre_meet_only_at_a_tolerance_past_it() {
    let mut k = k();
    // the gap as the doubles have it
    let gap = (1.0 + 1e-9) - 1.0;
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    let mut b = cube(&mut k, [1.0 + 1e-9, 0.0, 0.0], 1.0);
    verdict_is(&k, &mut a, &mut b, 1e-8, Verdict::Yes);
    verdict_is(&k, &mut a, &mut b, 1e-10, Verdict::No);
    holds(&k, &mut a, &mut b, gap);
}

#[test]
fn boxes_overlapping_in_a_face_meet() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    let mut b = cube(&mut k, [1.0, 0.5, 0.5], 1.0);
    verdict_is(&k, &mut a, &mut b, 1e-12, Verdict::Yes);
}

#[test]
fn an_edge_resting_on_a_face_meets_it() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    // a cube centred on the x axis, turned 45 degrees about it (either way: it is square), is
    // a diamond whose lowest edge is at z = -sqrt(2)/2; moved onto a's top face
    let mut b = cube(&mut k, [0.0, -0.5, -0.5], 1.0);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    turned_about_x(
        &mut k,
        &mut b,
        std::f64::consts::FRAC_PI_4,
        [0.0, 0.5, 1.0 + half],
    );
    let c = meets(&k, &mut a, &mut b, 1e-12).unwrap();
    assert_eq!(c.verdict, Verdict::Yes, "{c:?}");
    let [p, _] = c.witness.unwrap();
    assert!((p.z - 1.0).abs() <= 1e-9, "{c:?}");
}

#[test]
fn interpenetrating_boxes_meet() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    let mut b = cube(&mut k, [0.5; 3], 1.0);
    verdict_is(&k, &mut a, &mut b, 1e-12, Verdict::Yes);
}

#[test]
fn a_box_inside_another_meets_it_and_their_walls_are_one_apart() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 3.0);
    let mut b = cube(&mut k, [1.0; 3], 1.0);
    verdict_is(&k, &mut a, &mut b, 1e-3, Verdict::Yes);
    verdict_is(&k, &mut b, &mut a, 1e-3, Verdict::Yes);
    holds(&k, &mut a, &mut b, 1.0);
}

#[test]
fn boxes_far_apart_do_not_meet_and_their_gap_is_bracketed() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    let mut b = cube(&mut k, [5.0, 0.0, 0.0], 1.0);
    verdict_is(&k, &mut a, &mut b, 0.1, Verdict::No);
    holds(&k, &mut a, &mut b, 4.0);
}

#[test]
fn spheres_apart_are_their_centres_gap_less_their_radii() {
    let mut k = k();
    let mut a = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0).unwrap();
    let mut b = create_sphere(&mut k, Point3::new(3.0, 0.0, 0.0), 1.0).unwrap();
    verdict_is(&k, &mut a, &mut b, 0.5, Verdict::No);
    verdict_is(&k, &mut a, &mut b, 2.0, Verdict::Yes);
    holds(&k, &mut a, &mut b, 1.0);
}

#[test]
fn crossing_spheres_meet_where_their_surfaces_cross() {
    let mut k = k();
    let mut a = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0).unwrap();
    let mut b = create_sphere(&mut k, Point3::new(1.5, 0.0, 0.0), 1.0).unwrap();
    let c = meets(&k, &mut a, &mut b, 1e-9).unwrap();
    assert_eq!(c.verdict, Verdict::Yes, "{c:?}");
    // the witness is on the circle where they cross: x = 0.75, |p| = 1
    let [p, _] = c.witness.unwrap();
    assert!((p.x - 0.75).abs() <= 1e-6, "{c:?}");
}

#[test]
fn a_cylinder_crossing_a_box_face_meets_the_box() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    let mut b = create_cylinder(&mut k, Point3::new(0.5, 0.5, 0.5), 0.3, 1.0).unwrap();
    verdict_is(&k, &mut a, &mut b, 1e-9, Verdict::Yes);
}

/// A cylinder touching a box side along a line meets it; moved 0.25 off, its bracket holds
/// 0.25 and the verdicts either side of it are exact.
///
/// The bracket is not 1e-6 wide here: trimmed rim pieces stall `lower` at 0.25 - 0.0013 (the
/// end caps' pieces at the rim straddle the circular trim, and each hull carries a sliver of
/// the cap's plane outside the disk toward the box; their subdivision runs out of pairs
/// first). The bracket contains the truth; verdicts outside [0.2487, 0.25] are exact. The
/// width asserted is what the pair budget certifies, not a target.
#[test]
fn a_cylinder_against_a_box_side_meets_it_along_a_line() {
    let mut k = k();
    let mut a = cube(&mut k, [0.0; 3], 1.0);
    let mut b = create_cylinder(&mut k, Point3::new(1.5, 0.5, 0.0), 0.5, 1.0).unwrap();
    verdict_is(&k, &mut a, &mut b, 1e-9, Verdict::Yes);
    let mut far = create_cylinder(&mut k, Point3::new(1.75, 0.5, 0.0), 0.5, 1.0).unwrap();
    verdict_is(&k, &mut a, &mut far, 0.24, Verdict::No);
    verdict_is(&k, &mut a, &mut far, 0.26, Verdict::Yes);
    let c = boundary_distance(&k, &mut a, &mut far, 1e-6).unwrap();
    assert!(c.lower <= 0.25 && 0.25 <= c.upper, "{c:?}");
    assert!(c.lower >= 0.2487 && c.upper - 0.25 <= 1e-12, "{c:?}");
}

#[test]
fn a_peg_through_a_hole_it_clears_does_not_meet_the_plate() {
    let mut k = k();
    // a 4 x 4 x 1 plate with a hole of radius 1 through its middle, and a peg of radius 0.75
    // down the hole's axis: the peg clears the hole's wall by 0.25
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 4.0, 4.0, 1.0).unwrap();
    let hole = create_cylinder(&mut k, Point3::new(2.0, 2.0, -1.0), 1.0, 3.0).unwrap();
    let mut plate = boolean_difference(&mut k, plate, hole).unwrap();
    let mut peg = create_cylinder(&mut k, Point3::new(2.0, 2.0, -2.0), 0.75, 5.0).unwrap();
    verdict_is(&k, &mut plate, &mut peg, 0.1, Verdict::No);
    // the wall runs round the peg at 0.25 all the way, nearest everywhere: the pieces close
    // in on that gap only as they shrink each way, so a 1e-6 bracket lies past the pair
    // limit; a coarse one does not
    let c = boundary_distance(&k, &mut plate, &mut peg, 0.1).unwrap();
    assert_eq!(c.verdict, Verdict::Yes, "{c:?}");
    assert!(c.lower <= 0.25 && 0.25 <= c.upper, "{c:?}");
}

#[test]
fn a_centred_shaft_with_a_small_gap_is_apart_before_the_pair_limit() {
    let mut k = k();
    // a shaft of radius 5 through a sleeve bored to 5.01: a gap of 0.2 % of the radius all
    // round, a normal running fit (#34448)
    let sleeve = create_cylinder(&mut k, Point3::ZERO, 8.0, 20.0).unwrap();
    let bore = create_cylinder(&mut k, Point3::new(0.0, 0.0, -1.0), 5.01, 22.0).unwrap();
    let mut sleeve = boolean_difference(&mut k, sleeve, bore).unwrap();
    let mut shaft = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 5.0, 30.0).unwrap();
    let count = CancelToken::after_polls(u64::MAX);
    k.set_cancel_token(count.clone());
    verdict_is(&k, &mut shaft, &mut sleeve, 1e-3, Verdict::No);
    // the radial gap is tried after the first 512 pairs, not once the 262144 are used up
    let polls = count.polls().unwrap();
    assert!(polls < 1 << 16, "{polls} polls");
}

/// An open tube about the z axis moved by `x`, from `z` up by `height`: one face, no material.
fn tube(k: &mut Kernel, x: f64, z: f64, radius: f64, height: f64) -> Brep {
    let wall = create_cylinder_surface(k, Point3::new(x, 0.0, z), radius, height).unwrap();
    let (b, _) = sheet_on(k, Surface::from(wall), 1e-6).unwrap();
    assert_eq!((b.regions().len(), b.face_list().len()), (1, 1));
    b
}

/// A sleeve about the z axis, 20 high and 8 in radius, bored through at radius `bore`.
fn sleeve(k: &mut Kernel, bore: f64) -> Brep {
    let body = create_cylinder(k, Point3::ZERO, 8.0, 20.0).unwrap();
    let bore = create_cylinder(k, Point3::new(0.0, 0.0, -1.0), bore, 22.0).unwrap();
    boolean_difference(k, body, bore).unwrap()
}

/// Asserts that `a` and `b` are proved apart at 1e-3, in either order, well before the pair
/// limit.
fn apart_before_the_pair_limit(k: &mut Kernel, a: &mut Brep, b: &mut Brep) {
    for swap in [false, true] {
        let count = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(count.clone());
        let (first, second) = if swap {
            (&mut *b, &mut *a)
        } else {
            (&mut *a, &mut *b)
        };
        verdict_is(k, first, second, 1e-3, Verdict::No);
        let polls = count.polls().unwrap();
        assert!(polls < 1 << 16, "{polls} polls, swapped: {swap}");
    }
}

/// Asserts that `a` and `b` are proved apart at 1e-3 after the first pairs, in either order:
/// the pairs of the gaps here take 10 to 40 times as many polls as this allows.
fn apart_by_the_radial_gap(k: &mut Kernel, a: &mut Brep, b: &mut Brep) {
    for swap in [false, true] {
        let count = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(count.clone());
        let (first, second) = if swap {
            (&mut *b, &mut *a)
        } else {
            (&mut *a, &mut *b)
        };
        verdict_is(k, first, second, 1e-3, Verdict::No);
        let polls = count.polls().unwrap();
        assert!(polls < 1 << 12, "{polls} polls, swapped: {swap}");
    }
}

/// #41980: a ring of radius 10 and tube radius 2, whose hole has a radius of 8 and which reaches
/// out to 12, clears a pin and a bore by 0.002 to 0.01 all round; a ball of radius 5 clears its
/// tube by 0.01.
#[test]
fn a_ring_or_a_ball_with_a_small_gap_is_apart_after_the_first_pairs() {
    let mut k = k();
    for gap in [0.01, 0.002] {
        let mut ring = create_torus(&mut k, Point3::ZERO, 10.0, 2.0).unwrap();
        let mut pin =
            create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 8.0 - gap, 10.0).unwrap();
        apart_by_the_radial_gap(&mut k, &mut ring, &mut pin);
        let body = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 15.0, 10.0).unwrap();
        let bore = create_cylinder(&mut k, Point3::new(0.0, 0.0, -6.0), 12.0 + gap, 12.0).unwrap();
        let mut housing = boolean_difference(&mut k, body, bore).unwrap();
        apart_by_the_radial_gap(&mut k, &mut ring, &mut housing);
    }
    // tilted by 0.02, its middle circle comes to 10 cos(0.02) = 9.998 from the pin's axis
    let mut ring = create_torus(&mut k, Point3::ZERO, 10.0, 2.0).unwrap();
    turned_about_x(&mut k, &mut ring, 0.02, [0.0; 3]);
    let mut pin = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 7.99, 10.0).unwrap();
    apart_by_the_radial_gap(&mut k, &mut ring, &mut pin);
    let mut ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 10.0), 5.0).unwrap();
    let mut tube = sleeve(&mut k, 5.01);
    apart_by_the_radial_gap(&mut k, &mut ball, &mut tube);
}

/// #41980: a ring moved aside or tilted meets the pin it no longer clears, and one that still
/// clears it by more than the tolerance does not. Moved by `x`, the ring's hole (radius 8) comes
/// to `8 - x - 7.9` from the pin of radius 7.9.
#[test]
fn a_ring_off_its_pins_axis_is_measured_where_it_is_nearest() {
    let mut k = k();
    for (x, tilt, want) in [
        (0.09, 0.0, Verdict::No),
        (0.0995, 0.0, Verdict::Yes),
        (0.12, 0.0, Verdict::Yes),
        (0.0, 0.005, Verdict::No),
        (0.0, 0.2, Verdict::Yes),
    ] {
        let mut pin = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 7.9, 10.0).unwrap();
        let mut ring = create_torus(&mut k, Point3::ZERO, 10.0, 2.0).unwrap();
        turned_about_x(&mut k, &mut ring, tilt, [x, 0.0, 0.0]);
        verdict_is(&k, &mut ring, &mut pin, 1e-3, want);
        verdict_is(&k, &mut pin, &mut ring, 1e-3, want);
    }
}

/// #41980: a ring on a pin of its hole's own radius touches it and shares no material with it.
#[test]
fn a_ring_that_fits_its_pin_exactly_shares_no_material_with_it() {
    let mut k = k();
    let mut pin = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 8.0, 10.0).unwrap();
    let mut ring = create_torus(&mut k, Point3::ZERO, 10.0, 2.0).unwrap();
    verdict_is(&k, &mut ring, &mut pin, 1e-6, Verdict::Yes);
    let shared = interiors_disjoint(&k, &mut ring, &mut pin).unwrap();
    assert_eq!(shared, Verdict::Yes);
    // an overlap is never called none, however thin
    for thicker in [0.01, 1e-7, 1e-10, 1e-12] {
        let at = Point3::new(0.0, 0.0, -5.0);
        let mut thicker = create_cylinder(&mut k, at, 8.0 + thicker, 10.0).unwrap();
        let shared = interiors_disjoint(&k, &mut ring, &mut thicker).unwrap();
        assert_ne!(shared, Verdict::Yes);
        let shared = interiors_disjoint(&k, &mut thicker, &mut ring).unwrap();
        assert_ne!(shared, Verdict::Yes);
    }
}

/// The same from the inside: a ball in a tube bored to its own radius, and to a hair less.
#[test]
fn a_ball_that_fits_its_tube_exactly_shares_no_material_with_it() {
    let mut k = k();
    for (less, apart) in [(0.0, true), (1e-12, false), (1e-10, false), (1e-7, false)] {
        let mut ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 10.0), 5.0).unwrap();
        let mut tube = sleeve(&mut k, 5.0 - less);
        let shared = interiors_disjoint(&k, &mut ball, &mut tube).unwrap();
        assert_eq!(shared == Verdict::Yes, apart, "{less} less: {shared:?}");
    }
}

#[test]
fn an_open_tube_with_a_small_gap_is_apart_before_the_pair_limit() {
    for (gap, x) in [(0.25, 0.0), (0.05, 0.0), (0.0125, 0.0), (0.05, 0.02)] {
        let mut k = k();
        let mut shaft = tube(&mut k, x, -5.0, 5.0, 30.0);
        let mut sleeve = sleeve(&mut k, 5.0 + gap);
        apart_before_the_pair_limit(&mut k, &mut shaft, &mut sleeve);
    }
    // the open tube as the outer body, about a solid shaft and about another open tube
    let mut k = k();
    let mut outer = tube(&mut k, 0.0, 0.0, 5.0125, 20.0);
    let mut shaft = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 5.0, 30.0).unwrap();
    apart_before_the_pair_limit(&mut k, &mut shaft, &mut outer);
    let mut inner = tube(&mut k, 0.0, -5.0, 5.0, 30.0);
    apart_before_the_pair_limit(&mut k, &mut inner, &mut outer);
}

#[test]
fn an_open_surface_that_reaches_the_sleeve_meets_it() {
    let mut k = k();
    // on the bore's wall all round, and moved aside until it crosses the wall
    let mut flush = tube(&mut k, 0.0, -5.0, 5.0, 30.0);
    let mut fitted = sleeve(&mut k, 5.0);
    verdict_is(&k, &mut flush, &mut fitted, 1e-3, Verdict::Yes);
    let mut crossing = tube(&mut k, 1.0, -5.0, 5.0, 30.0);
    let mut loose = sleeve(&mut k, 5.05);
    verdict_is(&k, &mut crossing, &mut loose, 1e-3, Verdict::Yes);
    // flat across the bore half way up: a strip partly inside the bore's cylinder, a disc
    // whose rim alone passes it, and a disc that stays clear of the wall: no contact is
    // reported for that one, though the search ends undecided
    let mid = Point3::new(0.0, 0.0, 10.0);
    let mut strip = create_plane(&mut k, mid, 12.0, 2.0).unwrap();
    verdict_is(&k, &mut strip, &mut loose, 1e-3, Verdict::Yes);
    let mut wide = create_planar_circle(&mut k, mid, 5.2).unwrap();
    verdict_is(&k, &mut wide, &mut loose, 1e-3, Verdict::Yes);
    let mut clear = create_planar_circle(&mut k, mid, 4.9).unwrap();
    let c = meets(&k, &mut clear, &mut loose, 1e-3).unwrap();
    assert_ne!(c.verdict, Verdict::Yes, "{c:?}");
}

#[test]
fn an_open_tube_inside_a_solids_material_is_not_apart() {
    let mut k = k();
    // no wall is nearer than 3
    let mut rod = create_cylinder(&mut k, Point3::ZERO, 8.0, 20.0).unwrap();
    let mut held = tube(&mut k, 0.0, 5.0, 5.0, 10.0);
    verdict_is(&k, &mut held, &mut rod, 1e-3, Verdict::Yes);
    // in the sleeve's wall, 0.05 outside its bore: a radial gap to the bore, but in material
    let mut sleeve = sleeve(&mut k, 4.95);
    let c = meets(&k, &mut held, &mut sleeve, 1e-3).unwrap();
    assert_ne!(c.verdict, Verdict::No, "{c:?}");
}

#[test]
fn cube_penetration_stays_in_its_bracket_after_turning() {
    const TOL: f64 = 0.001;
    for (angle, shift) in [
        (0.0, [10.0, 20.0, 30.0]),
        (std::f64::consts::FRAC_PI_4, [10.0, 20.0, 30.0]),
        (0.0, [1e12, 0.0, 0.0]),
        (0.0, [0.0, 1e12, 0.0]),
    ] {
        let mut k = k();
        for (y, exact) in [(12.0, 0.0), (10.0, 0.0), (8.0, 2.0), (0.0, 0.0)] {
            let mut a = cube(&mut k, [0.0; 3], 10.0);
            let mut b = cube(&mut k, [0.0, y, 0.0], 10.0);
            for body in [&mut a, &mut b] {
                turned_about_x(&mut k, body, angle, shift);
                assert_eq!(body.face_list().len(), 6);
                assert_eq!(body.edge_list().len(), 12);
                assert_eq!(body.vertex_list().len(), 8);
                assert_eq!(body.shells().len(), 2);
            }
            let (lower, upper) = penetration(&mut k, &a, &b, TOL).unwrap();
            assert!(
                lower <= exact && exact <= upper,
                "{angle} rad, {y} mm at {shift:?}: [{lower}, {upper}]"
            );
            if exact == 0.0 {
                assert!(
                    upper <= TOL,
                    "{angle} rad, {y} mm at {shift:?}: [{lower}, {upper}]"
                );
            } else {
                assert!(
                    upper <= lower + TOL / 8.0,
                    "{angle} rad, {y} mm at {shift:?}: [{lower}, {upper}]"
                );
            }
        }
    }
}

#[test]
fn boundary_depth_honours_the_kernel_work_poll() {
    let mut k = k();
    let a = cube(&mut k, [0.0; 3], 10.0);
    let b = cube(&mut k, [0.0, 8.0, 0.0], 10.0);
    k.set_cancel_token(CancelToken::after_polls(32));
    let error = penetration(&mut k, &a, &b, 0.001).unwrap_err();
    assert!(error.is_cancelled(), "{error}");
}

#[test]
fn a_contained_cube_reaches_four_mm_inside_the_outer_boundary() {
    let mut k = k();
    let outer = cube(&mut k, [0.0; 3], 10.0);
    let inner = cube(&mut k, [4.0; 3], 2.0);
    let (lower, upper) = penetration(&mut k, &outer, &inner, 0.001).unwrap();
    assert!(lower <= 4.0 && 4.0 <= upper, "[{lower}, {upper}]");
    assert!(upper <= lower + 0.000125, "[{lower}, {upper}]");
}

#[test]
fn spherical_contact_encloses_the_depth_at_the_threshold() {
    let mut k = k();
    let a = create_sphere(&mut k, Point3::ZERO, 1.0).unwrap();
    let b = create_sphere(&mut k, Point3::new(1.875, 0.0, 0.0), 1.0).unwrap();
    for body in [&a, &b] {
        assert_eq!(body.face_list().len(), 1);
        assert!(body.face_list().iter().all(|face| {
            let face = body.face(*face).unwrap();
            matches!(
                face.surface.as_ref().unwrap().kind(),
                solidcore::surface::surface::SurfaceKind::Sphere(_)
            )
        }));
    }
    // Along their line of centres the two unit balls overlap by exactly 1/8.
    let exact = 0.125;
    let (lower, upper) = penetration(&mut k, &a, &b, exact).unwrap();
    assert!(lower <= exact && exact <= upper, "[{lower}, {upper}]");
    assert!(upper - lower <= exact / 8.0, "[{lower}, {upper}]");
}

#[test]
fn coaxial_contact_encloses_the_clearance_of_the_inner_wall() {
    let mut k = k();
    let inner = create_cylinder(&mut k, Point3::ZERO, 3.0, 20.0).unwrap();
    let outer = create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0).unwrap();
    for body in [&inner, &outer] {
        assert_eq!(body.face_list().len(), 3);
        assert_eq!(body.edge_list().len(), 3);
        assert_eq!(body.vertex_list().len(), 2);
        assert_eq!(body.shells().len(), 2);
    }
    // The inner wall is 2 mm inside the outer one in the middle of the cylinders,
    // where neither cap is closer. No point of either boundary penetrates deeper.
    let (lower, upper) = penetration(&mut k, &inner, &outer, 0.001).unwrap();
    assert!(lower <= 2.0 && 2.0 <= upper, "[{lower}, {upper}]");
    assert!(upper <= lower + 0.000125, "[{lower}, {upper}]");
}
