//! Walls cut back to the line touching both (`prism::bridge`): two rounds, rounds of different
//! radius and apart, a corner beside a round or crossing it, a face below the line, each filled flat
//! (`prism::fill`) to its closed-form area; and the refusals.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcore::error::{Bound, Reason};
use solidcore::math::det;
use solidcore::math::{Point2, Vec2};
use solidcore::prism::bridge::{bridge, Bridge};
use solidcore::prism::fill::{fill, Channel, Contour, FillFailure, FillOptions};
use solidcore::prism::profile::Seg2;
use solidcore::{Kernel, SolidError};

const UP: Vec2 = Vec2::new(0.0, 1.0);

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

/// A whole circle as one arc.
fn round(x: f64, y: f64, r: f64) -> Seg2 {
    Seg2::Arc {
        center: p(x, y),
        radius: r,
        start: 0.0,
        sweep: TAU,
    }
}

fn near(a: Point2, b: Point2) -> bool {
    a.distance(b) < 1e-9
}

/// The flat fill between the bridged walls: its area.
fn filled(b: &Bridge) -> f64 {
    let channel = Channel {
        left: b.left.clone(),
        right: b.right.clone(),
        depth_normal: None,
    };
    let options = FillOptions {
        face: Contour::Flat,
        second_face: None,
        depth: None,
        run_out: None,
    };
    let f = fill(&Kernel::default(), &channel, &options).unwrap();
    f.region.signed_area().unwrap().value
}

/// Two rods of radius 5 touching: the line y = 5 touches both at their tops, each wall the
/// quarter circle from there down to where they touch; the flare is the 10 × 5 rectangle less
/// two quarter discs.
#[test]
fn two_rounds_touching_are_bridged_at_their_tops_and_meet_at_the_root() {
    let b = bridge(
        &Kernel::default(),
        &round(-5.0, 0.0, 5.0),
        &round(5.0, 0.0, 5.0),
        UP,
        0.0,
    )
    .unwrap();
    assert!(
        near(b.toes[0], p(-5.0, 5.0)) && near(b.toes[1], p(5.0, 5.0)),
        "{:?}",
        b.toes
    );
    assert!(near(b.normal, UP) && (b.depth - 5.0).abs() < 1e-9, "{b:?}");
    let ends = |w: &[Seg2]| (w[0].start(), w[w.len() - 1].end());
    assert_eq!(b.left.len(), 1);
    assert!(
        near(ends(&b.left).1, p(0.0, 0.0)) && near(ends(&b.right).1, p(0.0, 0.0)),
        "{b:?}"
    );
    let want = 50.0 - 2.0 * 25.0 * PI / 4.0;
    assert!((filled(&b) - want).abs() < 1e-6, "{} != {want}", filled(&b));
    // the other side: the flare below, its line y = -5
    let under = bridge(
        &Kernel::default(),
        &round(5.0, 0.0, 5.0),
        &round(-5.0, 0.0, 5.0),
        -UP,
        0.0,
    )
    .unwrap();
    assert!(
        near(under.toes[0], p(5.0, -5.0)) && near(under.toes[1], p(-5.0, -5.0)),
        "{:?}",
        under.toes
    );
}

/// Rods of radius 6 at (-6, 0) and 4 at (4, -2), 0.198 apart: the line touches each where its
/// normal points out of both, square to it; each wall ends at its own nearest point (open).
#[test]
fn rounds_of_different_radius_apart_are_bridged_on_a_slanting_line() {
    let (c, k) = (p(-6.0, 0.0), p(4.0, -2.0));
    let b = bridge(
        &Kernel::default(),
        &round(c.x, c.y, 6.0),
        &round(k.x, k.y, 4.0),
        UP,
        0.0,
    )
    .unwrap();
    let n = b.normal;
    assert!(
        (n.length() - 1.0).abs() < 1e-12 && n.y > 0.0 && n.x > 0.0,
        "{n:?}"
    );
    // the toes on their circles, each square to the line
    assert!(
        near(b.toes[0], c + n * 6.0) && near(b.toes[1], k + n * 4.0),
        "{b:?}"
    );
    assert!((n.dot(b.toes[0]) - n.dot(b.toes[1])).abs() < 1e-9);
    // apart: each wall ends at its circle's point towards the other centre
    let u = (k - c) * (1.0 / (k - c).length());
    let (lr, rr) = (
        b.left[b.left.len() - 1].end(),
        b.right[b.right.len() - 1].end(),
    );
    assert!(
        near(lr, c + u * 6.0) && near(rr, k - u * 4.0),
        "{lr:?} {rr:?}"
    );
    assert!(filled(&b) > 0.0);
}

