//! The tip of a rib against a wall, with the three edges that meet at one end of it rounded
//! (tangency-labs/solidcraft#29150).
//!
//! The part is a plate, a wall block standing on it and a triangular rib between them, 6
//! thick, whose sloped top runs into the wall at 20 degrees. At each end of the tip three
//! edges meet: the top against the wall and the side against the wall, both inside corners,
//! and the sloped outside edge between the side and the top. The two inside rounds touch the
//! wall along lines that cross beside the tip, and the corner's edge on the wall goes round
//! that crossing.
//!
//! The part is symmetric about the rib's middle plane, so the tip's two ends are mirror
//! images and are owed the same answer for the same work. They did not get it: the corner's
//! edge on the wall was built from one of its ends, with a handle scaled by the corner's size,
//! so at one end of the tip it doubled back on itself (refused, as a body that is not valid)
//! and at the other it ran 14.7 mm up the wall, off its top, where it was cut into 191 pieces
//! along the wall's top edge and the merge took sixty times the work (and at 2 mm did not
//! return).
//!
//! Graded on the symmetry, on the kernel's check and on a closed form. Both ends build the
//! same counts and the same volume, for the same number of cancellation polls within a factor
//! of two (the kernel's caches from earlier tests make the exact count vary).
//! The volume the rounds take is their sections along their edges, to the second order in the
//! radius: the upright inside round adds `(1 - pi/4) r^2` along 22, the sloped outside round
//! takes as much along `sqrt(8^2 + 22^2)`, and the inside round of the 160 degree corner at the
//! top adds `(tan 10 - pi/18) r^2` along 6. What the corner and the rounds' ends hold besides
//! is of the order of `r^3`, and is bounded by a fifth of it here. A radius the rib's side face
//! has no room for is refused at both ends alike.

#![allow(clippy::unwrap_used, clippy::panic)] // test

mod common;

use std::f64::consts::PI;

use common::{all_fixes, edge_at};
use solidcore::math::det;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::boolean::union_all;
use solidcore_ops::cancel::{within, CancelToken};
use solidcore_ops::check::CheckLevel;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, Body, Error};

/// The wall's face is at `x = X0`, the plate's top at `z = Z0`; the rib is `W` long on the
/// plate and `H` high on the wall, from `y = -HALF` to `HALF`.
const X0: f64 = 12.0;
const Z0: f64 = 10.0;
const W: f64 = 8.0;
const H: f64 = 22.0;
const HALF: f64 = 3.0;

/// The most polls one end's rounds may take. They take 1 400; the end that was cut into 191
/// pieces took 594 281 at 1 mm, and its mirror image, refused, 9 669.
const POLLS: u64 = 5_000;

fn bracket() -> Body {
    all_fixes();
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let (p, q, t) = ([X0, -HALF, Z0], [X0 + W, -HALF, Z0], [X0, -HALF, Z0 + H]);
    let rib = extrude(
        &[line(p, q), line(q, t), line(t, p)],
        [0.0, 1.0, 0.0],
        2.0 * HALF,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let plate = make_box([-40.0, -15.0, 0.0], [80.0, 30.0, Z0]).unwrap();
    let wall = make_box([-X0, -15.0, Z0], [2.0 * X0, 30.0, H + 6.0]).unwrap();
    union_all(vec![plate, wall, rib]).unwrap()
}

/// What rounding the three edges at the tip's end on `side` (`-1.0` or `1.0`, the sign of y)
/// at `r` gives: the polls it took, and the rounded part or the refusal.
fn rounded(side: f64, r: f64) -> (u64, Result<Body, Error>) {
    let b = bracket();
    let y = side * HALF;
    let edges = [
        edge_at(&b, [X0, 0.0, Z0 + H]),
        edge_at(&b, [X0, y, Z0 + H / 2.0]),
        edge_at(&b, [X0 + W / 2.0, y, Z0 + H / 2.0]),
    ];
    // a regression stops at the limit instead of running for minutes
    let token = CancelToken::after_polls(POLLS);
    let made = within(&token, || {
        blend(&b, Blend::Round, &edges, &[r; 3], &[], Corners::Filled)
    });
    (token.polls().unwrap(), made.map(|_| b))
}

/// The body's volume, to a part in 10^10 (4.5e-6 here).
fn volume(b: &Body) -> f64 {
    b.volume(1e-10).unwrap()
}

/// The three rounds build at both ends of the tip, at 0.5, 1 and 2 mm: valid bodies of the
/// same counts and the same volume to a thousandth of a cubic millimetre (the corner's
/// edges are fitted, each end's on its own), which is the rounds' sections along their edges
/// to the second order.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn the_rounds_at_a_rib_tip_build_alike_at_both_ends() {
    let v0 = volume(&bracket());
    let quarter = 1.0 - PI / 4.0;
    let shallow = det::tan(PI / 18.0) - PI / 18.0;
    let along = (H - det::hypot(W, H)) * quarter + 2.0 * HALF * shallow;
    for r in [0.5, 1.0, 2.0] {
        let [(polls_a, a), (polls_b, b)] = [-1.0, 1.0].map(|side| rounded(side, r));
        let (a, b) = (a.unwrap(), b.unwrap());
        for (side, body) in [("-y", &a), ("+y", &b)] {
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "r {r} {side}: {}", report.text);
            assert_eq!(body.counts().unwrap(), [17, 43, 28], "r {r} {side}");
            let taken = volume(body) - v0;
            assert!(
                (taken - along * r * r).abs() < 0.2 * r * r * r,
                "r {r} {side}: {taken} for {}",
                along * r * r
            );
        }
        assert!(
            (volume(&a) - volume(&b)).abs() < 1e-3,
            "r {r}: {} and {}",
            volume(&a),
            volume(&b)
        );
        // The reused kernel's caches from earlier tests can shift the counts, so allow a
        // factor of two; the regression this guards against took 594 281 polls against 1 400.
        assert!(
            polls_a.max(polls_b) < 2 * polls_a.min(polls_b),
            "r {r}: {polls_a} polls at one end, {polls_b} at the other"
        );
    }
}

/// At 4 mm the rib's side face has no room for its two rounds: refused so at both ends, a rail
/// leaving the face it rolls on (solidcraft#32866: the kernel's reason, no size that fits).
#[test]
fn rounds_too_large_for_a_rib_tip_are_refused_alike_at_both_ends() {
    for side in [-1.0, 1.0] {
        let (_, made) = rounded(side, 4.0);
        let refused = made.err();
        assert!(
            matches!(
                refused,
                Some(Error::NoRoomBecause {
                    why: solidcore_ops::RoomReason::RailLeavesFace,
                    ..
                })
            ),
            "side {side}: {refused:?}"
        );
    }
}
