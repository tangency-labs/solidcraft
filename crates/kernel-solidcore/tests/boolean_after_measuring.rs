//! #38238: a boolean gives the same result whether or not its operand was measured before.
//! Measuring makes the trim curves of the body's edges, which the boolean makes otherwise.

use solidcore_record::Vec3;
use solidcraft_kernel_solidcore::{Body, BoolOp, boolean, box_solid, measure_mass, step_import};

/// A prism 14.9434 mm high whose straight edges are bowed 0.00819 mm off their faces, so the
/// import gives them a tolerance of twice that. Its base is the parallelogram on the two sides
/// below, from the origin.
const PART: &str = include_str!("fixtures/edges-off-their-faces.step");
const SIDES: [[f64; 2]; 2] = [[4.177784, 19.558786], [-7.951541, 1.69846]];

/// The common part of a box and the prism: its volume, its tolerance, and the tolerances of its
/// edges and vertices.
fn common(measured: bool) -> (f64, f64, Vec<f64>) {
    let part = step_import(PART).unwrap().bodies.into_iter().next().unwrap().body;
    if measured {
        measure_mass(&part).unwrap();
    }
    // The box holds the whole base and ends 9.187 mm up the prism.
    let tool: Body = box_solid(Vec3::new(-13.952, -6.0, -8.0), Vec3::new(10.177, 27.257, 9.187)).unwrap();
    let made = boolean(&tool, &part, BoolOp::Intersect).unwrap().unwrap();
    let record = made.record();
    let widths = record.edges.iter().map(|e| e.tolerance).chain(record.vertices.iter().map(|v| v.tolerance)).collect();
    (measure_mass(&made).unwrap().volume, record.tolerance, widths)
}

#[test]
fn an_intersection_is_the_same_whether_or_not_the_part_was_measured_before() {
    let [[ax, ay], [bx, by]] = SIDES;
    let expected = (ax * by - ay * bx).abs() * 9.187;
    let plain = common(false);
    let (volume, tolerance, widths) = &plain;
    assert!((volume - expected).abs() < 1e-5 * expected, "{volume} for {expected}");
    // The body check refuses a width of 1000 times the body's tolerance.
    assert!(widths.iter().all(|w| *w < 1000.0 * tolerance), "{widths:?} on a body at {tolerance}");
    assert_eq!(plain, common(true));
}