/// A plate's square end, x = 0 from its corner (0, 6) down to -8, beside a rod of radius 6 at
/// (6, 0) touching it at (0, 0): the line runs from the corner touching the rod; the plate's wall
/// is the end from the corner down to the root, the rod's the arc from its toe to the root.
/// Filled: the triangle-like flare between, 6 × 6 less what the rod takes of the square's
/// corner beyond the line, checked against the closed form.
#[test]
fn a_corner_beside_a_round_is_bridged_from_the_corner() {
    let end = Seg2::Line {
        a: p(0.0, 6.0),
        b: p(0.0, -8.0),
    };
    let b = bridge(&Kernel::default(), &end, &round(6.0, 0.0, 6.0), UP, 0.0).unwrap();
    assert!(
        near(b.toes[0], p(0.0, 6.0)) && near(b.toes[1], p(6.0, 6.0)),
        "{:?}",
        b.toes
    );
    assert!(
        matches!(b.left[..], [Seg2::Line { a, b: e }] if near(a, p(0.0, 6.0)) && near(e, p(0.0, 0.0))),
        "{b:?}"
    );
    // the square 6 × 6 less the rod's quarter disc
    let want = 36.0 - 36.0 * PI / 4.0;
    assert!((filled(&b) - want).abs() < 1e-6, "{} != {want}", filled(&b));
}

/// The same plate end beside a rod of radius 6 at (3, 0), which it crosses at (0, ±√27): the
/// walls meet at the crossing nearest the line, (0, √27), not at the line's point nearest the
/// centre; either order. Filled: the 3 × 6 strip under y = 6 less the disc's part in it.
#[test]
fn a_corner_crossing_a_round_is_bridged_down_to_the_crossing_nearest_the_line() {
    let end = Seg2::Line {
        a: p(0.0, 6.0),
        b: p(0.0, -8.0),
    };
    let rod = round(3.0, 0.0, 6.0);
    let root = p(0.0, 27f64.sqrt());
    let k = Kernel::default();
    let b = bridge(&k, &end, &rod, UP, 0.0).unwrap();
    assert!(
        near(b.toes[0], p(0.0, 6.0)) && near(b.toes[1], p(3.0, 6.0)),
        "{:?}",
        b.toes
    );
    assert!(
        matches!(b.left[..], [Seg2::Line { a, b: e }] if near(a, p(0.0, 6.0)) && near(e, root)),
        "{b:?}"
    );
    assert!(near(b.right[b.right.len() - 1].end(), root), "{b:?}");
    assert!((b.depth - (6.0 - root.y)).abs() < 1e-9, "{b:?}");
    // ∫ (6 - sqrt(36 - u²)) du from u = -3 to 0
    let under = 3.0 * 27f64.sqrt() / 2.0 + 18.0 * det::asin(0.5);
    let want = 18.0 - under;
    assert!((filled(&b) - want).abs() < 1e-6, "{} != {want}", filled(&b));
    let swapped = bridge(&k, &rod, &end, UP, 0.0).unwrap();
    assert!(
        near(swapped.left[swapped.left.len() - 1].end(), root)
            && near(swapped.right[swapped.right.len() - 1].end(), root),
        "{swapped:?}"
    );
}

/// The face 1 below the line touching two rods of radius 5: each wall cut where it crosses
/// y = 4 on the root's side, at x = ∓2; the fill is the part under y = 4.
#[test]
fn a_face_below_the_line_cuts_the_walls_where_they_cross_it() {
    let b = bridge(
        &Kernel::default(),
        &round(-5.0, 0.0, 5.0),
        &round(5.0, 0.0, 5.0),
        UP,
        1.0,
    )
    .unwrap();
    assert!(
        near(b.toes[0], p(-2.0, 4.0)) && near(b.toes[1], p(2.0, 4.0)),
        "{:?}",
        b.toes
    );
    // under y = 4 between the circles: ∫ 2 (5 - sqrt(25 - y²)) dy from 0 to 4
    let segment = |y: f64| y * (25.0 - y * y).sqrt() / 2.0 + 12.5 * det::asin(y / 5.0);
    let want = 2.0 * (5.0 * 4.0 - segment(4.0));
    assert!((filled(&b) - want).abs() < 1e-6, "{} != {want}", filled(&b));
}

