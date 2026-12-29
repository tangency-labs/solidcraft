//! #17896 (WR-361): `MakeFaceuse` takes the other operand's UV trims over on that operand's own
//! edges, the ones `MergeEdge` copied, and on a pole-free curved analytic surface also on an
//! edge the intersection made (dropping the edge curve again cost a third of a weld bead's
//! cut). There the other face's UV curve is the intersector's approximation, which may lie a
//! little farther from the exact curve than a fresh drop, within the edge's tolerance.
//!
//! The case is the `boolean.api_brep` fixture `issue383_seed4_box_difference_tangent_torus`:
//! a 7.5 x 7.5 x 27.5 box at (22.5, 25, 22.5), less the z-axis torus at (20, 22.5, 25)
//! with R 10 and r 2.5. The torus is tangent to the box's bottom. The torus face of the
//! result with v in [-pi/2, 0] lies inside x >= 22.5, y >= 25, x <= 30 and y <= 32.5.
//! Its exact area is the closed form below.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::boolean::api_brep::boolean_with_options;
use solidcore::boolean::merge::MergeOptions;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::mass::integrator::properties::face_area;
use solidcore::math::Point3;
use solidcore::primitive::api_primitives::{create_box, create_torus};
use solidcore::topology::brep::p1::faces;
use solidcore::topology::face::p4::edges;
use solidcore::Kernel;

/// The exact area of the face, as an integral over v of r (R + r cos v) times the length
/// of the u-interval the box's planes leave. That length is in closed form, through
/// acos/asin of 2.5 / rho and 10 / rho with rho = R + r cos v. The integral is taken by
/// 30-point Gauss-Legendre on 20 pieces between each pair of breaks (rho = 10 and
/// rho = sqrt(106.25), where the active planes change). Each piece's integrand is
/// analytic, and doubling the pieces leaves 24.322249641618495 unchanged to 1e-15.
const EXACT: f64 = 24.322_249_641_618_5;

/// The face's boundary is under 60 long: two box sides of 7.5 and two arcs, each at most a
/// quarter of the torus's outer circle of radius 12.5 (19.7): 54.3.
const BOUNDARY: f64 = 60.0;

#[test]
fn intersection_edges_carry_trims_within_tolerance_on_a_tangent_torus() {
    let mut k = Kernel::default();
    let a = create_box(&mut k, Point3::new(22.5, 25.0, 22.5), 7.5, 7.5, 27.5).unwrap();
    let b = create_torus(&mut k, Point3::new(20.0, 22.5, 25.0), 10.0, 2.5).unwrap();
    let flags = MergeOptions::new(false, false, true, false, false);
    let op = BooleanOperation::from_code(3).unwrap();
    k.work_counters.reset();
    let mut out = boolean_with_options(&mut k, a, b, op, flags).unwrap();
    // the intersection edges on the torus take the intersector's trims, each carried only on
    // its gap from the edge at equal parameters proved within the edge's tolerance (main
    // dropped every such edge's curve again)
    assert!(
        k.work_counters.intersection_trims_carried() > 0,
        "no intersection edge on the torus carried its trim"
    );
    let r = &mut out.result;
    let mut best = f64::INFINITY;
    let mut area = f64::NAN;
    let mut face = None;
    for f in faces(r, None).unwrap() {
        let a = face_area(&k, r, f, 1e-11).unwrap();
        if (a - EXACT).abs() < best {
            best = (a - EXACT).abs();
            area = a;
            face = Some(f);
        }
    }
    // How far the face's area may lie from [`EXACT`]: each trim lies within its edge's
    // tolerance of the edge's curve (the carry's gate proves that for a carried trim, a drop
    // holds it by construction), so it moves the face's boundary by at most the largest such
    // tolerance `d`, and the area by at most `d` times the boundary's length; the area's own
    // integration adds its tolerance, 1e-11.
    let face = face.unwrap();
    let mut d = 0.0_f64;
    for e in edges(r, face, None, false, None).unwrap() {
        d = d.max(r.edge(e).unwrap().tolerance);
    }
    let bound = d * BOUNDARY + 1e-11;
    assert!(
        best <= bound,
        "the torus face's area {area} is {best:e} from the exact {EXACT}, past {bound:e} \
         (edge tolerance {d:e})"
    );
}
