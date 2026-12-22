//! #26513: what the kernel does for the first measure of a rigidly moved part, counted. The only
//! test of this file, as the profiler counts the whole process.

// The adapter's own tests and examples, written against the router's name for it.
extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::Vec3;
use solidcraft_kernel::{box_solid, measure_mass, transform_matrix};

/// The mass and the box of a moved part come from its source's form, moved once and only to be
/// measured: no form is made from a record, and no move proves the trims covered again. The part
/// is a box 10 x 20 x 30, so 6000 whatever the move.
#[test]
fn the_first_measure_of_a_moved_part_moves_its_source_once() {
    let source = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    source.smlib().unwrap();
    let turn = [[0.36, 0.48, -0.8, 0.0], [-0.8, 0.6, 0.0, 0.0], [0.48, 0.64, 0.6, 0.0], [5.0, -7.0, 3.0, 1.0]];
    let placed = transform_matrix(&source, turn).unwrap();
    solidcraft_profile::set_enabled(true);
    let mark = solidcraft_profile::mark();
    let mass = measure_mass(&placed).unwrap();
    let report = mark.report();
    solidcraft_profile::set_enabled(false);
    assert!((mass.volume - 6000.0).abs() < 1e-9 * 6000.0, "{mass:?}");
    let ran = |name: &str| report.rows.iter().filter(|r| r.name == name).map(|r| r.count).sum::<u64>();
    let counts = ["mass_properties", "SmBrep::Transform to measure", "SmBrep::Transform", "BrepFromFlat"].map(ran);
    assert_eq!(counts, [1, 1, 0, 0], "{}", report.table(0));
}