/// A face as deep as the root or deeper, walls whose nearest points are not on them, two lines,
/// circles that overlap: refused.
#[test]
fn a_bridge_the_walls_cannot_take_is_refused() {
    let k = Kernel::default();
    let reason = |e: SolidError| e.failure().map(|f| f.reason.clone());
    let deep = bridge(&k, &round(-5.0, 0.0, 5.0), &round(5.0, 0.0, 5.0), UP, 5.0).unwrap_err();
    let fit = deep.fit().map(|f| f.size).unwrap();
    // at most, and met at the fit itself: a face lowered by the fit builds
    let bound = deep.fit().map(|f| (f.bound, f.inclusive));
    assert_eq!(bound, Some((Bound::AtMost, true)));
    assert!(bridge(&k, &round(-5.0, 0.0, 5.0), &round(5.0, 0.0, 5.0), UP, fit).is_ok());
    assert!(
        matches!(reason(deep), Some(Reason::Fill(FillFailure::FaceBelowRoot { below })) if below == 5.0)
    );
    assert!(fit < 5.0 && fit > 5.0 - 1e-4, "{fit}");
    // circles of radius 2^40 touching at the origin, the line touching both at x = 2^40: there a
    // step of the root's depth (2^-12) outweighs the tolerance, and the fit still meets the check
    let big = det::powi(2.0, 40);
    let walls = [round(0.0, -big, big), round(0.0, big, big)];
    let side = Vec2::new(1.0, 0.0);
    let far = bridge(&k, &walls[0], &walls[1], side, big).unwrap_err();
    assert!(matches!(
        reason(far.clone()),
        Some(Reason::Fill(FillFailure::FaceBelowRoot { .. }))
    ));
    let fit = far.fit().unwrap();
    assert_eq!((fit.bound, fit.inclusive), (Bound::AtMost, true));
    assert!(fit.size < big && fit.size > big - 1e-3, "{}", fit.size);
    let retry = bridge(&k, &walls[0], &walls[1], side, fit.size).err();
    assert!(
        !matches!(
            retry.and_then(reason),
            Some(Reason::Fill(FillFailure::FaceBelowRoot { .. }))
        ),
        "a face lowered by the fit {} is refused as below the root",
        fit.size
    );
    // the left wall the quarter of its circle facing away from the right one
    let away = Seg2::Arc {
        center: p(-5.0, 0.0),
        radius: 5.0,
        start: FRAC_PI_2,
        sweep: FRAC_PI_2,
    };
    let got = bridge(&k, &away, &round(5.0, 0.0, 5.0), UP, 0.0).unwrap_err();
    assert!(matches!(
        reason(got),
        Some(Reason::Fill(FillFailure::NoTouchingLine))
    ));
    let lines = [
        Seg2::Line {
            a: p(-1.0, 5.0),
            b: p(-1.0, 0.0),
        },
        Seg2::Line {
            a: p(1.0, 5.0),
            b: p(1.0, 0.0),
        },
    ];
    assert!(matches!(
        bridge(&k, &lines[0], &lines[1], UP, 0.0),
        Err(SolidError::InvalidInput { .. })
    ));
    assert!(matches!(
        bridge(&k, &round(-4.0, 0.0, 5.0), &round(4.0, 0.0, 5.0), UP, 0.0),
        Err(SolidError::InvalidInput { .. })
    ));
    // an up direction that is not finite
    for up in [Vec2::new(f64::NAN, 1.0), Vec2::new(f64::INFINITY, 1.0)] {
        assert!(matches!(
            bridge(&k, &round(-5.0, 0.0, 5.0), &round(5.0, 0.0, 5.0), up, 0.0),
            Err(SolidError::InvalidInput { .. })
        ));
    }
}
