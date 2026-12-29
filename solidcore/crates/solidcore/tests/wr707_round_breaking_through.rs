//! WR-707 (#2299): a convex round whose section between its rails would cross a face of the
//! part inside that face is refused, naming the largest radius that stays inside, with that radius less the fit margin on the refusal
//! ([`SolidError::FilletRefused`]).
//!
//! The case (SolidCraft #1668, filed as #2299): a 104 x 64 x 42 box shelled outward by 2,
//! open at the bottom, its outer top edge along y = 32, z = 42 rounded. The ball of radius
//! r has its centre at (32 - r, 42 - r) in (y, z); the wall's inner corner (30, 40) lies
//! sqrt 2 (r - 2) from it, inside the ball past r = 2 sqrt 2 / (sqrt 2 - 1) = 6.828427: the
//! round r7 crosses the inner faces y = 30 and z = 40 and would leave a body that
//! intersects itself. Closed form; fork 5e8c9c1 (built locally) segfaults in `DoFilleting`
//! on this body, so it gives no value to compare against.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::blend::fillet_executive::{FitKind, NoRoomReason};
use solidcore::boolean::api_brep::boolean_difference;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::Point3;
use solidcore::primitive::api_primitives::create_box;
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::EdgeId;
use solidcore::{Brep, Kernel, SolidError};

fn kernel() -> Kernel {
    Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    }
}

