//! Contact between bodies on closed forms: meets, meets against several, the boundary
//! distance, and the refusals.
#![allow(clippy::unwrap_used)]

use solidcore_ops::session;
use solidcore_ops::{make_box, make_sphere, Error};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

#[test]
fn boxes_sharing_a_face_meet() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let b = make_box([1.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    assert!(a.meets(&b, 1e-6).unwrap());
    assert!(b.meets(&a, 1e-6).unwrap());
}

#[test]
fn boxes_one_apart_do_not_meet_and_their_distance_is_one() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let b = make_box([2.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    assert!(!a.meets(&b, 1e-3).unwrap());
    let g = a.boundary_distance(&b, 1e-9).unwrap();
    assert!(g.lower <= 1.0 && 1.0 <= g.upper, "{g:?}");
    assert!(g.upper - g.lower <= 1e-9 * g.upper.max(1.0), "{g:?}");
    let [p, q] = g.witness.unwrap();
    assert!(
        (p[0] - 1.0).abs() <= 1e-12 && (q[0] - 2.0).abs() <= 1e-12,
        "{g:?}"
    );
}

#[test]
fn a_body_meets_itself_and_one_it_encloses() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [3.0, 3.0, 3.0]).unwrap();
    let inner = make_box([1.0, 1.0, 1.0], [1.0, 1.0, 1.0]).unwrap();
    assert!(a.meets(&a, 1e-6).unwrap());
    assert!(a.meets(&inner, 1e-6).unwrap());
    assert!(inner.meets(&a, 1e-6).unwrap());
    // neither body changes
    assert_eq!(a.counts().unwrap(), [6, 12, 8]);
    assert_eq!(inner.counts().unwrap(), [6, 12, 8]);
}

#[test]
fn meets_each_answers_each_with_its_own_tolerance() {
    all_fixes();
    let a = make_sphere([0.0, 0.0, 0.0], 1.0).unwrap();
    let touching = make_box([1.0, -1.0, -1.0], [1.0, 2.0, 2.0]).unwrap();
    let near = make_sphere([2.5, 0.0, 0.0], 1.0).unwrap(); // 0.5 apart
    let far = make_box([5.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let got = a
        .meets_each(&[(&touching, 1e-6), (&near, 0.1), (&near, 0.6), (&far, 1.0)])
        .unwrap();
    assert_eq!(got, vec![true, false, true, false]);
}

/// The refusal is the kernel's own bracket: a tolerance equal to a gap the kernel brackets
/// to its rounding is inside the bracket, and neither answer is given.
#[test]
fn a_tolerance_inside_the_bracket_is_refused_with_it() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let b = make_box([2.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let far = make_box([5.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    match a.meets(&b, 1.0) {
        Err(Error::ContactUndecided {
            other: 0,
            lower,
            upper,
        }) => assert!(lower <= 1.0 && 1.0 <= upper, "[{lower}, {upper}]"),
        r => panic!("{r:?}"),
    }
    match a.meets_each(&[(&far, 1e-3), (&b, 1.0)]) {
        Err(Error::ContactUndecided { other: 1, .. }) => {}
        r => panic!("{r:?}"),
    }
}

#[test]
fn a_tolerance_or_width_not_finite_and_positive_is_refused() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let b = make_box([2.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let refused = |e: Error| matches!(e, Error::Refused { reason, .. } if !reason.is_empty());
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let e = a.meets(&b, bad).unwrap_err();
        assert!(refused(e.clone()), "{bad}: {e:?}");
        let e = a.boundary_distance(&b, bad).unwrap_err();
        assert!(refused(e.clone()), "{bad}: {e:?}");
    }
}

/// Two rings round one axis, apart: the inner one stands 0..10 and the outer one 0..5, so every
/// sample the containment test took at a piece's centre lay level with the outer ring's top or
/// bottom (whose untrimmed plane runs through the hole) or in the hole of an annular face, and
/// neither ring was proved outside the other. The centres of a piece's quarters decide it.
#[test]
fn nested_rings_level_with_each_other_do_not_meet() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_cylinder, BooleanOp};
    all_fixes();
    let ring = |r0: f64, r1: f64, h: f64| {
        let outer = make_cylinder([0.0, 0.0, 0.0], r1, h).unwrap();
        let hole = make_cylinder([0.0, 0.0, -1.0], r0, h + 2.0).unwrap();
        boolean(outer, hole, BooleanOp::Subtract).unwrap().unwrap()
    };
    let inner = ring(20.0, 25.0, 10.0);
    let outer = ring(60.0, 62.0, 5.0);
    assert!(!inner.meets(&outer, 0.035).unwrap());
    assert!(!outer.meets(&inner, 0.035).unwrap());
}

#[test]
fn a_pin_inside_a_through_bore_only_meets_the_ring_within_reach() {
    use solidcore_ops::{boolean::boolean, make_cylinder, BooleanOp};

    all_fixes();
    let outer = make_cylinder([0.0; 3], 6.0, 4.5).unwrap();
    let cutter = make_cylinder([0.0, 0.0, -1.0], 4.25, 7.0).unwrap();
    let ring = boolean(outer, cutter, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let pin = make_cylinder([0.0, 0.0, 1.5], 4.0, 3.0).unwrap();

    // The top faces share a plane, but the rims are 4.25 - 4.0 = 0.25 apart.
    assert!(!ring.meets(&pin, 0.003).unwrap());
    assert!(!pin.meets(&ring, 0.003).unwrap());
    assert!(ring.meets(&pin, 0.26).unwrap());

    // A pin shifted by the clearance touches the wall.
    let tangent = make_cylinder([0.25, 0.0, 1.5], 4.0, 3.0).unwrap();
    assert!(ring.meets(&tangent, 0.003).unwrap());
}
