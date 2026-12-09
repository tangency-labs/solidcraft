//! Nightly regression for a tiny-scale box / torus
//! intersection and difference (box (5e-5, -5e-5, -1e-4) 1e-4 x 1e-4 x 2e-4, torus at
//! the origin, major 1e-4, minor 3e-5). This case originally exercised the global
//! solver work bound: the largest solve visited 3,408,795 branches (2026-10-26).
//! At the old limit of `2^20` the operation returned `InvalidInput`. The result
//! is checked against the analytic operands because the C++ reaches UB-175
//! on these inputs (finding
//! `geom.global_solver--tiny-torus-c-reaches-ub175-2026-10-26`).
//! Run with `cargo test -p solidcore --release --test geometry -- --ignored max_solve_branches_tiny_torus::`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::boolean::api_brep::{boolean_difference, boolean_intersection};
use solidcore::mass::integrator::properties::brep_volume_default;
use solidcore::math::Point3;
use solidcore::primitive::api_primitives::{create_box, create_torus};
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::Kernel;

#[test]
#[ignore = "run by the SolidCore nightly regression job"]
fn max_solve_branches_tiny_torus_booleans_finish() {
    // At cylindrical radius rho, the torus is 2 sqrt(r^2 - (rho - R)^2) high.
    // It fits within the box's z bounds and below the box's upper x bound.
    // The box's x >= a and |y| <= a leave an angular width of
    // 2 min(acos(a / rho), asin(a / rho)), with a = R / 2. Integrate the product
    // times rho from R - r to R + r, splitting at sqrt(2) a. The difference
    // keeps the rest of the box's exact volume.
    let overlap = 2.974_832_184_27e-13;
    let cases = [
        ("intersection", true, overlap),
        ("difference", false, 2e-12 - overlap),
    ];
    for (name, intersect, expected) in cases {
        let mut k = Kernel::default();
        let ambient_tolerances = k.tolerances;
        let b = create_box(&mut k, Point3::new(5e-5, -5e-5, -1e-4), 1e-4, 1e-4, 2e-4).unwrap();
        let t = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 1e-4, 3e-5).unwrap();
        let r = if intersect {
            boolean_intersection(&mut k, b, t)
        } else {
            boolean_difference(&mut k, b, t)
        };
        let mut result = r.unwrap_or_else(|e| panic!("tiny-scale box / torus {name} failed: {e}"));
        assert_eq!(k.tolerances, ambient_tolerances);
        assert!(is_manifold_solid(&result).unwrap(), "{name} must be solid");
        let check = check_brep(&mut k, &mut result, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{name}: {:?}", check.lines());
        let volume = brep_volume_default(&k, &mut result, 1e-8).unwrap();
        assert!(
            (volume - expected).abs() <= 1e-4 * expected,
            "{name}: volume {volume:e}, expected {expected:e}"
        );
    }
}
