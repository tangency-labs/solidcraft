//! A round wider than the plate it rounds, where the plate narrows to a point against a wall
//! that carries on below it. The round's flat end lies in the wall's plane and reaches below the
//! plate, where it lies on the wall itself: nothing is taken off there, and the round builds as
//! it does where the wall stops at the plate's bottom.
#![allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test

mod common;

use std::f64::consts::FRAC_PI_4;

use solidcore::curve::curve::Curve;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::Vec3;

use common::*;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{Body, BooleanOp, CheckLevel};

/// The plate's thickness.
const THICK: f64 = 15.0;

/// The prism of the polygon `pts` (in xy, counter-clockwise) from `z` up by `h`.
fn prism(pts: &[(f64, f64)], z: f64, h: f64) -> Body {
    let pts = pts.to_vec();
    built(move |k| {
        let mut curves = Vec::new();
        for (a, c) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            curves.push(Curve::from(create_line_segment(
                Vec3::new(a.0, a.1, z),
                Vec3::new(c.0, c.1, z),
            )?));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, 0.0, 3, false)
    })
}

/// A plate 15 thick whose top narrows from 20 to a point over 40, against a wall from `below`
/// under the plate's bottom to 15 above its top.
fn plate_and_wall(below: f64) -> Body {
    let plate = prism(&[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0)], 0.0, THICK);
    let wall = prism(
        &[(40.0, 0.0), (40.0, 30.0), (0.0, 30.0), (0.0, 20.0)],
        -below,
        2.0 * THICK + below,
    );
    boolean(plate, wall, BooleanOp::Union).unwrap().unwrap()
}

/// What a round of `r` takes off the plate's front top edge: over the depth y behind the front,
/// the plate is 40 - 2y long, and the round takes it from the top down to
/// z(y) = 15 - r + sqrt(r^2 - (r - y)^2). Down to there it is
/// 40 r^2 (1 - pi/4) - 2 r^3 (5/6 - pi/4); a round wider than the plate goes d = r - 15 past its
/// bottom, and what it would take there (z < 0) comes off, with t = sqrt(r^2 - d^2):
/// (40 - 2r) (d (r - t) - (r^2 pi/4 - (t d + r^2 asin(t/r)) / 2)) + d^3 / 3.
fn removed(r: f64) -> f64 {
    let whole = 40.0 * r * r * (1.0 - FRAC_PI_4) - 2.0 * r * r * r * (5.0 / 6.0 - FRAC_PI_4);
    if r <= THICK {
        return whole;
    }
    let d = r - THICK;
    let t = (r * r - d * d).sqrt();
    let under = r * r * FRAC_PI_4 - (t * d + r * r * (t / r).asin()) / 2.0;
    whole - ((40.0 - 2.0 * r) * (d * (r - t) - under) + d * d * d / 3.0)
}

/// Narrower than the plate, wider by a little and by a lot, with the wall stopping at the
/// plate's bottom, short of the round's contact line, on it (1 at radius 16) and well below it.
#[test]
fn a_round_wider_than_the_plate_builds_whatever_the_wall_does_below_it() {
    all_fixes();
    for below in [0.0, 0.5, 1.0, 15.0] {
        for r in [3.0, 14.0, 15.1, 16.0, 17.0, 19.0] {
            let at = format!("wall {below} below, r {r}");
            let b = plate_and_wall(below);
            let before = b.volume(1e-12).unwrap();
            let edge = edge_at(&b, [20.0, 0.0, THICK]);
            blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{at}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{at}");
            assert_eq!(b.solid_count().unwrap(), 1, "{at}");
            let v = b.volume(1e-12).unwrap();
            assert!(
                rel(v, before - removed(r)) < 1e-7,
                "{at}: removed {} for {}",
                before - v,
                removed(r)
            );
        }
    }
}
