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

/// The issue's 40 mm box has lid S(u,v) = (40u, 40v,
/// 40 + 72u(1-u)v(1-v)). Its volume is 64,000 + 72 * 1,600 / 36 = 67,200.
/// The tool removes x = 12..24, y = 0..20, z >= 20. The flat part is
/// 12 * 20 * 20 = 4,800; the dome part is
/// 72 * 1,600 * integral(0.3..0.6, u(1-u)) * integral(0..0.5, v(1-v))
/// = 72 * 1,600 * 0.072 * (1/12) = 691.2, leaving 61,708.8 mm³.
/// The lifted cubic basis has support x = 23.581114835898365..23.901114835898365,
/// wholly inside the tool. Both survivors of that edge lie on both their faces.
#[test]
fn cutting_away_a_lids_local_edge_gap_remeasures_both_surviving_pieces() {
    const LID: &str = include_str!("fixtures/domed-lid-local-edge-gap.step");
    // The neighbour differs only at the lifted control point: its front edge lies on the
    // lid throughout and this cut already builds. No expected volume comes from a run.
    let clean = LID.replace("40.093953039329186", "40.0");
    for (name, text, mirrored, covered) in [
        ("reader's widths", LID, false, false),
        ("covered gap", LID, false, true),
        ("mirrored covered gap", LID, true, true),
        ("clean neighbour", clean.as_str(), false, false),
    ] {
        for rigor in [Rigor::Certified, Rigor::Fast] {
            let case = format!("{name}, {rigor:?}");
            let made = || -> solidcraft_kernel_solidcore::Result<Body> {
                let part = step_import(text)?.bodies.into_iter().next().unwrap_or_else(|| panic!("{case}: no imported solid")).body;
                // Exercise the covered input independently of the reader's gap estimator.
                // Its record tolerance is twice its kernel zone. A zone of 0.1 mm bounds
                // the entire lifted curve by its convex hull: 0.093953039329186 < 0.1.
                // This is input data, with no geometry changed and no reliance on whether
                // this reader detects the very short defect between its measurement sites.
                let part = if covered {
                    let mut record = part.record().clone();
                    let front = record
                        .edges
                        .iter()
                        .position(|e| {
                            e.vertices.iter().all(|&v| {
                                let p = record.vertices[v as usize].point;
                                p[1] == 0.0 && p[2] == 40.0
                            })
                        })
                        .unwrap_or_else(|| panic!("{case}: missing front lid edge"));
                    let edge = &mut record.edges[front];
                    edge.tolerance = 0.2;
                    let ends = edge.vertices;
                    for v in ends {
                        let vertex = &mut record.vertices[v as usize];
                        vertex.tolerance = vertex.tolerance.max(0.2);
                    }
                    Body::from_record(record)?
                } else {
                    part
                };
                let tool = box_solid(Vec3::new(12.0, -40.0, 20.0), Vec3::new(24.0, 20.0, 60.0))?;
                let (part, tool) = if mirrored {
                    // x -> 40 - x. Body matrices use row vectors: translation is the last row.
                    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [40.0, 0.0, 0.0, 1.0]];
                    (solidcraft_kernel_solidcore::transform_matrix(&part, mirror)?, solidcraft_kernel_solidcore::transform_matrix(&tool, mirror)?)
                } else {
                    (part, tool)
                };
                // As in a saved design: rebuild from the imported record, rather than a
                // reader's cached form with different trims or tolerance measurements.
                part.release_kernel_form();
                let (cut, _) = validating(Validation::EachFeature, || boolean(&part, &tool, BoolOp::Cut));
                let cut = cut?.unwrap_or_else(|| panic!("{case}: the cut removed the whole lid"));
                check_kept(&cut)?;
                Ok(cut)
            };
            let cut = with_rigor(rigor, made).unwrap_or_else(|e| panic!("{case}: {e}"));
            let volume = measure_mass(&cut).unwrap_or_else(|e| panic!("{case}: measure: {e}")).volume;
            assert!((volume - 61_708.8).abs() < 1e-3, "{case}: volume {volume}, expected 61708.8");
            for (e, edge) in cut.record().edges.iter().enumerate() {
                assert!(edge.tolerance < 0.01, "{case}: surviving edge {e} kept width {}", edge.tolerance);
            }
        }
    }
}

/// #46274: pockets of 6 x 5 x 6 mm in a 40 x 20 x 10 mm block, two of them 4e-6 and 1.5e-5 mm
/// off the others' grid. Cut again in the same process, each gives the same body, bit for bit.
/// The third cut came out another way the second time: the kernel remembered an edge as needing
/// no wider tolerance that it had just widened while measuring it. A cut after it was refused
/// in a new process and built later on.
#[test]
fn pockets_a_hair_off_each_other_are_cut_the_same_every_time() {
    let build = || {
        let mut body = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let mut records = Vec::new();
        for corner in [Vec3::new(15.0, 12.0, 6.000004), Vec3::new(14.999996, 7.0, 6.0), Vec3::new(3.0, 2.000015, 6.0)] {
            let pocket = box_solid(corner, corner + Vec3::new(6.0, 5.0, 6.0)).unwrap();
            let (cut, _) = validating(Validation::EachFeature, || boolean(&body, &pocket, BoolOp::Cut));
            body = cut.unwrap().unwrap();
            check_kept(&body).unwrap();
            records.push(format!("{:?}", body.record()));
        }
        // no pocket meets another, and the first is 4e-6 less deep
        let want = 8000.0 - 30.0 * (3.999996 + 4.0 + 4.0);
        let volume = measure_mass(&body).unwrap().volume;
        assert!((volume - want).abs() < 1e-7, "{volume} for {want}");
        records
    };
    let first = build();
    for time in ["second", "third"] {
        for (n, (a, b)) in first.iter().zip(build()).enumerate() {
            assert!(*a == b, "pocket {} differs the {time} time", n + 1);
        }
    }
}
