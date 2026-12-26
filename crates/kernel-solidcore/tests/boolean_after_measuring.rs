//! #38238: a boolean gives the same result whether or not its operand was measured before.
//! Measuring makes the trim curves of the body's edges, which the boolean makes otherwise.

use solidcore_record::Vec3;
use solidcraft_kernel_solidcore::rigor::Rigor;
use solidcraft_kernel_solidcore::{Body, BoolOp, Validation, boolean, box_solid, check_kept, measure_mass, step_import, validating, with_rigor};

/// A prism 14.9434 mm high whose straight edges are bowed 0.00819 mm off their faces, so the
/// import gives them a tolerance of twice that. Its base is the parallelogram on the two sides
/// below, from the origin.
const PRISM: &str = include_str!("fixtures/edges-off-their-faces.step");
const SIDES: [[f64; 2]; 2] = [[4.177784, 19.558786], [-7.951541, 1.69846]];

/// A four-sided prism 19.1981 mm high, four of its edges bowed up to 0.0035 mm off their faces.
const FOUR_SIDED: &str = include_str!("fixtures/four-sided-prism-edges-off-their-faces.step");

/// A block, eight of its edges bowed up to 0.00415 mm off their faces.
const BLOCK: &str = include_str!("fixtures/block-edges-bowed-off-their-faces.step");

/// `tool` combined with the part of `text` as a feature of a design does it, at `rigor`: the
/// result's volume, its tolerance, and the widest tolerance of its edges and vertices.
fn combined(text: &str, tool: &Body, op: BoolOp, rigor: Rigor, measured: bool) -> [f64; 3] {
    let part = step_import(text).unwrap().bodies.into_iter().next().unwrap().body;
    // A design keeps the part's record; the import's own kernel form is let go.
    part.release_kernel_form();
    if measured {
        measure_mass(&part).unwrap();
    }
    let made = with_rigor(rigor, || {
        let (made, _) = validating(Validation::EachFeature, || boolean(tool, &part, op));
        let made = made.unwrap().unwrap();
        check_kept(&made).unwrap();
        made
    });
    let record = made.record();
    let widths = record.edges.iter().map(|e| e.tolerance).chain(record.vertices.iter().map(|v| v.tolerance));
    [measure_mass(&made).unwrap().volume, record.tolerance, widths.fold(0.0, f64::max)]
}

/// The combine is accepted with volume `expected` at either rigor, measured before or not, and
/// its widest tolerance is the same to a ten-thousandth.
fn same_either_way(text: &str, tool: &Body, op: BoolOp, expected: f64) {
    for rigor in [Rigor::Certified, Rigor::Fast] {
        let [plain, measured] = [false, true].map(|m| combined(text, tool, op, rigor, m));
        for [volume, ..] in [plain, measured] {
            assert!((volume - expected).abs() < 1e-5 * expected, "{rigor:?}: {volume} for {expected}");
        }
        assert_eq!(plain[1], measured[1], "{rigor:?}");
        assert!((plain[2] - measured[2]).abs() < 1e-4 * measured[2], "{rigor:?}: {plain:?} and {measured:?}");
    }
}

#[test]
fn an_intersection_is_the_same_whether_or_not_the_part_was_measured_before() {
    let [[ax, ay], [bx, by]] = SIDES;
    // The box holds the whole base and ends 9.187 mm up the prism.
    let tool = box_solid(Vec3::new(-13.952, -6.0, -8.0), Vec3::new(10.177, 27.257, 9.187)).unwrap();
    same_either_way(PRISM, &tool, BoolOp::Intersect, (ax * by - ay * bx).abs() * 9.187);
}

#[test]
fn a_join_is_the_same_whether_or_not_the_part_was_measured_before() {
    let (low, high) = (Vec3::new(-6.87, -16.576, -5.0), Vec3::new(22.71, -0.824, 10.023));
    let tool = box_solid(low, high).unwrap();
    let size = high - low;
    // The prism's volume and the part of it in the box, from its outline clipped by the box's.
    let (prism, shared) = (4880.153008, 908.635817);
    same_either_way(FOUR_SIDED, &tool, BoolOp::Union, size.x * size.y * size.z + prism - shared);
}

/// The part first, as a Combine's target: cut by the box, joined with it and kept inside it, the
/// same whether the part was measured before, the box, or neither. Unmeasured, the part's bowed
/// edges have no trims yet, and the raise those bring was past the result's own tolerance.
#[test]
fn a_part_with_bowed_edges_combines_whether_or_not_it_was_measured_before() {
    // The block's base and its two ends; the box ends at 40 between them.
    let base = (20.0239821399 - 12.0432623537) * (27.0980971413 - 16.2619271332);
    let (low, high) = (29.7273617938, 48.0441132107);
    let side = base * (high - 40.0);
    for (op, expected) in [(BoolOp::Cut, side), (BoolOp::Intersect, base * (40.0 - low)), (BoolOp::Union, 64_000.0 + side)] {
        for rigor in [Rigor::Certified, Rigor::Fast] {
            for (released, part_measured, box_measured) in
                [(false, false, false), (true, false, false), (false, true, false), (true, true, false), (true, false, true)]
            {
                let what = format!("{op:?} {rigor:?}, released {released}, part measured {part_measured}, box measured {box_measured}");
                let part = step_import(BLOCK).unwrap().bodies.into_iter().next().unwrap().body;
                if released {
                    part.release_kernel_form();
                }
                let tool = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 40.0)).unwrap();
                for (body, measured) in [(&part, part_measured), (&tool, box_measured)] {
                    if measured {
                        measure_mass(body).unwrap();
                    }
                }
                let (made, _) = with_rigor(rigor, || validating(Validation::EachFeature, || boolean(&part, &tool, op)));
                let made = made.unwrap_or_else(|e| panic!("{what}: {e}")).unwrap();
                check_kept(&made).unwrap();
                let volume = measure_mass(&made).unwrap().volume;
                assert!((volume - expected).abs() < 1e-5 * expected, "{what}: {volume} for {expected}");
            }
        }
    }
}