fn pick(k: &Kernel, b: &Brep, q: Point3) -> EdgeId {
    b.edges()
        .ids()
        .filter_map(|e| {
            edge_closest_point(k, b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 0.1)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("edge")
        .0
}

fn shelled(k: &mut Kernel) -> Brep {
    let outer = create_box(k, Point3::new(-52.0, -32.0, 0.0), 104.0, 64.0, 42.0).unwrap();
    let inner = create_box(k, Point3::new(-50.0, -30.0, -1.0), 100.0, 60.0, 41.0).unwrap();
    boolean_difference(k, outer, inner).unwrap()
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-8, &attrs).unwrap()
}

fn round(k: &mut Kernel, b: &mut Brep, r: f64) -> solidcore::Result<()> {
    let e = pick(k, b, Point3::new(0.0, 32.0, 42.0));
    fillet_edges(k, b, &[e], r, 1, 2, 0.0)
}

#[test]
fn a_round_breaking_through_a_thin_wall_is_refused_naming_the_radius_that_stays_inside() {
    let mut k = kernel();
    let mut b = shelled(&mut k);
    let err = round(&mut k, &mut b, 7.0).expect_err("refused");
    eprintln!("{err:?}");
    assert_eq!(err.sm_status(), Some(1001));
    let SolidError::FilletRefused { reason, fit, .. } = err else {
        panic!("{err:?}");
    };
    assert_eq!(reason, Some(NoRoomReason::BreaksThrough));
    assert_eq!(fit.kind, FitKind::Radius);
    let limit = 2.0 * 2.0_f64.sqrt() / (2.0_f64.sqrt() - 1.0);
    // open bound, less a thousand edge tolerances of 1e-5. A crossing within the zone
    // tolerance (1e-5) of the inner edge is the edge's, not a face's, so the bound is found
    // to within that: 1.7e-5 over the closed form here, the fit still 0.01 inside it.
    let closed = limit - 0.01;
    assert!(
        (fit.size - closed).abs() <= 1e-4,
        "{} vs closed form {closed}",
        fit.size
    );
    assert!(
        fit.size < limit - 0.009,
        "{} vs the bound {limit}",
        fit.size
    );
    // the fit builds: the round inside the wall
    let mut k = kernel();
    let mut b = shelled(&mut k);
    round(&mut k, &mut b, fit.size).unwrap();
    let want = 39552.0 - (1.0 - std::f64::consts::FRAC_PI_4) * fit.size * fit.size * 104.0;
    let v = volume(&k, &mut b);
    assert!((v - want).abs() <= 1e-7 * want, "{v} vs {want}");
}

/// A round of 5 stays inside the wall and builds: it takes (1 - pi/4) 25 along 104 off the
/// shelled box's 104 64 42 - 100 60 40 = 39552.
#[test]
fn a_round_inside_the_wall_builds() {
    let mut k = kernel();
    let mut b = shelled(&mut k);
    round(&mut k, &mut b, 5.0).unwrap();
    let want = 39552.0 - (1.0 - std::f64::consts::FRAC_PI_4) * 25.0 * 104.0;
    let v = volume(&k, &mut b);
    assert!((v - want).abs() <= 1e-7 * want, "{v} vs {want}");
}

/// When a lone round with `Keep Edges` on exceeds one of its faces (so `end_round_on_outline`
/// replaces that face with an outline support tangent to the requested ball) and breaks
/// through a thin wall, `NoRoomReason::BreaksThrough` must still report the true closed-form
/// fit radius that stays inside the wall (bisected on the original faces / trial outline
/// supports, not on the requested radius's fixed outline support), and that fit radius must
/// build.
#[test]
fn outline_round_breaking_through_a_thin_wall_reports_valid_fit() {
    let limit_shell1 = 2.0_f64.sqrt() / (2.0_f64.sqrt() - 1.0);
    let closed_shell1 = limit_shell1 - 0.01;
    // On a 34 x 20 x 15 box shelled by 1, r=20 exceeds the 15 mm front face (activating
    // `end_round_on_outline`) while staying on the 20 mm bottom face.
    let mut k = kernel();
    let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 34.0, 20.0, 15.0).unwrap();
    let inner = create_box(&mut k, Point3::new(1.0, 1.0, 1.0), 32.0, 18.0, 15.0).unwrap();
    let mut b = boolean_difference(&mut k, outer, inner).unwrap();
    let e = pick(&k, &b, Point3::new(17.0, 0.0, 0.0));
    let err = fillet_edges(&mut k, &mut b, &[e], 20.0, 1, 2, 0.0)
        .expect_err("34x20x15 shell1 r=20 should be refused");
    let SolidError::FilletRefused { reason, fit, .. } = err else {
        panic!("r=20: {err:?}");
    };
    assert_eq!(reason, Some(NoRoomReason::BreaksThrough));
    assert_eq!(fit.kind, FitKind::Radius);
    assert!(
        (fit.size - closed_shell1).abs() <= 1e-4,
        "r=20: {} vs closed form {closed_shell1}",
        fit.size
    );
    // The reported fit radius must actually build.
    let mut kb = kernel();
    let ob = create_box(&mut kb, Point3::new(0.0, 0.0, 0.0), 34.0, 20.0, 15.0).unwrap();
    let ib = create_box(&mut kb, Point3::new(1.0, 1.0, 1.0), 32.0, 18.0, 15.0).unwrap();
    let mut bb = boolean_difference(&mut kb, ob, ib).unwrap();
    let eb = pick(&kb, &bb, Point3::new(17.0, 0.0, 0.0));
    fillet_edges(&mut kb, &mut bb, &[eb], fit.size, 1, 2, 0.0)
        .unwrap_or_else(|e| panic!("fit {} from r=20 must build: {e:?}", fit.size));

    // Same on the 104 x 64 x 42 shell-2 box: r=50 exceeds the 42 mm side face while staying
    // on the 64 mm top face, and must report the closed-form wall limit ~6.8184 (which builds).
    let limit_shell2 = 2.0 * 2.0_f64.sqrt() / (2.0_f64.sqrt() - 1.0);
    let closed_shell2 = limit_shell2 - 0.01;
    let mut k2 = kernel();
    let mut b2 = shelled(&mut k2);
    let err2 = round(&mut k2, &mut b2, 50.0).expect_err("104x64x42 shell2 r=50 should be refused");
    let SolidError::FilletRefused { reason, fit, .. } = err2 else {
        panic!("r=50: {err2:?}");
    };
    assert_eq!(reason, Some(NoRoomReason::BreaksThrough));
    assert_eq!(fit.kind, FitKind::Radius);
    assert!(
        (fit.size - closed_shell2).abs() <= 1e-4,
        "r=50: {} vs closed form {closed_shell2}",
        fit.size
    );
    let mut k2b = kernel();
    let mut b2b = shelled(&mut k2b);
    round(&mut k2b, &mut b2b, fit.size)
        .unwrap_or_else(|e| panic!("fit {} from r=50 must build: {e:?}", fit.size));
}
