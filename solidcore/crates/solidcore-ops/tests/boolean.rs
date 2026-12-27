//! The boolean family on bodies whose answers are known.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test
use solidcore::math::det;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use std::f64::consts::{PI, TAU};
use std::io::Read as _;

use serde_json::Value;
use solidcore::topology::vertex::corner;
use solidcore_ops::boolean::{
    boolean, imprint, imprint_edges, union_all, union_all_with, union_copies,
};
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::sweep::{extrude, join_arcs, revolve, zone_tolerance, Curve, DraftCorner, Join};
use solidcore_ops::{
    blend, make_box, make_cone, make_sphere, session, Blend, Body, BooleanOp, CheckLevel, Contract,
    Corners, Error, PointClass,
};
use solidcore_record::brep::{
    Brep as Record, Curve as RecordCurve, Curve2, Loop as RecordLoop, Surface,
};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-8).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-7 * b.abs().max(1.0)
}

/// The body in a gzipped `.smb` file.
fn smb_gz(gz: &[u8]) -> Body {
    let mut smb = Vec::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_end(&mut smb)
        .unwrap();
    Body::from_smb(smb, false).unwrap()
}

#[test]
fn two_overlapping_boxes() {
    all_fixes();
    let a = || make_box([0.0, 0.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
    let b = || make_box([1.0, 1.0, 1.0], [2.0, 2.0, 2.0]).unwrap();
    let u = boolean(a(), b(), BooleanOp::Union).unwrap().unwrap();
    assert!(near(volume(&u), 15.0), "{}", volume(&u));
    assert!(u.is_manifold_solid().unwrap());
    let d = boolean(a(), b(), BooleanOp::Subtract).unwrap().unwrap();
    assert!(near(volume(&d), 7.0), "{}", volume(&d));
    let i = boolean(a(), b(), BooleanOp::Intersect).unwrap().unwrap();
    assert!(near(volume(&i), 1.0), "{}", volume(&i));
}

/// A pocket cut into a block's top that stops a wall `w` short of the block's side, the two
/// boxes made as the app makes them (tangency-labs/solidcraft#27209): each a rectangle extruded
/// up, the pocket from z = 0.17 by 0.25 - 0.17 (a rounding under 0.08), and every tolerance
/// 0.00002, as they reach the kernel. The pocket's wall is parallel to the side, so the wall
/// between them is kept wherever it is wider than the 0.00001 within which two places are one
/// (0.6 x 0.4 x 0.25 less 0.1 x (0.1 - w) x 0.08, or 0.0592 + 0.1 * 0.08 * w), and merged into
/// the side at 0.00001 (0.0592). At exactly the tolerance the pocket's rim corners lie the
/// tolerance off the block's top edge, their drop a rounding past it: the edge was once left
/// unsplit under the rim's use, and the body failed its own check (a use trimmed to
/// [0.375, 0.625] of an edge on [0, 1]). Each row is checked in full and as a record.
#[test]
fn a_pocket_a_tolerance_short_of_a_blocks_side_is_cut_on_both_sides_of_the_tolerance() {
    all_fixes();
    let tolerance = 0.00002;
    let made = |[x0, y0, x1, y1]: [f64; 4], z: f64, height: f64| {
        let p = [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]];
        let rectangle: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect();
        let body = extrude(
            &rectangle,
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let (mut record, _) = body.to_record().unwrap();
        record.tolerance = tolerance;
        for edge in &mut record.edges {
            edge.tolerance = tolerance;
        }
        for vertex in &mut record.vertices {
            vertex.tolerance = tolerance;
        }
        Body::from_record(&record, true).unwrap().0
    };
    let (block, pocket) = (0.6 * 0.4 * 0.25, 0.1 * 0.1 * 0.08);
    // Just past the tolerance (by 1e-10, far more than the drop's rounding) the rim corners are
    // off the block's top edge: the edge stays whole and the wall is kept. A
    // split taken any looser than the tolerance to its rounding would put a vertex on that edge.
    let w = tolerance + 1e-10;
    let cut = boolean(
        made([0.0, 0.0, 0.6, 0.4], 0.0, 0.25),
        made([0.5, 0.15, 0.6 - w, 0.25], 0.17, 0.25 - 0.17),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap_or_else(|| panic!("w = {w}: the cut is empty"));
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "w = {w}: {}", report.text);
    let (record, _) = cut
        .to_record()
        .unwrap_or_else(|e| panic!("w = {w}: no record: {e:?}"));
    for y in [0.15, 0.25] {
        let drop = [0.6, y, 0.25];
        assert!(
            !record.vertices.iter().any(|v| (0..3)
                .map(|i| (v.point[i] - drop[i]) * (v.point[i] - drop[i]))
                .sum::<f64>()
                < w * w / 4.0),
            "w = {w}: the block's top edge is split at y = {y}"
        );
    }
    let want = block - pocket + 0.1 * 0.08 * w;
    let got = volume(&cut);
    assert!(
        (got - want).abs() <= 1e-12,
        "w = {w}: volume {got:.15} != {want:.15}"
    );
    // A wall kept: the block (6 faces, 12 edges, 8 vertices) and the pocket's 5 faces, 12 edges
    // and 8 vertices, its rim an inner loop of the top. Merged into the side: the top a U, the
    // pocket's 4 faces, its rim's 2 outer corners and floor's 2 on the block's top edge and the
    // side's (V - E + F = 2). An extra split of an edge adds a vertex and an edge to either.
    let (kept_counts, merged_counts) = ([11, 24, 16], [10, 24, 16]);
    let mut counts = vec![(w, cut.counts().unwrap(), kept_counts)];
    for (w, kept) in [
        (0.00001, false),
        (0.000019999, true),
        (0.00002, true),
        (0.000025, true),
        (0.00003, true),
        (0.00004, true),
        (0.0001, true),
    ] {
        let cut = boolean(
            made([0.0, 0.0, 0.6, 0.4], 0.0, 0.25),
            made([0.5, 0.15, 0.6 - w, 0.25], 0.17, 0.25 - 0.17),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap_or_else(|| panic!("w = {w}: the cut is empty"));
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "w = {w}: {}", report.text);
        cut.to_record()
            .unwrap_or_else(|e| panic!("w = {w}: no record: {e:?}"));
        let want = block - pocket + if kept { 0.1 * 0.08 * w } else { 0.0 };
        let got = volume(&cut);
        assert!(
            (got - want).abs() <= 1e-12,
            "w = {w}: volume {got:.15} != {want:.15}"
        );
        let expected = if kept { kept_counts } else { merged_counts };
        counts.push((w, cut.counts().unwrap(), expected));
    }
    assert!(
        counts.iter().all(|(_, got, want)| got == want),
        "faces, edges, vertices (got, want): {counts:?}"
    );
}

/// Turned about the upright, the walls of a block and of a pocket that stops exactly the
/// tolerance, 0.00002, short of its side are parallel only to rounding, so nothing tells the two
/// apart but the pocket's corners at the block's top edge (tangency-labs/solidcraft#27209). Split
/// there, the first block is the block less the pocket; left whole, the full check refused it. The
/// second lost the wall between the pocket and the side. Each is cut in one run,
/// certified or not, checked in full as read back from its record.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands, not ops computing geometry
fn a_turned_pocket_a_tolerance_short_of_a_blocks_side_keeps_the_wall() {
    all_fixes();
    let (sin, cos) = det::sin_cos(0.3_f64);
    let made = |[x0, y0, x1, y1]: [f64; 4], z: f64, height: f64| {
        let p = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
            .map(|[x, y]| [x * cos - y * sin, x * sin + y * cos, z]);
        let rectangle: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let body = extrude(&rectangle, up, height, 0.0, DraftCorner::Curvature, true).unwrap();
        let (record, _) = body.to_record().unwrap();
        Body::from_record(&record, true).unwrap().0
    };
    for ([x, y, z], [x0, x1, y0], floor) in [
        ([4.5, 6.0, 2.8], [1.125, 2.7, 1.8], 1.12),
        ([4.5, 6.0, 2.8], [1.35, 3.15, 1.8], 1.12),
    ] {
        let wall = y - 0.00002;
        for certified in [false, true] {
            let cut = session::certifying(certified, || {
                boolean(
                    made([0.0, 0.0, x, y], 0.0, z),
                    made([x0, y0, x1, wall], floor, z - floor),
                    BooleanOp::Subtract,
                )
            })
            .unwrap()
            .unwrap();
            let (record, _) = cut.to_record().unwrap();
            let read = Body::from_record(&record, true).unwrap().0;
            let report = read.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "x0 = {x0}: {}", report.text);
            assert_eq!(cut.counts().unwrap()[0], 11, "x0 = {x0}");
            let whole = x * y * z;
            let want = whole - (x1 - x0) * (wall - y0) * (z - floor);
            let got = volume(&cut);
            assert!((got - want).abs() <= 1e-12 * whole, "{got} != {want}");
        }
    }
}

/// Two blocks with a pocket cut into the top whose corner stops the tolerance, 0.00002, short of
/// the block's side, the pocket's wall there turned from the side by a few millionths of a radian
/// (tangency-labs/solidcraft#27209). Turned by 2.6 or 4.3, the wall is not told apart from the side by
/// a tighter tolerance, as over the block's box the two planes could meet; its corner splits the
/// block's top edge and the full check refuses the body. The cut runs once more with that edge left
/// whole, and is right: the block less the pocket. Turned by 1 or 2 in a short block, the planes
/// stay apart, the tolerance is tightened, and one run builds it (#32094). They are cut as a design
/// that does not certify its geometry is, the app's default. A cut whose first answer stands (a
/// stopped cut's does) and one that splits no edge so run once, and so do the same blocks with the
/// wall parallel to the side, built at once.
#[test]
fn a_cut_refused_after_a_split_at_the_tolerance_runs_again_without_the_split() {
    all_fixes();
    // a prism as the app makes it: a profile extruded from its foot, read back
    let made = |profile: [[f64; 2]; 4], z: f64, top: f64| {
        let p = profile.map(|[x, y]| [x, y, z]);
        let lines: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let body = extrude(&lines, up, top - z, 0.0, DraftCorner::Curvature, true).unwrap();
        let (record, _) = body.to_record().unwrap();
        Body::from_record(&record, true).unwrap().0
    };
    let valid = |cut: &Body| {
        let (record, _) = cut.to_record().unwrap();
        let read = Body::from_record(&record, true).unwrap().0;
        read.check(CheckLevel::All).unwrap().is_valid()
    };
    let runs = std::cell::Cell::new(0);
    // the pocket from x0 to x1 and from y0 to the wall, at `far` at x0 and `near` at x1, or at
    // `nearer` there with the block starting at `left`, not at 0
    for ([bx, by, top], [x0, x1, y0], [far, near], (left, nearer), floor) in [
        (
            [4.5, 6.0, 2.8],
            [0.45, 3.375, 1.8],
            [5.99998, 5.999974],
            (0.0, 5.999972395),
            1.12,
        ),
        (
            [0.6, 0.4, 0.25],
            [0.06, 0.45, 0.12],
            [0.39998, 0.3999796],
            (-4.0, 0.399978323),
            0.1,
        ),
    ] {
        let cut = |bx0: f64, [far, near]: [f64; 2]| {
            let block = [[bx0, 0.0], [bx, 0.0], [bx, by], [bx0, by]];
            runs.set(runs.get() + 1);
            session::certifying(false, || {
                let pocket = made([[x0, y0], [x1, y0], [x1, near], [x0, far]], floor, top);
                boolean(made(block, 0.0, top), pocket, BooleanOp::Subtract)
            })
        };
        for (bx0, wall, times) in [
            (left, [far, nearer], 2),
            (0.0, [far, near], 1),
            (0.0, [far, far], 1),
        ] {
            let whole = (bx - bx0) * by * top;
            runs.set(0);
            let body = session::settling_splits(
                || cut(bx0, wall),
                |r| matches!(r, Ok(Some(body)) if valid(body)),
                |_| true,
            )
            .unwrap()
            .unwrap();
            assert_eq!(runs.get(), times, "wall {wall:?}");
            assert!(valid(&body), "wall {wall:?}");
            assert_eq!(body.counts().unwrap()[0], 11, "wall {wall:?}");
            let pocket = (x1 - x0) * ((wall[0] + wall[1]) / 2.0 - y0) * (top - floor);
            let (want, got) = (whole - pocket, volume(&body));
            assert!((got - want).abs() <= 1e-12 * whole, "{got} != {want}");
        }

        // the first answer kept where it stands
        runs.set(0);
        session::settling_splits(|| cut(left, [far, nearer]), |_| true, |_| true)
            .unwrap()
            .unwrap();
        assert_eq!(runs.get(), 1, "wall {far} {nearer}");

        // the pocket half as long: nothing near the side, so nothing to do another way
        runs.set(0);
        let half = (y0 + near) / 2.0;
        session::settling_splits(|| cut(left, [half, half]), |_| false, |_| true)
            .unwrap()
            .unwrap();
        assert_eq!(runs.get(), 1, "wall {half}");
    }
}

/// A ring cut out of a cone's base (radius 30000, height 40000) by a coaxial cylinder of radius
/// 30000 - d, with the made bodies' own tolerances (tangency-labs/solidcraft#33013's ring):
/// its volume is pi (4 r d^2 / 3 + 4 d^3 / 9), r = 30000 - d (pi times the integral of
/// (30000 - 3z/4)^2 - r^2 for z up to 4d/3). At d = 0.00002, their intersection tolerance,
/// the cone base's seam vertex (30000, 0, 0) lies exactly the tolerance off the cylinder's
/// seam: split there, the seam
/// tied the two circles together and the ring had no volume. With the cylinder turned a quarter
/// about its axis its seam lies far from that vertex, and the ring is the same. The ring exactly
/// the tolerance wide is measured, not checked in full: its two bottom circles lie the
/// tolerance apart, as the rim edge and the block's edge do in the pocket rows above; at twice
/// it the full check is taken too.
#[test]
fn a_ring_a_tolerance_wide_keeps_its_volume() {
    all_fixes();
    for (d, full_check) in [(0.00002, false), (0.00004, true)] {
        let r = 30000.0 - d;
        let exact = PI * (4.0 * r * d * d / 3.0 + 4.0 * d * d * d / 9.0);
        for turned in [false, true] {
            let cone = make_cone([0.0, 0.0, 0.0], 30000.0, 0.0, 40000.0).unwrap();
            let cut = solidcore_ops::make_cylinder([0.0, 0.0, -10000.0], r, 60000.0).unwrap();
            if turned {
                cut.transform(&[
                    [0.0, 1.0, 0.0, 0.0],
                    [-1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
                .unwrap();
            }
            let ring = boolean(cone, cut, BooleanOp::Subtract)
                .unwrap()
                .unwrap_or_else(|| panic!("d {d} turned {turned}: the cut is empty"));
            if full_check {
                let report = ring.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "d {d} turned {turned}: {}", report.text);
            }
            let m = ring
                .mass_properties(1e-8)
                .unwrap_or_else(|e| panic!("d {d} turned {turned}: {e:?}"));
            assert!(
                (m.volume - exact).abs() <= 1e-6 * exact,
                "d {d} turned {turned}: volume {} where it is {exact}",
                m.volume
            );
        }
    }
}

/// The roofs touch at x = 0. For a positive gap they share only the
/// vertical edge, even when the local curvature check accepts them as
/// coincident (#32311). The cutter covers the overlap in both cases.
#[test]
fn subtract_extrusions_with_a_shared_tangent_edge() {
    fn roof(width: f64, sag: f64, floor: f64, z: f64) -> Body {
        let span = width / 30.0;
        let y = -sag * (span * span);
        let a = [-width, y, z];
        let b = [0.0, 0.0, z];
        let c = [0.0, floor, z];
        let d = [-width, floor, z];
        let line = |start, end| Curve::Line { start, end };
        let body = extrude(
            &[
                Curve::Nurbs {
                    degree: 2,
                    points: vec![
                        [-width, y, z, 1.0],
                        [-width / 2.0, 0.0, z, 1.0],
                        [0.0, 0.0, z, 1.0],
                    ],
                    knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                },
                line(b, c),
                line(c, d),
                line(d, a),
            ],
            [0.0, 0.0, 1.0],
            10.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        body
    }

    all_fixes();
    for (width, delta) in [(36., 0.), (36., 0.01), (36., 3e-5), (42., 3e-5)] {
        let sag = 0.2 + delta;
        let cut = boolean(
            roof(width, sag, -10., 5.),
            roof(30., 0.2, -20., 0.),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        assert!(cut.check(CheckLevel::All).unwrap().is_valid());
        // Integrate 10 - sag * (x / 30)^2. The cutter covers the
        // lower five units of the sweep over its full width of 30.
        let section = |w: f64| 10. * w - sag * w * w * w / 2700.;
        let expected = 10. * section(width) - 5. * section(30.);
        let volume = cut.volume(1e-9).unwrap();
        assert!(
            (volume - expected).abs() < 1e-8,
            "{width} {delta}: {volume} vs {expected}"
        );
    }

    // The same cuts of bodies read back from their records, which hold each
    // swept wall as a plain B-spline surface (#36877). The section and the
    // overlap are unchanged, so the volume is the one worked out above.
    let reload = |body: Body| {
        let (record, _) = body.to_record().unwrap();
        Body::from_record(&record, true).unwrap().0
    };
    for delta in [0., 0.01, 3e-5] {
        let sag = 0.2 + delta;
        let cut = boolean(
            reload(roof(36., sag, -10., 5.)),
            reload(roof(30., 0.2, -20., 0.)),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        assert!(cut.check(CheckLevel::All).unwrap().is_valid());
        let section = |w: f64| 10. * w - sag * w * w * w / 2700.;
        let expected = 10. * section(36.) - 5. * section(30.);
        let volume = cut.volume(1e-9).unwrap();
        assert!(
            (volume - expected).abs() < 1e-8,
            "reloaded {delta}: {volume} vs {expected}"
        );
    }
}

/// A coarse operand can carry a wide tolerance on an edge well away from the join.
/// The copied edge lies on two planes. Its endpoint may be displaced from the edge and
/// the third plane while the exact boundary of the box is unchanged.
#[test]
fn a_union_keeps_a_carried_edge_within_the_results_tolerance_limit() {
    use solidcore::geom::tol::LARGE_SMALL_SIZE_RATIO;

    all_fixes();
    let fine = make_box([0.0, 0.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
    let fine_tolerance = fine.to_record().unwrap().0.tolerance;
    let (mut coarse, _) = make_box([1.0, 1.0, 1.0], [2.0, 2.0, 2.0])
        .unwrap()
        .to_record()
        .unwrap();
    coarse.tolerance = 4.0 * fine_tolerance;
    for edge in &mut coarse.edges {
        edge.tolerance = coarse.tolerance;
    }
    for vertex in &mut coarse.vertices {
        vertex.tolerance = coarse.tolerance;
    }
    let wide = 2.0 * LARGE_SMALL_SIZE_RATIO * fine_tolerance;
    let edge = coarse
        .edges
        .iter_mut()
        .find(|edge| {
            edge.vertices
                .iter()
                .all(|&v| coarse.vertices[v as usize].point[0] == 3.0)
        })
        .unwrap();
    edge.tolerance = wide;
    for v in edge.vertices {
        coarse.vertices[v as usize].tolerance = wide;
    }
    let [displaced, fixed] = edge.vertices.map(|v| v as usize);
    let fixed = coarse.vertices[fixed].point;
    for delta in [0.0, 0.001] {
        let mut operand = coarse.clone();
        let vertex = &mut operand.vertices[displaced];
        vertex.point[0] -= delta;
        let point = vertex.point;
        let gap = 3.0 - point[0];
        let (operand, _) = Body::from_record(&operand, true).unwrap();
        assert!(operand.check(CheckLevel::All).unwrap().is_valid());

        let joined = boolean(fine.copy().unwrap(), operand, BooleanOp::Union)
            .unwrap()
            .unwrap();
        // The overlap is a unit cube. Both boxes keep all six faces. Two original
        // corners are interior and six vertices lie on the intersection, so V = 20.
        // The boundary has one shell of genus zero, so E = V + F - 2 = 30.
        one_valid_solid_of_volume(&joined, [12, 30, 20], 2.0 * 8.0 - 1.0, 1e-10);
        let (result, _) = joined.to_record().unwrap();
        assert_eq!(result.shells.len(), 1);
        assert_eq!(result.tolerance, fine_tolerance);
        let kept_edge = result
            .edges
            .iter()
            .find(|edge| {
                let [a, b] = edge.vertices.map(|v| result.vertices[v as usize].point);
                [a, b] == [point, fixed] || [b, a] == [point, fixed]
            })
            .unwrap();
        let kept_vertex = result.vertices.iter().find(|v| v.point == point).unwrap();
        // The vertex check requires twice the gap to x = 3. The record stores twice
        // that local zone width as its intersection tolerance. The kept edge covers
        // the vertex bound as well.
        for width in [kept_edge.tolerance, kept_vertex.tolerance] {
            assert!(width >= 4.0 * gap, "{width} for gap {gap}");
            assert!(width < LARGE_SMALL_SIZE_RATIO * fine_tolerance);
        }
    }
}

/// The public repro in solidcraft#20408 joins two swept parts along their matching collars.
#[test]
fn a_union_of_overlapping_collars_keeps_both_input_bodies() {
    all_fixes();
    let a = Body::from_smb(include_bytes!("data/issue_20408_hoop.smb").to_vec(), false).unwrap();
    let b = Body::from_smb(include_bytes!("data/issue_20408_back.smb").to_vec(), false).unwrap();
    let before = [volume(&a), volume(&b)];
    let joined = union_copies(&a, &b).unwrap().unwrap();
    assert_eq!(joined.solid_count().unwrap(), 1);
    assert!(joined.check(CheckLevel::Geometry).unwrap().is_valid());
    // The operands overlap in their coaxial 1.3 mm-radius collars over exactly 2 mm.
    let overlap = PI * 1.3 * 1.3 * 2.0;
    assert!(near(volume(&joined), before[0] + before[1] - overlap));
    assert_eq!(joined.counts().unwrap(), [25, 70, 46]);
    // The outside of the surviving collar at x=4.75 + 1.3 is 0.1 mm from the probe.
    let (_, order) = joined.to_record().unwrap();
    let faces: Vec<usize> = (0..25).collect();
    let closest = joined
        .closest_to_point(&order, &faces, &[], [6.15, 15.25, 18.375])
        .unwrap()
        .unwrap();
    assert!(near(closest.distance, 0.1));
    assert!(near(volume(&a), before[0]));
    assert!(near(volume(&b), before[1]));
}

#[test]
fn apart_boxes_intersect_in_nothing() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let b = make_box([5.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    assert!(boolean(a, b, BooleanOp::Intersect).unwrap().is_none());
}

#[test]
fn a_list_unions_level_by_level() {
    all_fixes();
    let boxes = (0..5)
        .map(|i| make_box([f64::from(i), 0.0, 0.0], [1.5, 1.0, 1.0]).unwrap())
        .collect();
    let u = union_all(boxes).unwrap();
    assert!(near(volume(&u), 5.5), "{}", volume(&u));
    assert_eq!(union_all(Vec::new()).unwrap_err(), Error::Argument);
}

/// #26689: the join of 40 patterned thread coils. Its first 12 bodies meet at the last level
/// of `union_all` as these two bodies (96 and 36 faces), whose coils cross. `boolean` unites
/// them; `union_all` refused them with "the end vertex given has no shell in the region given".
/// Both must build the same body. The list in the other order copies faces the other way and
/// builds other faces, so it must enclose the same volume; that volume lies between the larger
/// body's and the sum of both, as the coils overlap.
#[test]
fn union_all_unites_two_crossing_coil_stacks_as_boolean_does() {
    all_fixes();
    let pair = || {
        [
            smb_gz(include_bytes!("data/issue_26689_coils_a.smb.gz")),
            smb_gz(include_bytes!("data/issue_26689_coils_b.smb.gz")),
        ]
    };
    let [a, b] = pair();
    let (va, vb) = (volume(&a), volume(&b));
    let by_boolean = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    let by_list = union_all(pair().into()).unwrap_or_else(|e| panic!("union_all: {e:?}"));
    assert_eq!(by_list.solid_count().unwrap(), 1);
    let report = by_list.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(by_list.counts().unwrap(), by_boolean.counts().unwrap());
    assert!(near(volume(&by_list), volume(&by_boolean)));
    let v = volume(&by_list);
    assert!(va.max(vb) < v && v < va + vb, "{v} against {va} and {vb}");
    let [a, b] = pair();
    let reversed = union_all(vec![b, a]).unwrap_or_else(|e| panic!("union_all b, a: {e:?}"));
    assert_eq!(reversed.solid_count().unwrap(), 1);
    assert!(near(volume(&reversed), v));
}

/// #26689: the join of the first 14 of those coils meets at the last level of `union_all` as
/// these two bodies (93 and 53 faces), each of which passes the validity check. Their union
/// builds a 2D curve that fails `SmBSplineCurve` Test #13 (`Bad CurveCusp`), a failure despite
/// the word "Warning" in its text (`labels.rs`, `WARNINGS`). `union_all` must give a valid
/// body or refuse with the test the result fails, never return a body the check refuses.
#[test]
fn union_all_never_returns_a_union_the_check_refuses() {
    all_fixes();
    let a = smb_gz(include_bytes!("data/issue_26689_coils14_a.smb.gz"));
    let b = smb_gz(include_bytes!("data/issue_26689_coils14_b.smb.gz"));
    for operand in [&a, &b] {
        let report = operand.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);
    }
    match union_all(vec![a, b]) {
        Ok(united) => {
            let report = united.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{}", report.text);
        }
        Err(e) => assert!(e.not_solid_test().is_some(), "{e:?}"),
    }
}

/// #27212: a torus of radii 300 and 80 about z cut by a box over y > -1e-5, whose face passes
/// that far beside the torus's axis, so the cut runs 1e-5 beside two of its meridians, the
/// seams of its faces, at a tolerance of 2e-5. The cleanup of the cut's curves proved the run
/// along each seam again on each pass over a growing interval, past the proof's piece
/// limit; it now proves only what each pass adds (the cut took 6.3 s in a release build,
/// now 2.9 s). The answer is as before: the half torus y < 0, π²Rr², less the slab
/// -1e-5 < y < 0, whose section is the torus's two discs of radius r (to the slab's
/// thickness squared): one valid solid of 3 faces, 3 edges and 2 vertices.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_torus_cut_a_hair_beside_its_axis_keeps_the_half_less_the_slab() {
    all_fixes();
    let (big, small, off) = (300.0, 80.0, 1e-5);
    let reach = 1.15 * (big + small);
    let torus = solidcore_ops::make_torus([0.0; 3], big, small).unwrap();
    let tool = make_box(
        [-reach, -off, -reach],
        [2.0 * reach, reach + off, 2.0 * reach],
    )
    .unwrap();
    let cut = boolean(torus, tool, BooleanOp::Subtract).unwrap().unwrap();
    let want = PI * PI * big * small * small - 2.0 * PI * small * small * off;
    one_valid_solid_of_volume(&cut, [3, 3, 2], want, 1e-9);
}

/// Two 2° wedges of a ring (radii 4 to 10, 4 high) grooved by a whole turn of a torus (radii
/// 7 and 1, its centre circle in the top face), the second the first's mirror image in the
/// plane at 2°, both through their records: they meet in that plane only, and their union is
/// 4/360 of the grooved ring, V = (4/360)(π(10² − 4²)·4 − π²·7·1²) (a half torus of the
/// groove: π²Rr²). The groove's face is a sliver of a whole turn, which the face's box from its
/// surface (the whole control net) boxes as the whole ring, and the mirror image's faces come
/// back from its record over their surfaces' whole domains. So the first wedge and its own copy
/// a quarter turn on, apart from it, paired every face of each with the other's groove; boxed
/// by what the faces hold, they pair none.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and checks, not ops computing geometry
fn wedges_of_a_grooved_ring_unite_and_wedges_apart_pair_no_faces() {
    all_fixes();
    let step = 2f64.to_radians();
    let p = |x: f64, z: f64| [x, 0.0, z];
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let section = [
        line(p(4.0, 0.0), p(10.0, 0.0)),
        line(p(10.0, 0.0), p(10.0, 4.0)),
        line(p(10.0, 4.0), p(4.0, 4.0)),
        line(p(4.0, 4.0), p(4.0, 0.0)),
    ];
    let wedge = revolve(&section, [0.0; 3], [0.0, 0.0, 1.0], step, true).unwrap();
    let tube = [Curve::Arc {
        center: [7.0, 0.0, 4.0],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 1.0,
        start: 0.0,
        end: TAU,
    }];
    let torus = revolve(&tube, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    let a = boolean(wedge, torus, BooleanOp::Subtract).unwrap().unwrap();
    let b = a.copy().unwrap();
    // the reflection in the plane through z at 2°: I - 2nn', n = (-sin, cos, 0)
    let (s, c) = det::sin_cos(step);
    let (nx, ny) = (-s, c);
    b.transform(&[
        [1.0 - 2.0 * nx * nx, -2.0 * nx * ny, 0.0, 0.0],
        [-2.0 * nx * ny, 1.0 - 2.0 * ny * ny, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    // the first wedge a quarter turn on, apart from the first: no face of one meets the other
    let far = a.copy().unwrap();
    far.transform(&[
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let (ra, rb) = (a.to_record().unwrap().0, b.to_record().unwrap().0);

    let mut k = solidcore::Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..solidcore::Kernel::default()
    };
    let mut pairs_of = |x: &Record, y: &Record| {
        let (kx, _) = solidcore_convert::brep::to_kernel(&mut k, x, true).unwrap();
        let (ky, _) = solidcore_convert::brep::to_kernel(&mut k, y, true).unwrap();
        let before = k.work_counters.face_pairs();
        solidcore::boolean::api_brep::boolean_union(&mut k, kx, ky).unwrap();
        k.work_counters.face_pairs() - before
    };
    let apart = pairs_of(&ra, &far.to_record().unwrap().0);
    assert_eq!(
        apart, 0,
        "the wedges a quarter turn apart paired {apart} faces"
    );

    let (ua, _) = Body::from_record(&ra, true).unwrap();
    let (ub, _) = Body::from_record(&rb, true).unwrap();
    let u = union_all(vec![ua, ub]).unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 1);
    let want = 4.0 / 360.0 * (PI * (100.0 - 16.0) * 4.0 - PI * PI * 7.0);
    assert!(near(volume(&u), want), "{}, closed form {want}", volume(&u));
}

/// A plate 42 x 42 x 5 at `x0` along x with a pocket 2 deep cut into its top: a 41 x 41 square
/// with corners rounded to 4, 0.5 in from each side (tangency-labs/solidcraft#22034). Its
/// volume is 42² · 5 − 2 (41² − (4 − π) 4²) = 5586 − 32π.
fn pocketed_plate(x0: f64) -> Body {
    let v = |x: f64, y: f64| Vec2::new(x0 + x, y);
    let (r, a, b) = (4.0, 0.5, 41.5);
    let arc = |c: Vec2, start: f64| Seg2::Arc {
        center: c,
        radius: r,
        start,
        sweep: PI / 2.0,
    };
    let line = |p: Vec2, q: Vec2| Seg2::Line { a: p, b: q };
    let pocket = Loop2 {
        segs: vec![
            line(v(a + r, a), v(b - r, a)),
            arc(v(b - r, a + r), -PI / 2.0),
            line(v(b, a + r), v(b, b - r)),
            arc(v(b - r, b - r), 0.0),
            line(v(b - r, b), v(a + r, b)),
            arc(v(a + r, b - r), PI / 2.0),
            line(v(a, b - r), v(a, a + r)),
            arc(v(a + r, a + r), PI),
        ],
    };
    let region = Region2 {
        outer: pocket,
        holes: vec![],
    };
    let tool = extrude_planar_regions(&Plane::XY, &[region], 3.0, 5.0).unwrap();
    let plate = make_box([x0, 0.0, 0.0], [42.0, 42.0, 5.0]).unwrap();
    boolean(plate, tool, BooleanOp::Subtract).unwrap().unwrap()
}

/// tangency-labs/solidcraft#22034: a join of copies of a pocketed plate side by side. Each union
/// carries the trims of the faces it copies from the other operand, and proves each carried
/// trim within its edge's tolerance at equal parameters first (`copy_uv_trim_curves_of_other_face`).
/// Every such trim is an exact copy with its edge's own structure: an arc of the pocket's
/// floor (a trim on a plane with the arc's knots and weights), an arc of a rounded corner along
/// its cylinder's first or last row, a line of a corner along its first or last column. So
/// each is proved from its control points at once, and none is bisected
/// (`same_parameter_bisections`): bisected, each was cut down to pieces whose bound came just
/// under its tolerance, and a join of 16 copies gated 768 such trims. The join is the four
/// plates' volumes, `4 (5586 − 32π)`, as one solid.
///
/// Its counts. One plate is a box less a pocket open at the top. The box has its 6 faces, 12
/// edges and 8 vertices, its top face holding the pocket's opening as an inner loop. The
/// pocket adds 9 faces (its floor, 4 straight walls, 4 quarter-cylinder corners, none closed
/// round so none with a seam), 24 edges (8 round its opening, 8 round its floor, 8 vertical
/// where a wall meets a corner) and 16 vertices (8 at the opening, 8 at the floor): 15 faces,
/// 36 edges, 24 vertices (`V − E + F − (L − F) = 24 − 36 + 15 − 1 = 2`). Side by side, each pair
/// of neighbours touches over a whole 42 x 5 face: both go, and the boolean merges faces
/// on one surface across an edge both sides of which it keeps, so each plane of the row's
/// outside (top, bottom, front, back) is one face, each of its edges along the row one
/// edge and the vertices where the plates met are gone (as the issue's 16 plates give
/// `6 + 16 · 9 = 150` faces). The row is one box of 6 faces, 12 edges and 8 vertices, its top
/// holding the 4 openings, with 4 pockets: `6 + 4 · 9 = 42` faces, `12 + 4 · 24 = 108` edges,
/// `8 + 4 · 16 = 72` vertices (`72 − 108 + 42 − 4 = 2`).
///
/// Its trims against their surfaces. Every trim the join holds (each face's trim of an edge,
/// where the unions carried or made one) is within its edge's tolerance of the edge curve at
/// equal parameters: `sup |C(t) − S(W(t))| <= tol` over the edge's interval, by the proved
/// bound that gates a carried trim (`trim_same_parameter_gap_bound_within`), here on the join
/// itself. A UV line on a plane under a line edge has no exact data for that bound (a UV
/// line's rounding moves its parameters); there `C(t) − S(W(t))` is affine in `t`, so its
/// length is largest at an end of the interval, and the gap is the larger end gap plus each
/// line's evaluation slack (`line_evaluation_slack`).
#[test]
#[allow(clippy::disallowed_methods)] // the test's check of its trims, not ops computing geometry
fn a_join_of_pocketed_plates_proves_its_carried_trims_without_bisecting_them() {
    use solidcore::curve::curve::CurveKind;
    use solidcore::query::curve_surface_gap::{
        line_evaluation_slack, trim_same_parameter_gap_bound_within,
    };
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::edgeuse;
    use solidcore::Point2;

    all_fixes();
    let plates: Vec<Body> = (0..4)
        .map(|i| pocketed_plate(42.0 * f64::from(i)))
        .collect();
    let one = 5586.0 - 32.0 * PI;
    assert!(near(volume(&plates[0]), one), "{}", volume(&plates[0]));

    let mut k = solidcore::Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..solidcore::Kernel::default()
    };
    let mut held: Vec<_> = plates
        .iter()
        .map(|p| {
            let record = p.to_record().unwrap().0;
            solidcore_convert::brep::to_kernel(&mut k, &record, true)
                .unwrap()
                .0
        })
        .collect();
    k.work_counters.reset();
    // (the union of each pair of neighbours, then of the two pairs, as `union_all` pairs them)
    while held.len() > 1 {
        let mut next = Vec::new();
        let mut it = held.into_iter();
        while let (Some(a), Some(b)) = (it.next(), it.next()) {
            next.push(solidcore::boolean::api_brep::boolean_union(&mut k, a, b).unwrap());
        }
        held = next;
    }
    assert!(
        k.work_counters.trim_deviation_bounds() > 0,
        "no carried trim was gated"
    );
    assert_eq!(
        k.work_counters.same_parameter_bisections(),
        0,
        "of {} carried trims gated",
        k.work_counters.trim_deviation_bounds()
    );

    // the join's counts, as derived above
    let joined = &held[0];
    assert_eq!(
        [
            joined.face_list().len(),
            joined.edge_list().len(),
            joined.vertex_list().len()
        ],
        [42, 108, 72]
    );
    // every trim of the join within its edge's tolerance of the edge curve at equal parameters
    // (each trim once: an edge use without its own reads its mate's)
    let mut held_by = Vec::new();
    let mut ends_only = 0;
    for &e in joined.edge_list() {
        let rec = joined.edge(e).unwrap();
        let (tol, ivl) = (rec.tolerance, rec.interval);
        let range = [ivl.min(), ivl.max()];
        let curve = rec.curve.as_ref().unwrap();
        for &eu in &rec.edgeuses {
            let (Some(trim), Some(holder)) = edgeuse::p1::uv_trim_curve(joined, eu).unwrap() else {
                continue;
            };
            if held_by.contains(&holder) {
                continue;
            }
            held_by.push(holder);
            let f = edgeuse::p1::face(joined, holder).unwrap().unwrap();
            let surface = joined.face(f).unwrap().surface.as_ref().unwrap();
            let gap = trim_same_parameter_gap_bound_within(
                &k,
                surface,
                curve,
                trim,
                range,
                1e-3 * tol,
                [tol, tol],
                None,
            )
            .unwrap();
            // A UV line on a plane, under a line edge: the bound has no exact data for a UV
            // line at equal parameters (its rounding moves its parameters). The plane is
            // affine in (u, v) and both lines are affine in t, so C(t) − S(W(t)) is affine in
            // t and its length is largest at an end of the interval: the gap is the larger
            // end gap, plus each line's evaluation slack.
            let gap = if let Some(g) = gap {
                g
            } else {
                assert!(
                    matches!(surface.kind(), SurfaceKind::Plane(_)),
                    "edge {e:?}: an unbounded trim off a plane"
                );
                let (CurveKind::Line(c), CurveKind::Line(w)) = (curve.kind(), trim.kind()) else {
                    panic!("edge {e:?}: an unbounded trim that is not a line under a line");
                };
                ends_only += 1;
                let end_gap = |t: f64| {
                    let uv = trim.evaluate_point(&k, t).unwrap();
                    let on = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    (curve.evaluate_point(&k, t).unwrap() - on).length()
                };
                end_gap(range[0]).max(end_gap(range[1]))
                    + line_evaluation_slack(c, false).unwrap()
                    + line_evaluation_slack(w, true).unwrap()
            };
            assert!(
                gap <= tol,
                "edge {e:?}: a trim {gap} from its curve at tolerance {tol}"
            );
        }
    }
    // (the join holds a trim where an operation made or carried one; the others are built
    // when read)
    assert!(
        ends_only < held_by.len(),
        "{} trims, {ends_only} lines bounded by their ends",
        held_by.len()
    );

    let u = union_all(plates).unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 1);
    assert_eq!(u.counts().unwrap(), [42, 108, 72]);
    assert!(near(volume(&u), 4.0 * one), "{}", volume(&u));
}

/// tangency-labs/solidcraft#22273: a slat, a box 9 x 200 x 3 joined with a cylinder of radius 2
/// and length 200 lying along the middle of its top face, its axis in that face, as the issue's
/// `slat.json` makes it (the cylinder an extruded circle whose seam is 0.6131 rad round from
/// `-x`, above the top). The union carries the cylinder's trims of its end circles, which it
/// split where they cross the top: on the cylinder's side each piece's trim runs along a piece
/// of its net's end row, with the piece's structure, not the whole row's. Each is now proved
/// from the control points of the row's restriction to the piece at once; before, each of the
/// four was bisected down to just under its tolerance, and the four took about 80% of the join
/// (`same_parameter_bisections`).
///
/// Its counts and volume. The cylinder's lower half lies inside the box (`|x| <= 2 < 4.5`,
/// `1 <= z <= 3`), so the union is the box and the upper half cylinder:
/// `V = 9 · 200 · 3 + π 2² · 200 / 2 = 5400 + 400π`. The cylinder's seam line (at 0.6131 rad
/// from `-x`, `z = 3 + 2 sin 0.6131 > 3`) is on the upper half, and the boolean keeps it as an
/// edge, so the half cylinder is two faces either side of it. Faces: the box's bottom and two
/// long sides, its top in two strips either side of the cylinder, its two ends each one face
/// with the half disc of the cylinder's cap on it (one plane), and the two faces of the half
/// cylinder: 9. Vertices: the box's 8 corners, the 4 where the cylinder meets the top at its
/// ends and the seam's 2 ends: 14. Edges: the box's 4 bottom and 4 vertical edges, its 2 long
/// top edges, 4 short top edges (from a corner to the cylinder at each end), the 2 lines where
/// the cylinder meets the top, the 2 half circles each in 2 arcs either side of the seam, and
/// the seam: 21 (`14 − 21 + 9 = 2`).
///
/// The four split arcs' trims. After the join, each of the four arcs (in the end planes
/// `y = ±100`, from where the circle meets the top, `z = 3`, to the seam's end above it) has
/// a trim on the cylinder's side, and each is asked the gate's question again on its own
/// (`trim_same_parameter_gap_bound_within` over the edge's interval, at the edge's tolerance,
/// the floor a thousandth of it): each is proved within the tolerance with no bisection, so
/// the union's zero bisections are not those trims going ungated.
#[test]
#[allow(clippy::disallowed_methods)] // the test's check of its trims, not ops computing geometry
fn a_slat_joined_with_a_cylinder_along_its_top_proves_the_split_circles_trims_without_bisecting() {
    use solidcore::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::edgeuse;

    all_fixes();
    let slat = || make_box([-4.5, -100.0, 0.0], [9.0, 200.0, 3.0]).unwrap();
    let knuckle = || {
        let circle = [Curve::Arc {
            center: [0.0, -100.0, 3.0],
            axis: [0.0, 1.0, 0.0],
            reference: [-1.0, 0.0, 0.0],
            radius: 2.0,
            start: 0.6131,
            end: 0.6131 + TAU,
        }];
        extrude(
            &circle,
            [0.0, 1.0, 0.0],
            200.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };

    let mut k = solidcore::Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..solidcore::Kernel::default()
    };
    let mut held = |b: Body| {
        let record = b.to_record().unwrap().0;
        solidcore_convert::brep::to_kernel(&mut k, &record, true)
            .unwrap()
            .0
    };
    let (a, b) = (held(slat()), held(knuckle()));
    k.work_counters.reset();
    let joined = solidcore::boolean::api_brep::boolean_union(&mut k, a, b).unwrap();
    assert!(
        k.work_counters.trim_deviation_bounds() > 0,
        "no carried trim was gated"
    );
    assert_eq!(
        k.work_counters.same_parameter_bisections(),
        0,
        "of {} carried trims gated",
        k.work_counters.trim_deviation_bounds()
    );

    // (the four split arcs' trims on the cylinder's side, each bounded on its own)
    let (mut arcs, mut held_by) = (0, Vec::new());
    for &e in joined.edge_list() {
        let rec = joined.edge(e).unwrap();
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        let (tol, ivl) = (rec.tolerance, rec.interval);
        let range = [ivl.min(), ivl.max()];
        let ends = range.map(|t| curve.evaluate_point(&k, t).unwrap());
        let in_an_end_plane = ends.iter().all(|p| (p.y.abs() - 100.0).abs() <= 1e-9);
        let (low, high) = (ends[0].z.min(ends[1].z), ends[0].z.max(ends[1].z));
        if !(in_an_end_plane && (low - 3.0).abs() <= 1e-9 && high > 3.1) {
            continue;
        }
        for &eu in &rec.edgeuses {
            let Some(f) = edgeuse::p1::face(&joined, eu).unwrap() else {
                continue;
            };
            let surface = joined.face(f).unwrap().surface.as_ref().unwrap();
            if matches!(surface.kind(), SurfaceKind::Plane(_)) {
                continue;
            }
            // (each trim once: an edge use without its own reads its mate's)
            let (Some(trim), Some(holder)) = edgeuse::p1::uv_trim_curve(&joined, eu).unwrap()
            else {
                continue;
            };
            if held_by.contains(&holder) {
                continue;
            }
            held_by.push(holder);
            let before = k.work_counters.same_parameter_bisections();
            let gap = trim_same_parameter_gap_bound_within(
                &k,
                surface,
                curve,
                trim,
                range,
                1e-3 * tol,
                [tol, tol],
                None,
            )
            .unwrap();
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "edge {e:?}: the split arc's trim was bisected"
            );
            assert!(
                gap.is_some_and(|g| g <= tol),
                "edge {e:?}: {gap:?} at tolerance {tol}"
            );
            arcs += 1;
        }
    }
    assert_eq!(arcs, 4, "the split arcs' trims on the cylinder's side");

    let u = boolean(slat(), knuckle(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 1);
    assert_eq!(u.counts().unwrap(), [9, 21, 14]);
    let want = 5400.0 + 400.0 * PI;
    assert!(near(volume(&u), want), "{}, closed form {want}", volume(&u));
}

/// The box the boolean pairs faces by holds the face (`proved_bounding_box`): it holds every
/// vertex of the face and the face's tight box (`SmFace::CalculateTightBoundingBox`, the face's
/// extreme points inside its trim), on faces whose trims do not bound them alone: a ball's
/// faces over its poles, a whole turn of a torus, a cylinder's band round its seam, a ball
/// with a hole through it (a face of inner loops only), a ball capped across its pole and the
/// grooved ring of the wedges above.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and checks, not ops computing geometry
fn the_box_a_face_is_paired_by_holds_the_face() {
    all_fixes();
    let ring = || {
        let tube = [Curve::Arc {
            center: [7.0, 0.0, 0.0],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 1.0,
            start: 0.0,
            end: TAU,
        }];
        revolve(&tube, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap()
    };
    let ball = || make_sphere([0.0; 3], 5.0).unwrap();
    let rod = || solidcore_ops::make_cylinder([0.0, 0.0, -8.0], 1.5, 16.0).unwrap();
    let pierced = boolean(ball(), rod(), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let capped = boolean(
        ball(),
        make_box([-6.0, -6.0, 3.0], [12.0, 12.0, 4.0]).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let grooved = boolean(
        solidcore_ops::make_cylinder([0.0, 0.0, -4.0], 10.0, 4.0).unwrap(),
        ring(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let mut k = solidcore::Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..solidcore::Kernel::default()
    };
    let mut proved = 0;
    for (name, body) in [
        ("ball", ball()),
        ("ring", ring()),
        ("rod", rod()),
        ("pierced", pierced),
        ("capped", capped),
        ("grooved", grooved),
    ] {
        let record = body.to_record().unwrap().0;
        let (mut b, _) = solidcore_convert::brep::to_kernel(&mut k, &record, true).unwrap();
        let faces: Vec<_> = solidcore::topology::brep::p1::faces(&b, None).unwrap();
        for f in faces {
            // every trim made, so that the narrowing to the trims is what is checked
            for lu in solidcore::topology::face::p4::upward_loopuses(&b, f, false, None).unwrap() {
                for eu in solidcore::topology::edgeuse::p1::loopuse_edgeuses(&b, lu).unwrap() {
                    let _ = solidcore::topology::edgeuse::p3::get_or_create_uv_trim_curve(
                        &k, &mut b, eu, false, false, true,
                    );
                }
            }
            let Some(bx) =
                solidcore::query::face::p1::proved_bounding_box(&k, &b, f, &mut None).unwrap()
            else {
                continue;
            };
            proved += 1;
            let tight =
                solidcore::query::face::p3::calculate_tight_bounding_box(&k, &b, f).unwrap();
            let slack = 1e-7;
            let inside = |p: solidcore::math::Point3| {
                [p.x, p.y, p.z]
                    .iter()
                    .enumerate()
                    .all(|(i, &x)| x >= bx.min_at(i) - slack && x <= bx.max_at(i) + slack)
            };
            for c in tight.corners() {
                assert!(
                    inside(c),
                    "{name} face {f:?}: tight box {tight:?} leaves {bx:?}"
                );
            }
            for v in solidcore::query::face::p2::face_vertices(&b, f, false, None).unwrap() {
                let p = solidcore::topology::vertex::point(&b, v).unwrap();
                assert!(inside(p), "{name} face {f:?}: vertex {p:?} outside {bx:?}");
            }
        }
    }
    assert!(proved >= 6, "only {proved} faces had a proved box");
}

#[test]
fn boxes_touching_along_an_edge_union_to_a_closed_body() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let b = make_box([1.0, 1.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let u = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    assert!(near(volume(&u), 2.0), "{}", volume(&u));
    assert_eq!(u.solid_count().unwrap(), 2);
}

/// tangency-labs/solidcraft#32209: two cubes of side s that overlap by e along an edge, their
/// tops and bottoms in one plane, at the origin and moved to (100000, -200000, 50000), square to
/// the axes and turned. Moved far away and turned, a corner's coordinates are rounded by more
/// than its offset from its own face's origin shows, so the corner was read as off that face and
/// the shared square's opposite corners were made one: the union was refused at 1.5e-5 to 2e-5.
///
/// The outline of the top is two squares less the square they share: three corners of each and
/// the two crossings, 8 vertices and 8 sides, of length 8 s - 4 e. So the solid has 8 walls, a
/// top and a bottom, 3 * 8 edges and 2 * 8 vertices. Its volume is 2 s³ - e² s, and its area
/// 2 (2 s² - e²) + s (8 s - 4 e). The area is held to half of the 4 e s of wall the overlap
/// takes away, which the volume is too coarse to show.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn cubes_overlapping_by_a_hair_along_an_edge_join_in_every_pose() {
    use solidcore_ops::affine::rotation;

    all_fixes();
    let mut wrong = Vec::new();
    for (axis, degrees) in [
        ([0.0, 0.0, 1.0], 0.0_f64),
        ([0.0, 0.0, 1.0], 30.0),
        ([1.0, 2.0, 3.0], 37.0),
        ([1.0, 0.0, 0.0], 45.0),
    ] {
        for to in [[0.0; 3], [100_000.0, -200_000.0, 50_000.0]] {
            let mut pose = rotation([0.0; 3], axis, degrees.to_radians()).unwrap();
            pose[3][..3].copy_from_slice(&to);
            for s in [0.2, 20.0, 20_000.0] {
                for e in [1.5e-5, 1.9e-5, 2e-5, 3e-5, 1e-4] {
                    let cube = |at: f64| {
                        let b = make_box([at, at, 0.0], [s; 3]).unwrap();
                        b.transform(&pose).unwrap();
                        b
                    };
                    let case = format!("s {s} e {e:e} turned {degrees} about {axis:?} at {to:?}");
                    let u = match boolean(cube(0.0), cube(s - e), BooleanOp::Union) {
                        Ok(Some(u)) => u,
                        Ok(None) => {
                            wrong.push(format!("{case}: empty"));
                            continue;
                        }
                        Err(err) => {
                            wrong.push(format!("{case}: {err}"));
                            continue;
                        }
                    };
                    let report = u.check(CheckLevel::All).unwrap();
                    let got = (u.solid_count().unwrap(), u.counts().unwrap());
                    let (v, a) = (u.volume(1e-11).unwrap(), u.area(1e-12).unwrap());
                    let want_v = 2.0 * s * s * s - e * e * s;
                    let want_a = 2.0 * (2.0 * s * s - e * e) + s * (8.0 * s - 4.0 * e);
                    if !(report.is_valid()
                        && got == (1, [10, 24, 16])
                        && (v - want_v).abs() <= 1e-9 * want_v
                        && (a - want_a).abs() <= 2.0 * e * s)
                    {
                        wrong.push(format!(
                            "{case}: solids and counts {got:?}, volume {v} of {want_v}, \
                             area {a} of {want_a}, {}",
                            report.text
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A 20 mm box with a closed void at its middle: a 10 mm cube void, or a sphere void of radius 5.
fn box_with_void(cube: bool) -> Body {
    let tool = if cube {
        make_box([5.0, 5.0, 5.0], [10.0, 10.0, 10.0]).unwrap()
    } else {
        make_sphere([10.0, 10.0, 10.0], 5.0).unwrap()
    };
    let b = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
    boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap()
}

#[test]
fn a_union_that_fills_a_void_is_the_whole_box() {
    all_fixes();
    // Every face of the void is deleted, and the region they joined is material. The tool's
    // faces lie on the void's, or inside the box's material, so none of them is copied in.
    let fillers = [
        (true, make_box([5.0, 5.0, 5.0], [10.0, 10.0, 10.0]).unwrap()),
        (true, make_box([4.0, 4.0, 4.0], [12.0, 12.0, 12.0]).unwrap()),
        (true, make_box([5.0, 4.0, 4.0], [12.0, 12.0, 12.0]).unwrap()),
        (false, make_sphere([10.0, 10.0, 10.0], 5.0).unwrap()),
        (false, make_sphere([10.0, 10.0, 10.0], 6.0).unwrap()),
        (
            false,
            make_box([5.0, 5.0, 5.0], [10.0, 10.0, 10.0]).unwrap(),
        ),
    ];
    for (n, (cube, filler)) in fillers.into_iter().enumerate() {
        let u = boolean(box_with_void(cube), filler, BooleanOp::Union)
            .unwrap()
            .unwrap();
        assert!(near(volume(&u), 8000.0), "filler {n}: {}", volume(&u));
        assert_eq!(u.counts().unwrap(), [6, 12, 8], "filler {n}");
        assert!(u.is_manifold_solid().unwrap(), "filler {n}");
        assert!(u.to_record().is_ok(), "filler {n}");
    }
    // A filler that leaves part of the void keeps that part: 20³ − 10 · 10 · 1.
    let part = make_box([6.0, 5.0, 5.0], [10.0, 10.0, 10.0]).unwrap();
    let u = boolean(box_with_void(true), part, BooleanOp::Union)
        .unwrap()
        .unwrap();
    assert!(near(volume(&u), 7900.0), "{}", volume(&u));
}

/// A cylinder cavity cut into a box whose side touches the box's y = 5 wall along a line (and
/// the x = 25 wall too, in the second cut), inside the box from z = 22.5 to 32.5. The contact
/// line leaves a slit loop in the wall, whose removal splits the box's shell from the cavity's.
/// The cavity's shell lies inside the box's, so both bound the one solid: its outer shell and
/// a void, as when the cavity is clear of the wall. The record has the exterior, the material
/// and the cavity, and two shells.
#[test]
fn a_cavity_touching_the_outside_along_a_line_is_one_solid_with_a_void() {
    for fixes in [false, true] {
        if fixes {
            all_fixes();
        }
        for base in [[30.0, 7.5, 22.5], [27.5, 7.5, 22.5]] {
            let b = make_box([25.0, 5.0, 12.5], [20.0, 30.0, 22.5]).unwrap();
            let cavity = solidcore_ops::make_cylinder(base, 2.5, 10.0).unwrap();
            let d = boolean(b, cavity, BooleanOp::Subtract).unwrap().unwrap();
            let expected = 20.0 * 30.0 * 22.5 - PI * 2.5 * 2.5 * 10.0;
            assert!(
                near(volume(&d), expected),
                "{base:?} fixes {fixes}: {}",
                volume(&d)
            );
            assert_eq!(d.solid_count().unwrap(), 1, "{base:?} fixes {fixes}");
            let (record, _) = d.to_record().unwrap();
            assert_eq!(
                (record.regions.len(), record.shells.len()),
                (3, 2),
                "{base:?} fixes {fixes}"
            );
        }
    }
}

#[test]
fn a_cube_on_a_void_is_kept_out_by_a_difference_and_shares_nothing_with_it() {
    all_fixes();
    let cube = || make_box([5.0, 5.0, 5.0], [10.0, 10.0, 10.0]).unwrap();
    // The faces bound material on opposite sides: a difference keeps them, so the box is
    // unchanged, and an intersection deletes them and leaves nothing.
    let d = boolean(box_with_void(true), cube(), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert!(near(volume(&d), 7000.0), "{}", volume(&d));
    assert_eq!(d.counts().unwrap(), [12, 24, 16]);
    assert!(boolean(box_with_void(true), cube(), BooleanOp::Intersect)
        .unwrap()
        .is_none());
}

/// A cylinder lying along a box's edge, tangent there to the box's face. The two faces leave the
/// edge together and part as the square of the distance over the cylinder's diameter, by less
/// the larger the cylinder, so the fixed steps off the edge took a large one's faces for
/// parallel (a zero sector, from 10 times the size) and for one surface (coincident faces,
/// from 100 times). The union is the two solids touching along that line, at 1 to 1000 times
/// the size, in either order.
#[test]
fn a_large_cylinder_resting_on_a_box_edge_unions() {
    all_fixes();
    for k in [1.0, 10.0, 40.0, 100.0, 1000.0] {
        let cylinder =
            || solidcore_ops::make_cylinder([0.0, 15.0 * k, 2.5 * k], 7.5 * k, 25.0 * k).unwrap();
        let block = || make_box([0.0, 0.0, 0.0], [5.0 * k, 7.5 * k, 5.0 * k]).unwrap();
        let want = (PI * 7.5 * 7.5 * 25.0 + 5.0 * 7.5 * 5.0) * (k * k * k);
        for (a, b) in [(cylinder(), block()), (block(), cylinder())] {
            let u = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
            let report = u.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{k}: {}", report.text);
            assert_eq!(u.solid_count().unwrap(), 2, "{k}");
            assert!(
                near(volume(&u), want),
                "{k}: {}, closed form {want}",
                volume(&u)
            );
            u.to_record().unwrap();
        }
    }
}

/// solidcraft#38338: a counterbore in a floor (z = 10) with a pin whose circle touches the
/// counterbore's from inside, the pin's top above the floor. The counterbore's column, from z = 5
/// to 15, less that part: what is left is the column over the counterbore's floor less the pin.
/// The column's wall and the counterbore's face each other over the counterbore's height, and the
/// pin parts neither: one copy of the two stays.
#[test]
fn a_counterbores_column_less_the_part_with_a_pin_touching_its_wall_keeps_the_wall_once() {
    all_fixes();
    // the counterbore's middle, floor and radius, then the pin's
    let parts = [
        (
            [23.045, -14.199, 8.632],
            1.715,
            [23.360_943, -13.623_131],
            1.058_155,
            11.419,
        ),
        (
            [22.991, -12.981, 5.463],
            1.018,
            [22.886_856, -12.694_989],
            0.713_618,
            10.82,
        ),
        (
            [9.414, -13.304, 8.09],
            0.821,
            [9.802_362, -13.701_627],
            0.265_183,
            10.923,
        ),
    ];
    for ([x, y, floor], hole, [px, py], pin, top) in parts {
        let base = make_box([0.0, -30.0, 0.0], [40.0, 30.0, 10.0]).unwrap();
        let bore = solidcore_ops::make_cylinder([x, y, floor], hole, 30.0).unwrap();
        let bored = boolean(base, bore, BooleanOp::Subtract).unwrap().unwrap();
        // from 1 under the counterbore's floor
        let post =
            solidcore_ops::make_cylinder([px, py, floor - 1.0], pin, top - floor + 1.0).unwrap();
        let part = boolean(bored, post, BooleanOp::Union).unwrap().unwrap();
        let column = solidcore_ops::make_cylinder([x, y, 5.0], hole, 10.0).unwrap();
        let left = boolean(column, part, BooleanOp::Subtract).unwrap().unwrap();
        let want = PI * (hole * hole * (15.0 - floor) - pin * pin * (top - floor));
        assert!(
            near(volume(&left), want),
            "hole {hole}: {}, closed form {want}",
            volume(&left)
        );
    }
}

/// A cylinder r 9 lying along x on a box's top face (z = 0), sunk `d` into it, joined. Where
/// the end caps (x = ±15) meet the top face, the line x = ±15, z = 0 touches each cap's
/// circle at the circle's vertex, a hair inside it. The sector test at that vertex read the
/// line inside the cap from secants a tolerance long, while the samples were still within
/// tolerance of each other, so the line was kept as two edges across the cap and the union
/// failed (status 1001) for d from about 7e-7 to 1e-5. Up to the contact tolerance, at it
/// too, the two solids touch along the line; past it (2e-5) they are one solid less a sliver
/// of (4/3)·√(2r)·d^1.5 per unit length (1.5e-5 mm³ here, inside the volume check's 2.4e-4).
#[test]
fn a_cylinder_sunk_a_hair_into_a_flat_face_joins_it() {
    let (r, len) = (9.0, 30.0);
    let whole = 40.0 * 40.0 * 10.0 + PI * r * r * len;
    for fixes in [false, true] {
        if fixes {
            all_fixes();
        }
        for (d, solids) in [(1e-6, 2), (5e-6, 2), (1e-5, 2), (2e-5, 1)] {
            let b = make_box([-20.0, -20.0, -10.0], [40.0, 40.0, 10.0]).unwrap();
            let c = solidcore_ops::make_cylinder([0.0; 3], r, len).unwrap();
            // rows: the images of x, y, z; row 3 the translation (p' = p·A + t)
            c.transform(&[
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [-15.0, 0.0, r - d, 1.0],
            ])
            .unwrap();
            let u = boolean(b, c, BooleanOp::Union)
                .unwrap_or_else(|e| panic!("d {d} fixes {fixes}: {e:?}"))
                .unwrap();
            assert!(
                (volume(&u) - whole).abs() <= 1e-8 * whole,
                "d {d} fixes {fixes}: {}",
                volume(&u)
            );
            assert_eq!(u.solid_count().unwrap(), solids, "d {d} fixes {fixes}");
            assert!(u.to_record().is_ok(), "d {d} fixes {fixes}");
        }
    }
}

/// A bar 10 x 10 x 5 and a cylinder across it, a hair wider than the bar and with its axis a hair
/// above the bar's top (#41364). On the bar's ends the cylinder's circle leaves through the two top
/// corners, past each by less than the contact tolerance: it crossed no side there, and one point of
/// it, off the bar, spoke for the whole circle. So Intersect gave the bar back whole, 500, and
/// Subtract and Union failed. With the axis at z = c above the top, the shared section is the
/// strip |x| <= 5 between the circle's lower half and the top: 10·(5 - c) + 5·√(r² - 25) +
/// r²·asin(5/r), times the bar's 10 in the table.
#[test]
fn a_bar_and_a_cylinder_a_hair_wider_share_its_round_bottom() {
    all_fixes();
    let (length, bar) = (30.0, 500.0);
    for (over, up, shared) in [
        (1e-7, 1e-4, 392.689097),
        (1e-6, 1e-3, 392.599239),
        (1e-7, 3e-4, 392.669097),
    ] {
        let (r, c) = (5.0 + over, 5.0 + up);
        let bodies = || {
            let b = make_box([-5.0, -5.0, 0.0], [10.0, 10.0, 5.0]).unwrap();
            let t = solidcore_ops::make_cylinder([0.0; 3], r, length).unwrap();
            // rows: the images of x, y, z; row 3 the translation (p' = p·A + t)
            t.transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, -15.0, c, 1.0],
            ])
            .unwrap();
            (b, t)
        };
        let whole = PI * r * r * length;
        for (op, want) in [
            (BooleanOp::Intersect, shared),
            (BooleanOp::Subtract, bar - shared),
            (BooleanOp::Union, bar + whole - shared),
        ] {
            let (b, t) = bodies();
            let made = boolean(b, t, op)
                .unwrap_or_else(|e| panic!("{over} wider, {up} above, {op:?}: {e:?}"))
                .unwrap();
            let got = volume(&made);
            assert!(
                (got - want).abs() <= 2e-3,
                "{over} wider, {up} above, {op:?}: {got}, not {want}"
            );
            assert!(made.is_manifold_solid().unwrap(), "{over}, {up}, {op:?}");
        }
    }
}

/// #30012: a boss (a circle swept with its seam at 0.6131 rad, as SolidCraft builds a
/// cylinder) joined onto a block's top face, its axis `r - h` from the block's edge at x = 0,
/// so that it overhangs the edge by `h`. Past the tolerance sum (2e-5) the union keeps the
/// sliver of the boss's bottom face beyond the edge, bounded by the boss's arc and the block's
/// edge, `h` apart at the arc's apex. The check's coincident-edge test sampled that gap beside
/// the apex and read it within the tolerance: `h` = 2.0000000000131e-5 (the issue's 4.99998)
/// up to 1e-13 past 2e-5 was refused ("Face has Coincident Edges"). Each is now one valid
/// solid with the sliver, as 1e-12 past was; at 1.5e-5 the union drops the sliver. The volume
/// is the block's and the boss's, the boss lying wholly above the top face; the same at a
/// hundredth of the size.
#[test]
fn a_boss_overhanging_a_block_edge_by_the_tolerance_sum_is_valid() {
    all_fixes();
    for scale in [1.0_f64, 0.01] {
        let (r, hb) = (5.0 * scale, 10.0 * scale);
        let want = 60.0 * 40.0 * 25.0 * (scale * scale * scale) + PI * r * r * hb;
        for (h, faces) in [
            (1.5e-5, 8),
            (2e-5, 9),
            (2e-5 + 1e-14, 9),
            (2e-5 + 1e-13, 9),
            (2e-5 + 1e-12, 9),
        ] {
            let block = make_box([0.0; 3], [60.0 * scale, 40.0 * scale, 25.0 * scale]).unwrap();
            let boss = [Curve::Arc {
                center: [r - h, 20.0 * scale, 25.0 * scale],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r,
                start: 0.6131,
                end: 0.6131 + TAU,
            }];
            let boss = extrude(
                &boss,
                [0.0, 0.0, 1.0],
                hb,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap();
            let u = boolean(block, boss, BooleanOp::Union)
                .unwrap_or_else(|e| panic!("{scale} {h:e}: {e:?}"))
                .unwrap();
            let report = u.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{scale} {h:e}: {}", report.text);
            assert_eq!(u.solid_count().unwrap(), 1, "{scale} {h:e}");
            assert_eq!(u.counts().unwrap()[0], faces, "{scale} {h:e}");
            let v = volume(&u);
            assert!((v - want).abs() <= 1e-9 * want, "{scale} {h:e}: {v} {want}");
        }
    }
}

/// #32156: a rod penetrates a plate by 2e-5 mm at either model scale.
/// The end caps are circular segments, not coincident chord/arc pairs.
/// Expected volumes are the issue's closed-form segment areas times rod length;
/// the absolute penetration stays fixed when the other dimensions scale.
#[test]
fn issue_32156_thin_circular_segments_keep_their_volume() {
    all_fixes();
    for (scale, want) in [(1.0, 1.13137017e-5), (1000.0, 0.3577708761853038)] {
        let block = make_box([0.0; 3], [60.0 * scale, 40.0 * scale, 25.0 * scale]).unwrap();
        // Use SolidCraft's cylinder seam, rather than an axis-aligned cap seam.
        let rod = extrude(
            &[Curve::Arc {
                center: [15.0 * scale, 20.0 * scale, 30.0 * scale - 2e-5],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius: 5.0 * scale,
                start: 0.6131,
                end: 0.6131 + TAU,
            }],
            [1.0, 0.0, 0.0],
            30.0 * scale,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let common = boolean(block, rod, BooleanOp::Intersect)
            .unwrap_or_else(|e| panic!("rod scale {scale}: {e:?}"))
            .expect("the circular segment must survive");
        let report = common.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "rod scale {scale}: {}", report.text);
        assert_eq!(common.solid_count().unwrap(), 1);
        assert_eq!(common.counts().unwrap()[0], 4);
        let got = volume(&common);
        // The 1000x case subtracts coordinates near 30000 to resolve 2e-5.
        // Allow 1 ppm for that rounding, far below losing the sliver entirely.
        assert!(
            (got - want).abs() <= want * 1e-6,
            "rod scale {scale}: {got} vs {want}"
        );
    }
}

/// The lens two cylinders of radius `r` and height `h` share when their parallel axes stand
/// `2 r - overlap` apart. Each circle's segment is `r² (t - sin t cos t)`, `t` half its angle,
/// `sin(t / 2) = sqrt(overlap / (4 r))`, and `t - sin t cos t = 2 t³/3 - 2 t⁵/15 + 4 t⁷/315 -
/// ...`. The first two terms leave less than `t⁴ / 50` of the sum out (under 1e-12 here, `t`
/// at most 2e-3), without the cancellation the closed form has for so thin a lens.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn thin_lens_volume(r: f64, h: f64, overlap: f64) -> f64 {
    let t = 2.0 * det::asin((overlap / (4.0 * r)).sqrt());
    let t3 = t * t * t;
    2.0 * r * r * h * (2.0 / 3.0 * t3 - 2.0 / 15.0 * t3 * t * t)
}

/// Every boolean of two cylinders along z that overlap by 2e-5, in either order, against the
/// closed forms: what each gave that is not one valid solid of the right volume. The overlap is
/// the one the operands' doubles have (`b.x - a.x`), known to a few units in the last place of
/// the largest coordinate, which moves the lens by 3/2 of its relative size.
///
/// At scale 1000 the bound on the union and the difference, 1e-9 of a whole cylinder, is far
/// over the lens, so an uncut cylinder or the two left apart would be within it: `topology`
/// gives the faces of the right result of an order and operation, and its edges where they are
/// settled, to tell those apart.
fn thin_lens_failures(
    make: impl Fn([f64; 3], f64, f64) -> Body,
    scale: f64,
    at: [f64; 3],
    topology: impl Fn(&str, BooleanOp) -> Option<(usize, Option<usize>)>,
) -> Vec<String> {
    let (r, h) = (5.0 * scale, 20.0 * scale);
    let far = [at[0] + (2.0 * r - 2e-5), at[1], at[2]];
    let overlap = 2.0 * r - (far[0] - at[0]);
    let lens = thin_lens_volume(r, h, overlap);
    let whole = PI * r * r * h;
    let size = at
        .iter()
        .fold(2.0 * r + h, |m, c| m.max(c.abs() + 2.0 * r + h));
    let lens_error = lens * (1e-6 + 1.5 * 4.0 * f64::EPSILON * size / overlap);
    let mut wrong = Vec::new();
    for (order, first, second) in [("a, b", at, far), ("b, a", far, at)] {
        for (op, want, error) in [
            (BooleanOp::Intersect, lens, lens_error),
            (BooleanOp::Union, 2.0 * whole - lens, 1e-9 * whole),
            (BooleanOp::Subtract, whole - lens, 1e-9 * whole),
        ] {
            let what = format!("scale {scale} at {at:?}, {order}, {op:?}");
            let got = match boolean(make(first, r, h), make(second, r, h), op) {
                Ok(Some(got)) => got,
                other => {
                    wrong.push(format!("{what}: {other:?}"));
                    continue;
                }
            };
            let report = got.check(CheckLevel::All).unwrap();
            let (solids, v) = (got.solid_count().unwrap(), volume(&got));
            let [faces, edges, _] = got.counts().unwrap();
            let shaped =
                topology(order, op).is_none_or(|(f, e)| faces == f && e.is_none_or(|e| edges == e));
            // Written to accept: a NaN volume fails.
            let sized = v.is_finite() && (v - want).abs() <= error;
            if !report.is_valid() || solids != 1 || !shaped || !sized {
                wrong.push(format!(
                    "{what}: {solids} solids of {v}, closed form {want}, {faces} faces and \
                     {edges} edges: {}",
                    report.text
                ));
            }
        }
    }
    wrong
}

/// #32156 (N3MI-DG's comment): two cylinders with SolidCraft's seam, overlapping by 2e-5, the
/// sum of their edges' tolerances. The lens's end faces lie between an arc of either rim, 2e-5
/// apart at the middle. Each rim is asked whether it is the other one, in the other's end face;
/// moved to (100000, -200000, 50000) at a radius of 5000 the two proofs rounded apart, one rim
/// was given an edge of its own and the other was not, and the boolean was refused ("another
/// entity is already related to the other one"). One decision holds for both now.
///
/// Neither seam is in the lens. A wall cut there no longer goes round, so its seam, which the
/// boolean keeps as an edge, parts it into two faces; the two caps at each end are one plane.
/// The walls cross in two lines. Union: two faces of each wall and the two caps, 6 faces; the
/// 2 lines, the 2 seams and, at each end, each rim's arc in two at its seam, 12 edges. Subtract:
/// two faces of the first wall, the second's part inside the first and the two caps, 5 faces;
/// the 2 lines, the first's seam and, at each end, the first rim's two arcs and the second's
/// one, 9 edges.
#[test]
fn issue_32156_two_cylinders_overlapping_by_the_tolerance_sum() {
    all_fixes();
    let wrong: Vec<String> = [
        (1.0, [0.0; 3]),
        (1000.0, [0.0; 3]),
        (1000.0, [100_000.0, -200_000.0, 50_000.0]),
    ]
    .into_iter()
    .flat_map(|(scale, at)| {
        thin_lens_failures(rod, scale, at, |_, op| match op {
            BooleanOp::Union => Some((6, Some(12))),
            BooleanOp::Subtract => Some((5, Some(9))),
            BooleanOp::Intersect => None,
        })
    })
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A 0.68 mm sphere and a box whose edge runs 1.5e-4 inside it, 4.2e-6 deep, across the
/// sphere's seam, with a corner 9.8e-6 outside the sphere (`ub175` of the kernel's golden unit
/// `boolean.api_brep`). The vertex on the seam stands for three points up to 2.17e-5 apart and
/// the corner's for two 9.97e-6 apart, and each kept a tolerance short of them, so the union,
/// the intersection and the difference failed their checks. Each is now one valid solid, with
/// or without the fixes, and their volumes add up: union + common = sphere + box and
/// difference + common = sphere, within 1e-6 of the sphere (measured 2e-7; the lens the edge
/// cuts off is 3e-6 of it at most).
#[test]
fn a_box_edge_grazing_a_tiny_sphere_across_its_seam_gives_valid_solids() {
    let c = [
        0.000_620_018_136_026_583_4,
        -0.000_460_304_429_701_722_37,
        0.000_076_983_630_377_661_13,
    ];
    let r = 0.000_681_902_795_490_716_8_f64;
    let o = [
        0.000_510_378_840_547_897,
        -0.000_598_367_716_621_174,
        0.000_197_124_463_185_099_34,
    ];
    let d = [
        0.000_776_710_634_559_774_7,
        0.000_535_188_654_593_634_2,
        0.000_719_601_710_449_030_5,
    ];
    let sphere = 4.0 / 3.0 * PI * r * r * r;
    let block = d[0] * d[1] * d[2];
    for fixes in [false, true] {
        if fixes {
            all_fixes();
        }
        let run = |op: BooleanOp| {
            let a = make_sphere(c, r).unwrap();
            let b = make_box(o, d).unwrap();
            let body = boolean(a, b, op)
                .unwrap_or_else(|e| panic!("{op:?} fixes {fixes}: {e:?}"))
                .unwrap();
            assert!(
                body.is_manifold_solid().unwrap(),
                "{op:?} fixes {fixes}: not a manifold solid"
            );
            assert_eq!(body.solid_count().unwrap(), 1, "{op:?} fixes {fixes}");
            body.volume(1e-9).unwrap()
        };
        let union = run(BooleanOp::Union);
        let common = run(BooleanOp::Intersect);
        let difference = run(BooleanOp::Subtract);
        let off = [
            union + common - sphere - block,
            difference + common - sphere,
        ];
        // Written to accept: a NaN volume fails.
        assert!(
            off.iter().all(|v| v.abs() <= 1e-6 * sphere),
            "fixes {fixes}: union {union:e} common {common:e} difference {difference:e} against sphere {sphere:e} and box {block:e}"
        );
    }
}

/// Two equal cylinders side by side, touching along a line. Their faces leave the line
/// together and part as the square of the distance over the radius, so the fixed steps off
/// the line took two large ones for one surface, and the union failed (100 times the size)
/// or the intersection was a whole cylinder (1000 times). The union is the two solids
/// touching along the line and nothing is common, in either order.
#[test]
fn two_large_cylinders_touching_along_a_line_union() {
    all_fixes();
    for k in [1.0, 100.0, 1000.0] {
        let left = || solidcore_ops::make_cylinder([0.0; 3], 7.5 * k, 25.0 * k).unwrap();
        let right =
            || solidcore_ops::make_cylinder([15.0 * k, 0.0, 2.5 * k], 7.5 * k, 25.0 * k).unwrap();
        let want = 2.0 * PI * 7.5 * 7.5 * 25.0 * (k * k * k);
        for (a, b) in [(left(), right()), (right(), left())] {
            let u = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
            let report = u.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{k}: {}", report.text);
            assert_eq!(u.solid_count().unwrap(), 2, "{k}");
            assert!(
                near(volume(&u), want),
                "{k}: {}, closed form {want}",
                volume(&u)
            );
        }
        assert!(
            boolean(left(), right(), BooleanOp::Intersect)
                .unwrap()
                .is_none(),
            "{k}"
        );
    }
}

/// tangency-labs/solidcraft#27195: two cylinders of radius 5 and length 20, 7 apart, the second
/// turned by `t` about its base's y line, far from the origin and at it. At (1e5, 0, 0) with
/// t = 1e-10 and at (3e4, 0, 3e4) with t = 1.5e-12 the walls' two crossing lines were dropped:
/// the parallel-wall branch checked each line's point, turned onto the other cylinder's
/// generator, against `EFF_ZERO * (1 + 10)`, and the coordinates' rounding out there put it
/// 1.9e-11 and 1.5e-11 off. With no lines the bodies were never cut: the union and the
/// intersection both came out as one cylinder (π·25·20) and the difference as nothing. The
/// lines are on both cylinders by construction, so only their parameters are inverted now.
/// Each answer is the lens's closed form (the tilt moves the volumes by under 1e-7 of them),
/// and each body passes the check.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn two_far_nearly_parallel_cylinders_cut_each_other() {
    all_fixes();
    let (r, d, len) = (5.0, 7.0, 20.0);
    let lens =
        len * (2.0 * r * r * det::acos(d / (2.0 * r)) - 0.5 * d * det::sqrt(4.0 * r * r - d * d));
    let one = PI * r * r * len;
    for (base, t) in [
        ([100_000.0, 0.0, 0.0], 1e-10),
        ([30_000.0, 0.0, 30_000.0], 1.5e-12),
        ([30_000.0, 0.0, 30_000.0], 1e-8),
        ([0.0, 0.0, 0.0], 1e-10),
    ] {
        for (op, want) in [
            (BooleanOp::Union, 2.0 * one - lens),
            (BooleanOp::Intersect, lens),
            (BooleanOp::Subtract, one - lens),
        ] {
            let a = solidcore_ops::make_cylinder(base, r, len).unwrap();
            let at = [base[0] + d, base[1], base[2]];
            let b = solidcore_ops::make_cylinder(at, r, len).unwrap();
            b.transform(&solidcore_ops::affine::rotation(at, [0.0, 1.0, 0.0], t).unwrap())
                .unwrap();
            let out = boolean(a, b, op).unwrap().unwrap();
            let report = out.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{base:?} {t:e} {op:?}: {}", report.text);
            assert!(
                near(volume(&out), want),
                "{base:?} {t:e} {op:?}: {}, closed form {want}",
                volume(&out)
            );
        }
    }
}

/// tangency-labs/solidcraft#27201: two cylinders of radius 0.05 and about 0.05, 0.3 long,
/// crossing at right angles through the origin, built as SolidCraft builds a cylinder (an
/// extruded circle with its seam at 0.6131 rad, `rod`). With radii that close, the curve where
/// the walls meet crosses the first cylinder's seam and the second's 8.1e-6 apart. A part this
/// small is read at the zone tolerance 1e-6 (`sized_tolerances`), so the two crossings are two
/// vertices, and the surface intersection never traced the curve between them: a trace started
/// on one cylinder's seam tested its direction with a step of 1e-5 that also crossed the other
/// seam, took that for leaving the domain, and turned back. The loop was left open and the
/// boolean refused. The volumes: the intersection lies between the two equal-radius solids,
/// 16 r³ / 3 for each radius, and the intersection and the difference make up the first
/// cylinder, π r² · 0.3.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands (the app's seam angle) and checks, not ops computing geometry
fn two_small_crossing_cylinders_with_close_seams_close_their_loop() {
    all_fixes();
    let (s, c) = det::sin_cos(0.6131_f64);
    // a cylinder along `axis` from `base`, its seam at `seam` (a unit vector normal to the axis)
    let cylinder = |base: [f64; 3], axis: [f64; 3], seam: [f64; 3], radius: f64| {
        let circle = [Curve::Arc {
            center: base,
            axis,
            reference: seam,
            radius,
            start: 0.0,
            end: TAU,
        }];
        let body = extrude(&circle, axis, 0.3, 0.0, DraftCorner::Curvature, true).unwrap();
        round_tripped(&body)
    };
    let r1 = 0.05;
    for r2 in [0.05001, 0.050003, 0.04999] {
        let a = || cylinder([-0.15, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, c, s], r1);
        let b = || cylinder([0.0, -0.15, 0.0], [0.0, 1.0, 0.0], [-c, 0.0, s], r2);
        let mut got = [0.0; 2];
        for (slot, op) in [BooleanOp::Intersect, BooleanOp::Subtract]
            .into_iter()
            .enumerate()
        {
            let out = boolean(a(), b(), op)
                .unwrap_or_else(|e| panic!("{r2} {op:?}: {e}"))
                .unwrap();
            let report = out.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{r2} {op:?}: {}", report.text);
            got[slot] = out.volume(1e-12).unwrap();
        }
        let (lo, hi) = if r2 > r1 { (r1, r2) } else { (r2, r1) };
        let steinmetz = |r: f64| 16.0 * r * r * r / 3.0;
        assert!(
            steinmetz(lo) <= got[0] && got[0] <= steinmetz(hi),
            "{r2}: intersection {} outside [{}, {}]",
            got[0],
            steinmetz(lo),
            steinmetz(hi)
        );
        let first = PI * r1 * r1 * 0.3;
        assert!(
            (got[0] + got[1] - first).abs() <= 1e-9 * first,
            "{r2}: intersection {} + difference {} against {first}",
            got[0],
            got[1]
        );
    }
}

/// tangency-labs/solidcraft#30000: two equal cylinders 12 r long crossing at their middles,
/// one along x and one along `axis` in the xy plane, their seams where SolidCraft puts a
/// cylinder's (0.6131 rad from the frame's x axis, the frame's x being z × the axis). Where
/// the intersection crosses a seam the intersector solves the vertex onto it to its
/// rounding at the vertex's size, and at r 2000 the vertex lies 3.65e-9 across the seam:
/// read as an edge near the seam, a near miss of 1e-9, the check refused what they share
/// (`SmFace` test 36). It is the Steinmetz solid, 16 r³ / (3 sin) for the axes' sine, at
/// every size: r 1500 built and r 2000, 3000 and 5000 were refused at a sine of 0.8, and
/// at 0.6 and 12/13; at right angles and at 45° they built.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands (the app's seam angle) and checks, not ops computing geometry
fn two_large_crossing_cylinders_keep_what_they_share() {
    all_fixes();
    let (s, c) = det::sin_cos(0.6131_f64);
    let cylinder = |axis: [f64; 3], r: f64| {
        let x = [-axis[1], axis[0], 0.0];
        let seam = [c * x[0], c * x[1], s];
        let base = [-6.0 * r * axis[0], -6.0 * r * axis[1], 0.0];
        let circle = [Curve::Arc {
            center: base,
            axis,
            reference: seam,
            radius: r,
            start: 0.0,
            end: TAU,
        }];
        let body = extrude(&circle, axis, 12.0 * r, 0.0, DraftCorner::Curvature, true).unwrap();
        round_tripped(&body)
    };
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let rows = [
        (1500.0, [0.6, 0.8, 0.0]),
        (2000.0, [0.6, 0.8, 0.0]),
        (3000.0, [0.6, 0.8, 0.0]),
        (5000.0, [0.6, 0.8, 0.0]),
        (5000.0, [0.8, 0.6, 0.0]),
        (5000.0, [5.0 / 13.0, 12.0 / 13.0, 0.0]),
        (5000.0, [0.0, 1.0, 0.0]),
        (5000.0, [half, half, 0.0]),
    ];
    for (r, axis) in rows {
        let out = boolean(
            cylinder([1.0, 0.0, 0.0], r),
            cylinder(axis, r),
            BooleanOp::Intersect,
        )
        .unwrap_or_else(|e| panic!("{r} {axis:?}: {e}"))
        .unwrap();
        let report = out.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{r} {axis:?}: {}", report.text);
        let hand = 16.0 * r * r * r / (3.0 * axis[1]);
        let got = out.volume(1e-12).unwrap();
        assert!(
            (got - hand).abs() <= 1e-9 * hand,
            "{r} {axis:?}: {got} against {hand}"
        );
    }
}

/// tangency-labs/solidcraft#18235: two equal cylinders of radius 5 along z from −30 to 30, at
/// x = 26 and x = 36 − ε, so that they overlap by ε, united, with the seam where solidcore puts
/// a cylinder's (on the touching line) and where SolidCraft does (`rod`). Up to the contact
/// tolerance (1e-5), at it too, the walls touch along one line and the coplanar caps' rims at
/// one point (docs/booleans.md §6). At exactly 1e-5 each cylinder's rim point at the touch lies
/// the tolerance inside the other's cap, a rounding past it: the face classification took it
/// for a point inside that cap, each cap got an isolated vertex at its own rim vertex, and the
/// union failed the check (`SmFace` tests 32 and 39). The point is on the rim, as the contact
/// says, and the union is the two valid solids touching along the line, of the two volumes
/// 2 · π · 5² · 60 (the lens they share is under 6e-6 mm³).
#[test]
fn two_cylinders_overlapping_by_up_to_the_tolerance_unite_as_touching() {
    all_fixes();
    let want = 2.0 * PI * 25.0 * 60.0;
    for eps in [1e-7, 5e-6, 1e-5] {
        let pairs = [
            (
                solidcore_ops::make_cylinder([26.0, 0.0, -30.0], 5.0, 60.0).unwrap(),
                solidcore_ops::make_cylinder([36.0 - eps, 0.0, -30.0], 5.0, 60.0).unwrap(),
                [7, 8, 4],
            ),
            (
                round_tripped(&rod([26.0, 0.0, -30.0], 5.0, 60.0)),
                round_tripped(&rod([36.0 - eps, 0.0, -30.0], 5.0, 60.0)),
                [6, 10, 6],
            ),
        ];
        for (a, b, counts) in pairs {
            let u = boolean(a, b, BooleanOp::Union)
                .unwrap_or_else(|e| panic!("{eps}: {e:?}"))
                .unwrap();
            let report = u.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{eps}: {}", report.text);
            assert_eq!(u.solid_count().unwrap(), 2, "{eps}");
            assert_eq!(u.counts().unwrap(), counts, "{eps}");
            assert!(
                near(volume(&u), want),
                "{eps}: {}, closed form {want}",
                volume(&u)
            );
        }
    }
}

/// Two equal holes of radius 0.9 crossing at right angles in a 25 x 20.9 x 4.5 block, one
/// along z, the other along y with its axis `d` off the first's along x
/// (tangency-labs/solidcraft#18475). At d = 0 the walls cross in two ellipses; for nonzero d
/// they cross in one loop. For negative `d`, its crossings of the y cylinder's +x seam are
/// 2√(2 · 0.9 |d| − d²) apart, and the seam cuts the loop into two arcs with the same two
/// ends whose midpoints are 2√(2 · 0.9 |d| − d²) apart on the first hole's far side. The second
/// cut was refused for d = −1e-5 and −2e-5, where those two arcs were taken for one edge. Each
/// cut is one valid solid of the block less both holes plus what they share, 16/3 · 0.9³ (the
/// miss changes that by under 3e-5).
#[test]
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn a_hole_whose_axis_misses_an_equal_crossing_holes_by_a_hair_cuts() {
    all_fixes();
    let r = 0.9;
    let want = 25.0 * 20.9 * 4.5 - PI * r * r * (4.5 + 20.9) + 16.0 / 3.0 * r * r * r;
    for d in [0.0, -1e-7, -1e-6, -5e-6, -1e-5, -2e-5, 1e-5, -1e-4, 1e-3] {
        let block = make_box([0.0, -10.45, 0.0], [25.0, 20.9, 4.5]).unwrap();
        let along_z = solidcore_ops::make_cylinder([12.5, 0.0, -1.0], r, 6.5).unwrap();
        let first = boolean(block, along_z, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let rim = [Curve::Arc {
            center: [12.5 + d, -11.45, 2.25],
            axis: [0.0, 1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        }];
        let along_y = extrude(
            &rim,
            [0.0, 1.0, 0.0],
            22.9,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let cut = boolean(first, along_y, BooleanOp::Subtract);
        let cut = cut.unwrap_or_else(|e| panic!("{d}: {e:?}")).unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{d}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1, "{d}");
        assert!(
            near(volume(&cut), want),
            "{d}: {}, closed form {want}",
            volume(&cut)
        );
    }
}

/// A hole of radius 1 along y beside a hole of radius 2.5 along z, its axis 3.5 − ε from the
/// first's, so that its wall dips ε into the first hole across their axes' common
/// perpendicular (tangency-labs/solidcraft#31988: a hole crossing the start of a round, 2e-6
/// past its tangent wall). Up to the contact tolerance the walls touch at one point; the loop a
/// traced curve gave round it, 2√(2 · 2.5 · ε) long, was refused at the round. Each cut is one
/// valid solid of the block less both holes (what they share is under 1e-9 mm³).
#[test]
fn a_hole_whose_wall_dips_a_hair_into_a_crossing_hole_cuts_as_touching() {
    all_fixes();
    let (r, s) = (2.5, 1.0);
    let want = 25.0 * 20.9 * 10.0 - PI * r * r * 10.0 - PI * s * s * 20.9;
    for eps in [-1e-7, 1e-7, 2e-6, 1e-5] {
        let block = make_box([0.0, -10.45, 0.0], [25.0, 20.9, 10.0]).unwrap();
        let along_z = solidcore_ops::make_cylinder([12.5, 0.0, -1.0], r, 12.0).unwrap();
        let first = boolean(block, along_z, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let rim = [Curve::Arc {
            center: [12.5 + r + s - eps, -11.45, 5.0],
            axis: [0.0, 1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: s,
            start: 0.0,
            end: TAU,
        }];
        let along_y = extrude(
            &rim,
            [0.0, 1.0, 0.0],
            22.9,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let cut = boolean(first, along_y, BooleanOp::Subtract);
        let cut = cut.unwrap_or_else(|e| panic!("{eps}: {e:?}")).unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{eps}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1, "{eps}");
        assert!(
            near(volume(&cut), want),
            "{eps}: {}, closed form {want}",
            volume(&cut)
        );
    }
}

/// The area two circles of radius `r` whose centres are `d` apart have in common.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn lens_area(r: f64, d: f64) -> f64 {
    2.0 * r * r * det::acos(d / (2.0 * r)) - 0.5 * d * (4.0 * r * r - d * d).sqrt()
}

/// A drill of radius 2.5 into the box face y = 0 along +y, centred at (x, z): its wall `depth`
/// deep, then a 118° point; it starts 1 outside the face.
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn drill(x: f64, z: f64, depth: f64) -> Body {
    let (r, top) = (2.5, -1.0);
    let tip = r / det::tan(59f64.to_radians());
    let p = |u: f64, y: f64| [x, y, z + u];
    let profile = [
        Curve::Line {
            start: p(0.0, top),
            end: p(r, top),
        },
        Curve::Line {
            start: p(r, top),
            end: p(r, depth),
        },
        Curve::Line {
            start: p(r, depth),
            end: p(0.0, depth + tip),
        },
        Curve::Line {
            start: p(0.0, depth + tip),
            end: p(0.0, top),
        },
    ];
    revolve(&profile, [x, 0.0, z], [0.0, 1.0, 0.0], TAU, true).unwrap()
}

/// The bore meets the underside of the dome in a full circle. Each hole touches
/// the circle at one point. Turning the sphere's seam between contacts used to
/// lose the arc from the preceding contact to the seam (solidcore#3651).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_ring_joins_a_domed_floor_with_holes_tangent_to_the_bore() {
    all_fixes();
    let cylinder = |z, r, h| solidcore_ops::make_cylinder([0.0, 0.0, z], r, h).unwrap();
    let cut = |a, b| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let height = |r: f64| (120.0 * 120.0 - r * r).sqrt();
    let centre = -height(40.0);
    // The two spheres are vertical translates, so the floor is 2 thick.
    // The ring adds the volume below it, integrating 2πr (1.5 + centre + height(r))
    // from 38 to 40. The holes reach exactly to radius 30 + 8 = 38.
    let floor_volume = PI * (40.0 * 40.0 - 3.0 * 8.0 * 8.0) * 2.0;
    let added = PI * (40.0 * 40.0 - 38.0 * 38.0) * (1.5 + centre)
        + TAU / 3.0 * (height(38.0).powi(3) - height(40.0).powi(3));
    for seam in [-6.0_f64, -3.0, -10.0] {
        let upper = make_sphere([0.0, 0.0, centre + 2.0], 120.0).unwrap();
        let lower = make_sphere([0.0, 0.0, centre], 120.0).unwrap();
        let turn = solidcore_ops::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], seam.to_radians());
        lower.transform(&turn.unwrap()).unwrap();
        let cap = boolean(cylinder(-1.0, 40.0, 30.0), upper, BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let mut floor = cut(cap, lower);
        for i in 0..3 {
            let angle = f64::from(i) * TAU / 3.0;
            let (s, c) = det::sin_cos(angle);
            let base = [30.0 * c, 30.0 * s, -5.0];
            let hole = cylinder_with_seam(base, 8.0, 40.0, (angle + 0.6131).to_degrees());
            floor = cut(floor, hole);
        }
        let ring = cut(cylinder(-1.5, 40.0, 3.5), cylinder(-2.5, 38.0, 5.5));
        let joined = union_all(vec![floor, ring]).unwrap();
        let check = joined.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "seam {seam}: {}", check.text);
        assert_eq!(joined.solid_count().unwrap(), 1);
        // The three hole walls, the outer wall, the bore and the ring top give six
        // faces. The seam crosses the same hole in every case and splits the lower
        // dome into two faces, beside the upper dome. The shell's 12 loops include
        // the inner ring rim and the two holes away from the seam on the upper dome.
        // Edges: three on the outer wall, two from the bore's top rim and seam,
        // four along the dome seams, four arcs along the bore's lower rim and
        // sixteen around the three holes (eight at the seam, four at each other
        // hole). With three through holes, V - E + 2F - L = -4 gives 19 vertices.
        assert_eq!(joined.counts().unwrap(), [9, 29, 19], "seam {seam}");
        assert_eq!(joined.to_record().unwrap().0.shells.len(), 1, "seam {seam}");
        // The missing arc ran from the contact at -120 degrees to the seam.
        // Its interior at -60 degrees is on the intersection of the bore and
        // the lower sphere, away from the hole walls and all three seam positions.
        let (s, c) = det::sin_cos(-TAU / 6.0);
        let on_arc = [38.0 * c, 38.0 * s, centre + height(38.0)];
        assert!(
            joined
                .circle_edge_at(&joined.own_order(), on_arc, 1e-5, &[])
                .unwrap()
                .is_some(),
            "seam {seam}: the bore must meet the lower dome at {on_arc:?}"
        );
        let v = joined.volume(1e-11).unwrap();
        assert!(
            (v - (floor_volume + added)).abs() < 1e-6,
            "seam {seam}: {v}"
        );
    }
}

/// Two parallel holes of radius 2.5 whose axes are 5 − ε apart, a hair less than tangent: their
/// walls cross in two lines 2√(2.5 ε) apart and lie within ε of each other between them, and
/// so do their rims on a face square to the axes. The sketch solver of
/// tangency-labs/solidcraft#15429 left two drill centres 2.3e-9 closer than their diameter, the
/// upper one with its wall on the plate's top face, and the second cut failed in the merge;
/// through holes, and the two cylinders' union, failed as not a solid from ε = 1e-9. The walls
/// and the rims touch within the contact tolerance, as for holes a hair apart (ε = −1e-9):
/// each cut is one valid solid of the counts of the holes a hair apart and the volume less the
/// overlap (the lens of the two circles; the points' overlap is below 1e-12), in either order,
/// also for ε up to the contact tolerance (the zone tolerance, 1e-5), past the wall
/// intersection's search band (5e-6), where the walls and the rims must still agree; past the
/// intersection tolerance (2e-5) the walls cross in two lines, as the circles do, and the cut is
/// one valid solid of the volume. Between the two (ε = 1.5e-5) the cut may be refused, but never
/// a valid solid of another volume (a contact tolerance of 2e-5 kept the second tool whole, as a
/// void, 39.27 short). The two cylinders unite to two solids touching along the
/// line (to ε = 1e-7: beyond it their coplanar caps are not decided here). The drills keep the
/// counts of drills a hair apart to the issue's ε; from 1e-8 their points, which only the
/// marching intersection meets, add edges, and they are one valid solid of the volume.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn parallel_holes_a_hair_less_than_tangent_cut_as_touching() {
    all_fixes();
    let plate = || make_box([0.0, 0.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
    let cylinder = |y: f64| solidcore_ops::make_cylinder([10.0, y, -1.0], 2.5, 12.0).unwrap();
    let cut_twice = |one: Body, two: Body| {
        let first = boolean(plate(), one, BooleanOp::Subtract).unwrap().unwrap();
        boolean(first, two, BooleanOp::Subtract).unwrap().unwrap()
    };
    let (r, depth) = (2.5, 5.0);
    let tip = r / det::tan(59f64.to_radians());
    let lens = |eps: f64| {
        if eps > 0.0 {
            lens_area(r, 5.0 - eps)
        } else {
            0.0
        }
    };
    // either order: the holes at a and b, or at b and a
    let orders = |a: f64, b: f64| [(a, b), (b, a)];
    for eps in [-1e-9, 1e-9, 2.3e-9, 1e-8, 1e-7, 3e-6, 9.9e-6, 2.5e-5] {
        let through = 4000.0 - (2.0 * PI * r * r - lens(eps)) * 10.0;
        // touching along one line, or past the intersection tolerance crossing in two
        let counts = if eps < 1e-5 {
            [8, 22, 14]
        } else {
            [10, 24, 16]
        };
        for (y1, y2) in orders(10.0, 5.0 + eps) {
            let c = cut_twice(cylinder(y1), cylinder(y2));
            one_valid_solid(&c, counts, through);
        }
    }
    let eps = 1.5e-5;
    let through = 4000.0 - (2.0 * PI * r * r - lens(eps)) * 10.0;
    for (y1, y2) in orders(10.0, 5.0 + eps) {
        let first = boolean(plate(), cylinder(y1), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        // a refusal is allowed here; an empty result is not
        if let Ok(c) = boolean(first, cylinder(y2), BooleanOp::Subtract) {
            let c = c.unwrap();
            let report = c.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{eps}: {}", report.text);
            assert!(
                near(volume(&c), through),
                "{eps}: {}, closed form {through}",
                volume(&c)
            );
        }
    }
    for eps in [-1e-9, 1e-9, 2.3e-9, 1e-8, 1e-7] {
        let u = boolean(cylinder(10.0), cylinder(5.0 + eps), BooleanOp::Union)
            .unwrap()
            .unwrap();
        let report = u.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{eps}: {}", report.text);
        assert_eq!(u.solid_count().unwrap(), 2, "{eps}");
        assert_eq!(u.counts().unwrap(), [6, 10, 6], "{eps}");
        let want = (2.0 * PI * r * r - lens(eps)) * 12.0;
        assert!(
            near(volume(&u), want),
            "{eps}: {}, closed form {want}",
            volume(&u)
        );
    }
    for eps in [-1e-9, 1e-9, 2.3e-9, 1e-8, 1e-7] {
        let drilled = 4000.0 - 2.0 * PI * r * r * (depth + tip / 3.0) + lens(eps) * depth;
        for (z1, z2) in orders(7.5, 2.5 + eps) {
            let c = cut_twice(drill(5.0, z1, depth), drill(5.0, z2, depth));
            if eps < 1e-8 {
                one_valid_solid(&c, [12, 27, 16], drilled);
            } else {
                // the points' extra edges are not decided here: one valid solid, its volume
                let report = c.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{eps}: {}", report.text);
                assert_eq!(c.solid_count().unwrap(), 1, "{eps}");
                assert!(
                    near(volume(&c), drilled),
                    "{eps}: {}, closed form {drilled}",
                    volume(&c)
                );
            }
        }
    }
}

// ---- #15049: a cut whose profile has a cusp, swept onto a face its line sweeps onto -------

/// The arc of radius `radius` about the x-parallel axis through `center`, from angle `start`
/// to `end` measured from +y towards +z.
fn cusp_arc_x(center: [f64; 3], radius: f64, start: f64, end: f64) -> Curve {
    Curve::Arc {
        center,
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius,
        start,
        end,
    }
}

/// The block of #15049's shape, cut twice, and the frame of its third cut's sketch.
///
/// A block 30 wide along x whose section is a front quarter circle (radius 30), a long top
/// arc (radius 86 about a centre 56 below the floor) and a small back arc (radius 18),
/// standing on the floor z = 0. Cut 1 rounds its front to a ball. Cut 2 sweeps two curved
/// triangles along the top arc; each has an arc of the front ball's radius running
/// tangentially into its top line at x = 0, where the two triangles touch: a cusp. Cut 2
/// ends at the top of the back arc in a plane face holding the two triangles, and cut 3
/// starts there (`sketch_point` maps the sketch's (u, v) onto that plane).
struct CuspBlock {
    body: Body,
    /// The sketch plane's origin, its u and v directions and its normal.
    origin: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    normal: [f64; 3],
    /// The back arc's centre (y), radius and start angle: cut 3's path.
    back: (f64, f64, f64),
}

impl CuspBlock {
    fn sketch_point(&self, (a, b): (f64, f64)) -> [f64; 3] {
        let (o, u, v) = (self.origin, self.u, self.v);
        [
            o[0] + u[0] * a + v[0] * b,
            o[1] + u[1] * a + v[1] * b,
            o[2] + u[2] * a + v[2] * b,
        ]
    }
}

const CUSP_W: f64 = 15.0;
const CUSP_R0: f64 = 30.0;
const CUSP_C: f64 = 56.0;
const CUSP_R2: f64 = 18.0;

#[allow(clippy::disallowed_methods)] // the test's operands, not ops computing geometry
fn cusp_block() -> CuspBlock {
    use solidcore_ops::sweep::{sweep_placed, SweepFrame};
    let (w, r0, c, r2) = (CUSP_W, CUSP_R0, CUSP_C, CUSP_R2);
    let rb = r0 + c;
    let q = (det::powi(rb - r2, 2) - c * c).sqrt();
    let phi_t = det::atan2(c, -q);
    let x = [1.0, 0.0, 0.0];
    let profile = [
        cusp_arc_x([-w, 0.0, 0.0], r0, 0.0, PI / 2.0),
        cusp_arc_x([-w, 0.0, -c], rb, PI / 2.0, phi_t),
        cusp_arc_x([-w, -q, 0.0], r2, phi_t, PI),
        Curve::Line {
            start: [-w, -q - r2, 0.0],
            end: [-w, r0, 0.0],
        },
    ];
    let mut body = extrude(&profile, x, 2.0 * w, 0.0, DraftCorner::Curvature, true).unwrap();
    // cut 1: the front rounded to a ball
    let h = r0 + 15.0;
    let ya = |x: f64| (r0 * r0 - x * x).sqrt();
    let tool1 = [
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: x,
            radius: r0,
            start: det::atan2(ya(w), w),
            end: det::atan2(ya(w), -w),
        },
        Curve::Line {
            start: [-w, ya(w), 0.0],
            end: [-w, h, 0.0],
        },
        Curve::Line {
            start: [-w, h, 0.0],
            end: [w + 0.2, h, 0.0],
        },
        Curve::Line {
            start: [w + 0.2, h, 0.0],
            end: [w, ya(w), 0.0],
        },
    ];
    let (s1, _, _) = sweep_placed(
        &tool1,
        &[cusp_arc_x([0.0; 3], r0, 0.0, PI / 2.0)],
        SweepFrame::Follow,
        true,
    )
    .unwrap();
    body = boolean(body, s1, BooleanOp::Subtract).unwrap().unwrap();
    // cut 2: two curved triangles touching at their cusps, swept along the top arc
    let path2 = [cusp_arc_x([0.0, 0.0, -c], rb, PI / 2.0, phi_t)];
    for s in [1.0_f64, -1.0] {
        let za = ya(s * w);
        let (a, b, cc) = ([s * w, 0.0, za], [0.0, 0.0, r0], [s * w, 0.0, r0]);
        let ta = det::atan2(za, s * w);
        let arc = |start: f64, end: f64| Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, -1.0, 0.0],
            reference: x,
            radius: r0,
            start,
            end,
        };
        let tri = if s > 0.0 {
            [
                arc(ta, PI / 2.0),
                Curve::Line { start: b, end: cc },
                Curve::Line { start: cc, end: a },
            ]
        } else {
            [
                arc(PI / 2.0, ta),
                Curve::Line { start: a, end: cc },
                Curve::Line { start: cc, end: b },
            ]
        };
        let (s2, _, _) = sweep_placed(&tri, &path2, SweepFrame::Follow, true).unwrap();
        body = boolean(body, s2, BooleanOp::Subtract).unwrap().unwrap();
    }
    assert_eq!(body.counts().unwrap(), [9, 19, 12], "the block after cut 2");
    // cut 3's sketch plane: cut 2's end face
    let alpha = phi_t - PI / 2.0;
    let v = [0.0, -det::sin(alpha), det::cos(alpha)];
    let u = [-1.0, 0.0, 0.0];
    let normal = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    CuspBlock {
        body,
        origin: [0.0, 0.0, -c],
        u,
        v,
        normal,
        back: (-q, r2, phi_t),
    }
}

/// Cut 3's two tools: the end face's triangles as a sketch on that face reads them back,
/// each point moved by a few billionths of a millimetre (`noise`, seeded by `seed`) and each
/// arc's radius taken from its start point, swept along the back arc to the floor.
#[allow(clippy::disallowed_methods)] // the test's operands, not ops computing geometry
fn cusp_tools(block: &CuspBlock, seed: u32, noise: f64) -> Vec<Body> {
    use solidcore_ops::sweep::{sweep_placed, SweepFrame};
    let (w, r0, c) = (CUSP_W, CUSP_R0, CUSP_C);
    let rnd = |j: u32| {
        let t = det::sin(f64::from(seed) * 12.9898 + f64::from(j) * 78.233) * 43758.5453;
        (t - t.floor()) * 2.0 - 1.0
    };
    let pt = |j: u32, a: f64, b: f64| (a + noise * rnd(2 * j), b + noise * rnd(2 * j + 1));
    let (side, top) = (c + (r0 * r0 - w * w).sqrt(), c + r0);
    let p1 = pt(1, w, side);
    let p2 = pt(2, w, top);
    let p3 = pt(3, 0.0, c);
    let p4 = pt(4, 0.0, top);
    let p5 = pt(5, -w, side);
    let p6 = pt(6, -w, top);
    // an arc about `cen` from `a` to `b`, counter-clockwise, its radius to `a`
    let arc = |cen: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        let start = det::atan2(a.1 - cen.1, a.0 - cen.0);
        let mut sweep = det::atan2(b.1 - cen.1, b.0 - cen.0) - start;
        while sweep <= 1e-12 {
            sweep += 2.0 * PI;
        }
        Curve::Arc {
            center: block.sketch_point(cen),
            axis: block.normal,
            reference: block.u,
            radius: (det::powi(a.0 - cen.0, 2) + det::powi(a.1 - cen.1, 2)).sqrt(),
            start,
            end: start + sweep,
        }
    };
    let line = |a, b| Curve::Line {
        start: block.sketch_point(a),
        end: block.sketch_point(b),
    };
    let (yc, r2, phi_t) = block.back;
    let path = [cusp_arc_x([0.0, yc, 0.0], r2, phi_t, PI)];
    [
        vec![line(p1, p2), arc(p3, p1, p4), line(p2, p4)],
        vec![arc(p3, p4, p5), line(p4, p6), line(p5, p6)],
    ]
    .iter()
    .map(|region| {
        sweep_placed(region, &path, SweepFrame::Follow, true)
            .unwrap()
            .0
    })
    .collect()
}

/// #15049: a sweep cut whose profile has a cusp, an arc running tangentially into a line,
/// swept round the axis of a cylinder that line sweeps onto. Within a few hundredths of a
/// millimetre of the cusp both of the tool's edges there, and its faces swept from them,
/// lie within the tolerance of each other and of the block, so where the rounding of the
/// sketch's points puts a crossing there decided the topology: the coaxial surfaces crossed
/// 3e-5 to 2.5e-4 from the cusp, and the touch of the tool's line with the block's arc
/// was a crossing as far off, and the imprint failed (no vertex at an edge definition's end)
/// or the merge did. With each contact read as one touch at the cusp, the cut builds
/// whatever the rounding. Seeds whose points were 5e-10 and 1e-9 off; each failed before.
/// Then seeds that failed at the other two contacts, 5e-10 to 3e-9 off: where the cut ends
/// on the floor, the floor's section of the tool's arc face crossed the floor's side once
/// 2.5e-4 from the cusp and the result was not a solid (seeds 32, 3, 4); and where it
/// starts, the touch of the block's arc face and the tool's line face was found 1.5e-4 from
/// the cusp and split the tool's line edge alone, and the merge failed (seeds 2, 14).
#[test]
#[allow(clippy::disallowed_methods)] // the oracle points' closed form, not ops computing geometry
fn a_cusp_swept_onto_a_coaxial_cylinder_cuts_whatever_the_sketch_rounding() {
    all_fixes();
    let block = cusp_block();
    for (seed, noise) in [
        (0, 0.0),
        (7, 5e-10),
        (12, 5e-10),
        (22, 5e-10),
        (8, 1e-9),
        (28, 1e-9),
        (33, 1e-9),
        (2, 5e-10),
        (32, 5e-10),
        (3, 1e-9),
        (4, 3e-9),
        (14, 3e-9),
    ] {
        let tools = cusp_tools(&block, seed, noise);
        // the tools lie inside the block, touching its back face and each other: the cut
        // removes their volumes, no more and no less
        let removed: f64 = tools.iter().map(volume).sum();
        let expected = volume(&block.body) - removed;
        // points of the tools' faces halfway along the back arc, each turned there from the
        // sketch: the middle of each triangle's arc, which bounds the result (its side line
        // sweeps onto the block's side, which the cut opens); and a point inside each
        // triangle, which the cut removes
        let (yc, _, phi_t) = block.back;
        let beta = (PI - phi_t) / 2.0;
        let swept = |(a, b): (f64, f64)| {
            let p = block.sketch_point((a, b));
            let (y, z) = (p[1] - yc, p[2]);
            [
                p[0],
                yc + y * det::cos(beta) - z * det::sin(beta),
                y * det::sin(beta) + z * det::cos(beta),
            ]
        };
        let (w, r0, c) = (CUSP_W, CUSP_R0, CUSP_C);
        let top = c + r0;
        let mid_arc = det::atan2((r0 * r0 - w * w).sqrt(), w) / 2.0 + PI / 4.0;
        let on_faces: Vec<[f64; 3]> = [1.0, -1.0]
            .iter()
            .map(|&sgn: &f64| swept((sgn * r0 * det::cos(mid_arc), c + r0 * det::sin(mid_arc))))
            .collect();
        let removed_points: Vec<[f64; 3]> = [1.0, -1.0]
            .iter()
            .map(|&sgn: &f64| swept((sgn * 12.0, top - 0.3)))
            .collect();
        for order in [[1usize, 0], [0, 1]] {
            let mut body = block.body.copy().unwrap();
            for k in order {
                body = boolean(body, tools[k].copy().unwrap(), BooleanOp::Subtract)
                    .unwrap_or_else(|e| panic!("seed {seed}, tools {order:?}: {e:?}"))
                    .unwrap_or_else(|| panic!("seed {seed}, tools {order:?}: empty"));
            }
            assert_eq!(
                body.counts().unwrap(),
                [8, 17, 11],
                "seed {seed}, tools {order:?}"
            );
            let report = body.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "seed {seed}, tools {order:?}: {}",
                report.text
            );
            let (_, faces_order) = body.to_record().unwrap();
            let faces: Vec<usize> = (0..8).collect();
            for &at in &on_faces {
                let closest = body
                    .closest_to_point(&faces_order, &faces, &[], at)
                    .unwrap()
                    .unwrap();
                // written to accept: a NaN distance fails
                assert!(
                    closest.distance <= 1e-6,
                    "seed {seed}, tools {order:?}: {at:?} is {} off the result",
                    closest.distance
                );
            }
            for &at in &removed_points {
                assert_eq!(
                    body.classify_point(at).unwrap(),
                    PointClass::Outside,
                    "seed {seed}, tools {order:?}: {at:?} is not cut away"
                );
            }
            // written to accept: a NaN volume fails
            let v = volume(&body);
            assert!(
                (v - expected).abs() <= 1e-6 * expected,
                "seed {seed}, tools {order:?}: volume {v} against {expected} ({removed} removed)"
            );
        }
    }
}

#[test]
fn an_imprint_cuts_the_faces_the_tool_crosses() {
    all_fixes();
    let body = make_box([0.0, 0.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
    let tool = make_box([1.0, -1.0, -1.0], [4.0, 4.0, 4.0]).unwrap();
    let (r, changed) = imprint(body, tool).unwrap();
    assert!(changed);
    assert!(r.counts().unwrap()[0] > 6, "{:?}", r.counts());
    assert!(r.is_manifold_solid().unwrap());
    // a tool apart from the body cuts nothing: the body comes back, not dropped
    let body = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let tool = make_box([5.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let (r, changed) = imprint(body, tool).unwrap();
    assert!(!changed);
    assert_eq!(r.counts().unwrap(), [6, 12, 8]);
    assert!(near(volume(&r), 1.0), "{}", volume(&r));
}

/// The C1 cubic spline through `fit` (each point's tangent half the chord of its neighbours, as a
/// sketch's fit spline has it) as one B-spline over its Bezier spans (each inner knot held three
/// times), placed in space by `at`.
fn c1_spline(fit: &[[f64; 2]], at: impl Fn([f64; 2]) -> [f64; 3]) -> Curve {
    let n = fit.len();
    let half_chord = |i: usize| {
        let (a, b) = (fit[i.saturating_sub(1)], fit[(i + 1).min(n - 1)]);
        [(b[0] - a[0]) * 0.5, (b[1] - a[1]) * 0.5]
    };
    let placed = |q: [f64; 2]| {
        let p = at(q);
        [p[0], p[1], p[2], 1.0]
    };
    let mut points = vec![placed(fit[0])];
    let mut knots = vec![0.0; 4];
    for i in 0..n - 1 {
        let (p, q, tp, tq) = (fit[i], fit[i + 1], half_chord(i), half_chord(i + 1));
        points.push(placed([p[0] + tp[0] / 3.0, p[1] + tp[1] / 3.0]));
        points.push(placed([q[0] - tq[0] / 3.0, q[1] - tq[1] / 3.0]));
        points.push(placed(q));
        knots.extend([(i + 1) as f64; 3]);
    }
    knots.push((n - 1) as f64);
    Curve::Nurbs {
        degree: 3,
        points,
        knots,
    }
}

/// One face over a whole spline of three spans (a roof: the spline on the XZ plane from x = -2
/// to 55, swept 60 along y) imprinted by a wall swept up z over another spline, from (0, 0) to
/// (52, 15) on XY (solidcore#3563). The wall stops inside the roof, so the imprint places one
/// edge inside the face, from (0, 0) to (52, 15) seen from above, and cuts no face: [`imprint`]'s
/// flag (a face cut) is false, [`imprint_edges`]'s (anything placed) true, and the body has one
/// face, its four edges and the new one, its four corners and the new edge's two ends. The other
/// way round the roof crosses the wall from end to end and cuts it in two.
#[test]
fn an_imprint_that_places_an_edge_inside_a_face_cuts_none_but_places_it() {
    all_fixes();
    let roof = || {
        let side = c1_spline(
            &[[-2.0, 15.0], [15.0, 3.0], [35.0, 17.0], [55.0, 5.0]],
            |q| [q[0], -30.0, q[1]],
        );
        extrude(
            &[side],
            [0.0, 1.0, 0.0],
            60.0,
            0.0,
            DraftCorner::default(),
            false,
        )
        .unwrap()
    };
    let wall = || {
        let top = c1_spline(&[[0.0, 0.0], [9.5, 12.0], [30.5, 7.0], [52.0, 15.0]], |q| {
            [q[0], q[1], -1.0]
        });
        extrude(
            &[top],
            [0.0, 0.0, 1.0],
            21.0,
            0.0,
            DraftCorner::default(),
            false,
        )
        .unwrap()
    };
    assert_eq!(
        roof().counts().unwrap(),
        [1, 4, 4],
        "one face over the three spans"
    );
    let (r, cut) = imprint(roof(), wall()).unwrap();
    assert!(!cut, "no face is cut");
    assert_eq!(r.counts().unwrap(), [1, 5, 6]);
    let (r, placed) = imprint_edges(roof(), wall()).unwrap();
    assert!(placed, "an edge is placed");
    assert_eq!(r.counts().unwrap(), [1, 5, 6]);
    let (record, _) = r.to_record().unwrap();
    for end in [[0.0, 0.0], [52.0, 15.0]] {
        assert!(
            record
                .vertices
                .iter()
                .any(|v| (v.point[0] - end[0]).abs() < 1e-6 && (v.point[1] - end[1]).abs() < 1e-6),
            "a vertex above {end:?}: {:?}",
            record.vertices.iter().map(|v| v.point).collect::<Vec<_>>()
        );
    }
    let (w, cut) = imprint(wall(), roof()).unwrap();
    assert!(cut, "the roof cuts the wall");
    assert_eq!(w.counts().unwrap()[0], 2);
    assert!(imprint_edges(wall(), roof()).unwrap().1);
}

/// The kernel rig's case `booleans/<case>`: its entry, and its operand bodies by name, read
/// under the corpus's fix set.
fn corpus_case(case: &str) -> (Value, impl Fn(&str) -> Body) {
    let corpus = format!(
        "{}/../solidcore/tests/kernel_cases",
        env!("CARGO_MANIFEST_DIR")
    );
    session::set_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let entry: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{corpus}/booleans/{case}.json")).unwrap(),
    )
    .unwrap();
    let gz = std::fs::File::open(format!("{corpus}/booleans/{case}.bodies.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let records: Value = serde_json::from_str(&text).unwrap();
    let trusted = entry["bodies"].clone();
    let body = move |name: &str| {
        let record: Record = serde_json::from_value(records[name].clone()).unwrap();
        Body::from_record(&record, trusted[name]["trusted"].as_bool().unwrap())
            .unwrap()
            .0
    };
    (entry, body)
}

/// The case `booleans/13462-rod-cut-by-two-counter-wound-channel-coils`: a rod cut by two
/// one-turn screw sweeps of one channel profile, one of each hand, from its top face. The
/// profile's radial walls meet the rod's cylinder, so each sweep's rail there is a helix on it,
/// and the two rails cross. The crossing is found more than once, a few 1e-12 apart in the
/// rail's parameter; the new edge along the second rail took the interval its UV curve's trim
/// had snapped onto a knot of its own, 2.4e-12 before the 3D curve's end (`SmEdge` test 2).
/// Its operands, and the result graded: one valid solid of the case's closed form (its
/// `expected.method`). The volume is measured to 1e-7, ten times finer than the case's
/// tolerance.
fn counter_wound_sweeps() -> (impl Fn(&str) -> Body, impl Fn(&str, &Body)) {
    let (entry, body) = corpus_case("13462-rod-cut-by-two-counter-wound-channel-coils");
    let want = entry["expected"]["volume_mm3"].as_f64().unwrap();
    let rel = entry["expected"]["tolerance"]["rel"].as_f64().unwrap();
    let graded = move |how: &str, r: &Body| {
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "cut {how}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "cut {how}");
        let v = r.volume(1e-7).unwrap();
        assert!(
            (v - want).abs() <= rel * want,
            "cut {how}: volume {v}, closed form {want}"
        );
    };
    (body, graded)
}

/// The second sweep cut from the rod the first one cut, as SolidCraft does it and the case
/// records it. b14 is the rod cut by the right-handed sweep as the case's run read it back from
/// its record, b5 the left-handed sweep.
#[test]
fn a_rod_cut_by_two_counter_wound_channel_sweeps_is_valid() {
    let (body, graded) = counter_wound_sweeps();
    let r = boolean(body("b14"), body("b5"), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    graded("in turn", &r);
}

/// The same rod cut by the union of the two sweeps (b4 and b5) at once: the same edge, through
/// the union first. b6 is the rod.
#[test]
#[ignore = "the sweeps' union and the cut by it take about 80 s unoptimised; the cut in turn \
            covers the same edge"]
fn a_rod_cut_by_the_union_of_two_counter_wound_channel_sweeps_is_valid() {
    let (body, graded) = counter_wound_sweeps();
    let both = union_all(vec![body("b4"), body("b5")]).unwrap();
    let r = boolean(body("b6"), both, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    graded("by the union", &r);
}

/// A dome turned about y from a quarter disc whose arc SolidCraft drew through a point written to
/// eight decimals (#13713): the arc's circle has radius 10 + 1.01e-8, and the arc starts 1.01e-9
/// rad above the x axis, so the dome's base circle lies 1.01e-8 above y = 0. Its seam lies in
/// z = 0 on +x.
fn rounded_dome() -> Body {
    let r = 10.000_000_010_132_878;
    let profile = [
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 1.013_287_798_059_198_8e-9,
            end: 1.570_796_325_781_608_9,
        },
        Curve::Line {
            start: [0.0, r, 0.0],
            end: [0.0; 3],
        },
        Curve::Line {
            start: [0.0; 3],
            end: [r, 1.013_287_799_085_951e-8, 0.0],
        },
    ];
    revolve(&profile, [0.0; 3], [0.0, -1.0, 0.0], TAU, true).unwrap()
}

/// One valid solid of `counts` faces, edges and vertices and `want` mm³ (the dome's 1e-8 off
/// its circle moves the volume by about 1e-9 relative).
fn one_valid_solid(r: &Body, counts: [usize; 3], want: f64) {
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    assert_eq!(r.counts().unwrap(), counts);
    assert!(near(volume(r), want), "{}, closed form {want}", volume(r));
}

/// The rounded dome joined flat to a cylinder of radius 10 below it, its seam on the dome's. The
/// two seams end 1.43e-8 apart at the vertex they share, 1.01e-8 radially and 1.01e-8 along the
/// seam, and not at all across it: the result is valid (no face test 36, "Face Near missing
/// Seam"), V = 2/3·π·10³ + π·10²·15.
#[test]
fn a_dome_1e_8_off_its_circle_joins_flat_to_a_cylinder() {
    all_fixes();
    let circle = [Curve::Arc {
        center: [0.0, -15.0, 0.0],
        axis: [0.0, 1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: TAU,
    }];
    let cylinder = extrude(
        &circle,
        [0.0, 1.0, 0.0],
        15.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let r = boolean(cylinder, rounded_dome(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    one_valid_solid(&r, [3, 4, 3], 2.0 / 3.0 * PI * 1e3 + PI * 1e2 * 15.0);
}

/// The rounded dome joined to its mirror image about y = 0: the two seams end 2.03e-8 apart, along
/// the seam only. The result is a valid sphere, V = 4/3·π·10³.
#[test]
fn a_dome_1e_8_off_its_circle_joins_to_its_mirror() {
    all_fixes();
    let mirror = rounded_dome();
    mirror
        .transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    let r = boolean(rounded_dome(), mirror, BooleanOp::Union)
        .unwrap()
        .unwrap();
    one_valid_solid(&r, [2, 3, 3], 4.0 / 3.0 * PI * 1e3);
}

/// Cancel stops the full check of a long coil cut (solidcore#3247): a 20-turn square coil cut
/// from a cylinder, the case of tangency-labs/solidcraft#3962, whose check takes seconds (most
/// of the cut's time, in the edges' curve analyses). Measured in the token's polls, not in
/// time: a counting token (`CancelToken::after_polls`) first counts the polls of the whole
/// check, `whole`; a token cancelled from a quarter of them then stops the check of the same
/// cut moved up by 1 there. It returns `Cancelled`, and the token is polled exactly once after
/// the poll that cancelled it: by the session as the call returns, asking whether it was
/// cancelled (`run_with`, after the kernel's call). Any further poll would be work done after
/// the cancel. (The second check is of the moved cut, not of the same one: a check skips the
/// geometric tests of neighbourhoods an earlier check on the kernel found clean,
/// `solidcore::geom::check_memo`, so the same cut checked again polls far fewer times. The
/// moved cut has no neighbourhood in common with it, so its check is as whole as the first.)
#[test]
fn the_check_of_a_long_coil_cut_stops_on_cancel() {
    use solidcore_ops::cancel::{within, CancelToken};
    use solidcore_ops::sweep::{screw_sweep, Curve};
    // (the cut, moved up by `dz`)
    let cut_at = |dz: f64| {
        let corners = [
            [19.0, 0.0, 12.0 + dz],
            [32.0, 0.0, 12.0 + dz],
            [32.0, 0.0, 25.0 + dz],
            [19.0, 0.0, 25.0 + dz],
        ];
        let square: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        let coil = screw_sweep(
            &square,
            [0.0, 0.0, dz],
            [0.0, 0.0, 1.0],
            15.24,
            20.0,
            None,
            15.24e-4,
        )
        .unwrap();
        let stock = solidcore_ops::make_cylinder([0.0, 0.0, dz], 20.0, 304.5).unwrap();
        boolean(stock, coil, BooleanOp::Subtract).unwrap().unwrap()
    };
    let cut = cut_at(0.0);
    let probe = CancelToken::after_polls(u64::MAX);
    within(&probe, || cut.check(CheckLevel::All)).unwrap();
    let whole = probe.polls().unwrap();
    let n = whole / 4;
    // cancelled well inside the check, not at its last poll
    assert!(n >= 1 && whole >= 2 * n, "the check polls {whole} times");
    let moved = cut_at(1.0);
    let token = CancelToken::after_polls(n);
    let r = within(&token, || moved.check(CheckLevel::All));
    eprintln!(
        "the check polls {whole} times; cancelled at {n}, polled {:?}",
        token.polls()
    );
    assert_eq!(r.map(|_| ()), Err(Error::Cancelled));
    assert_eq!(token.polls(), Some(n + 1));
}

/// tangency-labs/solidcraft#22578: a rod along x (0 to 72, radius 4, chamfered ends, relief
/// grooves of radius 3.25 at x 25 to 25.5 and 46.5 to 47) and a thread cut of pitch 1.25 and
/// 21.25 turns from x = -1.25 along +x, a 60 degree V with a rounded root, its top on the rod's
/// radius, so the coil's outer wall is a cylinder on the rod's own. The cut was refused by the
/// check (a loop's edges one whole period apart in u) where its twin, the same cut from
/// x = 73.25 along -x, builds. The twin is this design turned half a turn about the vertical
/// line through x = 36, which maps the rod, its seam half-plane (y 0, z above the axis), the
/// coil's profile and its half turns onto themselves: both cuts are one valid solid with the
/// same face, edge and vertex counts. The coil comes to the cut through its record, as
/// SolidCraft's does: its walls are their certified nets, without the screw definitions the
/// record has no field for (built and cut in memory, with them, it built before too).
///
/// The volume is the rod's (Pappus over its polygon) less the thread's part inside it,
/// integrated over the screw motion (volume element r dr du dphi; the chord of the profile at
/// each radius, an exact integral along x, adaptive in r): 3430.968886633128 mm³, to 1e-12.
/// The coil's walls lie within the sweep's tolerance of their screw surfaces, so the cut's
/// volume is within the coil's area times that tolerance of it. Both end discs of the rod stay
/// whole (the cut lost the one at x = 0).
#[test]
fn a_right_handed_coil_cut_on_a_rod_builds_like_its_twin() {
    use solidcore_ops::sweep::screw_sweep;
    all_fixes();
    let rod = [
        [0.0, 0.0],
        [72.0, 0.0],
        [72.0, 3.375],
        [71.375, 4.0],
        [47.75, 4.0],
        [46.99999999999999, 3.2500000000000027],
        [46.49999999999999, 3.250000000000003],
        [45.750000000000014, 4.0],
        [26.25, 4.0],
        [25.500000000000004, 3.2500000000000013],
        [25.0, 3.2500000000000013],
        [24.250000000000007, 4.0],
        [0.6250000000000021, 4.0],
        [0.0, 3.375],
    ];
    // (x, z) to (x, 0, z); `flip` turns it half a turn about the line x = 36 along z, which
    // leaves the rod as it is (its polygon is its own image, to the last bits as sketched)
    let at = |[x, z]: [f64; 2], flip: bool| {
        if flip {
            [72.0 - x, 0.0, z]
        } else {
            [x, 0.0, z]
        }
    };
    let (pitch, turns, tolerance) = (1.25, 21.25, 1.25e-4);
    let exact = 3_430.968_886_633_128;
    let cut = |flip: bool| {
        let n = rod.len();
        let profile: Vec<Curve> = (0..n)
            .map(|i| Curve::Line {
                start: at(rod[i], false),
                end: at(rod[(i + 1) % n], false),
            })
            .collect();
        let stock = revolve(&profile, [0.0; 3], [1.0, 0.0, 0.0], TAU, true).unwrap();
        // the V: its root an arc of radius 0.1 about (-1.25, 3.475), its flanks up to radius 4
        let root = (-1.250_000_000_000_000_2, 3.474_999_999_999_999_6);
        let (a, b) = (
            [-1.336_602_540_378_443_4, 3.425],
            [-1.163_397_459_621_557, 3.425],
        );
        let (c, d) = (
            [-0.831_421_054_837_520_5, 4.0],
            [-1.668_578_945_162_48, 4.0],
        );
        // the arc counter-clockwise about -y from a to b, angle 0 along +x (both turned too)
        let s = if flip { -1.0 } else { 1.0 };
        let section = vec![
            Curve::Arc {
                center: at([root.0, root.1], flip),
                axis: [0.0, -s, 0.0],
                reference: [s, 0.0, 0.0],
                radius: 0.099_999_999_999_999_31,
                start: -2.617_993_877_991_492_6,
                end: -0.523_598_775_598_300_9,
            },
            Curve::Line {
                start: at(b, flip),
                end: at(c, flip),
            },
            Curve::Line {
                start: at(c, flip),
                end: at(d, flip),
            },
            Curve::Line {
                start: at(d, flip),
                end: at(a, flip),
            },
        ];
        let origin = at([root.0, 0.0], flip);
        let swept = screw_sweep(
            &section,
            origin,
            [s, 0.0, 0.0],
            pitch,
            turns,
            None,
            tolerance,
        );
        // as SolidCraft hands it to the cut: through its record, its walls their nets alone
        let coil = Body::from_record(&swept.unwrap().to_record().unwrap().0, true)
            .unwrap()
            .0;
        // only the coil's walls stray from their surfaces, by the tolerance at most, and the
        // cut keeps no more of them than the coil has
        let bound = coil.area(1e-8).unwrap() * tolerance;
        let r = boolean(stock, coil, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("flip {flip}: {e:?}"))
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        let v = volume(&r);
        let counts = r.counts().unwrap();
        eprintln!(
            "flip {flip}: volume {v} bound {bound} counts {counts:?} {}",
            report.text
        );
        assert!(report.is_valid(), "flip {flip}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "flip {flip}");
        assert!((v - exact).abs() <= bound, "flip {flip}: {v} vs {exact}");
        // the rod's end discs, both whole: the coil's caps lie outside the rod (the start
        // cap past its end, the end cap over the groove, whose radius is under the root's)
        let (record, order) = r.to_record().unwrap();
        let discs: Vec<(f64, f64)> = (0..record.faces.len())
            .filter_map(|i| match &record.faces[i].surface {
                Surface::Plane { origin, .. } | Surface::PlaneThrough { origin, .. } => {
                    Some((origin[0], r.face_area(&order, i, 1e-10).unwrap()))
                }
                _ => None,
            })
            .collect();
        let disc = PI * 3.375 * 3.375;
        assert_eq!(discs.len(), 2, "flip {flip}: {discs:?}");
        for (x, a) in &discs {
            assert!(*x == 0.0 || *x == 72.0, "flip {flip}: {discs:?}");
            assert!((a - disc).abs() <= 1e-9 * disc, "flip {flip}: {discs:?}");
        }
        counts
    };
    // the twin first: it built before this change too
    let twin = cut(true);
    assert_eq!(cut(false), twin);
}

/// tangency-labs/solidcraft#30859: a modelled M4 thread in a cross hole of an imported tube. A
/// tube along x (outer radius 10, bore radius 4, x 0 to 40) has a hole of radius 1.65 drilled
/// along z at x = 26, from its outside into its bore. The groove SolidCraft cuts for an M4x0.7
/// internal thread is the screw sweep about the hole's axis (pitch 0.7, right-handed about +z)
/// of a trapezoid in the plane x = 26: 60° flanks, a flat of P/8 = 0.0875 at radius 2.01858
/// (half-width b = 0.04375) widening by tan 30° per mm inwards to radius 1.579 inside the hole
/// (half-width a = 0.29754). It starts 1.05617 below the bore's top, in the bore's air, and
/// runs 0.7 past the tube's top, in the outside air, so neither end cap meets material.
///
/// The tube's rim where the hole meets its outside is a saddle whose slope along the hole's
/// circumference reaches r² / 2R = 0.136 mm per radian; the groove's flanks rise 0.7 / 2π =
/// 0.111. So the rim runs nearly parallel to a flank over tens of degrees. A STEP import gives
/// every edge of the tube the file's tolerance of 0.01, and at that width the rim lies in the
/// flank's band over that whole stretch: the cut was refused, the intersection loop left open
/// across the cut. At 0.005 it built.
///
/// The cut's volume is the groove's part inside the tube's wall: over the hole's polar
/// coordinates (ρ from 1.65 to 2.01858, φ), the length in z of the wall (z from √(16 − y²) to
/// √(100 − y²), y = ρ sin φ) that the groove's band (half-width b + (2.01858 − ρ) tan 30°
/// about the helix of each turn) covers, integrated with ρ dρ dφ: 10.9022944 mm³ (Gauss
/// quadrature, stable to 3e-7 from 64 to 128 points in ρ and 2000 to 8000 in φ). The groove's
/// walls lie within the sweep's tolerance of their screw surfaces, so the cut is within the
/// groove's area times that tolerance of it. The tube read at the import's tolerance is the
/// same exact geometry as the tube built at the kernel's, so both cuts give one valid solid of
/// the same face, edge and vertex counts.
#[test]
fn a_thread_in_a_cross_hole_of_a_tube_imported_at_a_loose_tolerance_cuts() {
    use solidcore_ops::sweep::{screw_sweep_with, ScrewSweepOptions, ScrewWalls};
    all_fixes();
    // z to x: a quarter turn about y
    let along_x = |b: Body| {
        b.transform(&[
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        b
    };
    let tube = |tolerance: Option<f64>| {
        let outer = along_x(solidcore_ops::make_cylinder([0.0; 3], 10.0, 40.0).unwrap());
        let bore = along_x(solidcore_ops::make_cylinder([0.0, 0.0, -1.0], 4.0, 42.0).unwrap());
        let tube = boolean(outer, bore, BooleanOp::Subtract).unwrap().unwrap();
        // the walls' seams to y = -10 and y = -4, away from the hole
        tube.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        let hole = solidcore_ops::make_cylinder([26.0, 0.0, 2.0], 1.65, 10.0).unwrap();
        let drilled = boolean(tube, hole, BooleanOp::Subtract).unwrap().unwrap();
        let (mut record, _) = drilled.to_record().unwrap();
        // as a STEP import reads it: the file's tolerance on the body, every edge and vertex
        if let Some(t) = tolerance {
            record.tolerance = t;
            record.edges.iter_mut().for_each(|e| e.tolerance = t);
            record.vertices.iter_mut().for_each(|v| v.tolerance = t);
        }
        Body::from_record(&record, true).unwrap().0
    };
    let (r1, r2) = (1.578_999_985_516_339_2, 2.018_581_654_009_754_5);
    let (a, b) = (0.297_542_594_635_495, 0.043_75);
    let (pitch, below, tolerance) = (0.7, 1.056_169_603_019_37, 7e-5);
    let z0 = 4.0 - below;
    let turns = (10.0 - 4.0 + below + pitch) / pitch;
    let groove = || {
        let corners = [
            [26.0, r1, z0 - a],
            [26.0, r2, z0 - b],
            [26.0, r2, z0 + b],
            [26.0, r1, z0 + a],
        ];
        let profile: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        let options = ScrewSweepOptions {
            law: None,
            tolerance,
            walls: ScrewWalls::Joined,
        };
        let swept = screw_sweep_with(
            &profile,
            [26.0, 0.0, z0],
            [0.0, 0.0, 1.0],
            pitch,
            turns,
            &options,
        );
        // as SolidCraft hands it to the cut: through its record
        Body::from_record(&swept.unwrap().to_record().unwrap().0, true)
            .unwrap()
            .0
    };
    let exact = 10.902_294_4;
    let cut = |at: Option<f64>| {
        let stock = tube(at);
        let before = volume(&stock);
        let coil = groove();
        let bound = coil.area(1e-8).unwrap() * tolerance + 1e-6;
        let r = boolean(stock, coil, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("tolerance {at:?}: {e:?}"))
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "tolerance {at:?}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "tolerance {at:?}");
        let removed = before - volume(&r);
        assert!(
            (removed - exact).abs() <= bound,
            "tolerance {at:?}: {removed} vs {exact} (bound {bound})"
        );
        r.counts().unwrap()
    };
    // the twin first: it built before this change too
    let twin = cut(None);
    assert_eq!(cut(Some(0.01)), twin);
}

/// tangency-labs/solidcore#3446: a helical groove cut into a shaft from its end face. A circle
/// of radius 1 on the top face of a cylinder of radius 10 and height 30, centred on the rim at
/// (10, 0), is carried 6 turns at pitch 3 down the axis by a screw motion (`s = -1`: the axis
/// -z, right-handed about it, as SolidCraft's reversed coil). The check refused the cut: the
/// inner arc of the circle on the top face, where the coil's start cap meets its wall, kept a
/// UV trim on the wall 0.0137 off the wall's boundary line, which the coil's own trim lies on.
/// Its mirror image in the plane y = 0 (`s = 1`: the axis +z and pitch -3, the same descent
/// turned the other way) built. The stock and the circle are their own mirror images, so both
/// cuts are one valid solid with the same face, edge and vertex counts.
///
/// Every slice of the coil square to the axis, from z = 12 to 30, is the circle turned about
/// the axis, and so is its part inside the cylinder: the lens of the circle (radius r = 1, its
/// centre d = 10 from the axis) and the cylinder's disc (R = 10), of area
/// r² acos((d² + r² - R²) / 2dr) + R² acos((d² + R² - r²) / 2dR) -
/// √((-d + r + R)(d + r - R)(d - r + R)(d + r + R)) / 2. The cut's volume is the
/// cylinder's, 3000 π, less 18 lenses (Cavalieri). The coil's wall lies within the sweep's
/// tolerance of its screw surface, so the cut's volume is within the coil's area times that
/// tolerance of it.
///
/// The counts: the groove's two helices on the cylinder (radius 10, where the circle crosses
/// it at angles ±acos(-1/20) about its centre) cross the cylinder's seam half-plane (y 0,
/// x > 0) once a turn; the groove covers the seam just below the top face and over the end
/// cap, so the seam is left in seven pieces: six between the groove's turns and the one
/// below the end cap. Vertices: those 14 ends, and the ends of the circle's inner arc on the
/// top face and on the end cap: 18. Faces: the top and bottom discs, the coil's wall and its
/// end cap inside the shaft, and the cylinder's side in seven pieces between them: 11.
/// Edges by Euler's formula for one shell without a handle: 18 + 11 - 2 = 27.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_coil_cut_from_a_circle_on_a_shafts_end_face_builds_like_its_mirror_image() {
    use solidcore_ops::sweep::screw_sweep;
    all_fixes();
    let (r, d, big, height) = (1.0_f64, 10.0_f64, 10.0_f64, 30.0_f64);
    let (pitch, turns) = (3.0, 6.0);
    // SolidCraft's coil tolerance: a ten-thousandth of the pitch
    let tolerance = pitch * 1e-4;
    let lens = r * r * det::acos((d * d + r * r - big * big) / (2.0 * d * r))
        + big * big * det::acos((d * d + big * big - r * r) / (2.0 * d * big))
        - ((-d + r + big) * (d + r - big) * (d - r + big) * (d + r + big)).sqrt() / 2.0;
    let exact = PI * big * big * height - pitch * turns * lens;
    let cut = |s: f64| {
        let stock = extrude(
            &[Curve::Arc {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: big,
                start: 0.0,
                end: TAU,
            }],
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let circle = Curve::Arc {
            center: [d, 0.0, height],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        };
        let swept = screw_sweep(
            &[circle],
            [0.0, 0.0, height],
            [0.0, 0.0, s],
            -s * pitch,
            turns,
            None,
            tolerance,
        );
        // as SolidCraft hands it to the cut: through its record, its wall its net alone
        let coil = Body::from_record(&swept.unwrap().to_record().unwrap().0, true)
            .unwrap()
            .0;
        let bound = coil.area(1e-8).unwrap() * tolerance;
        let c = boolean(stock, coil, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("s {s}: {e:?}"))
            .unwrap();
        let report = c.check(CheckLevel::All).unwrap();
        let v = volume(&c);
        let counts = c.counts().unwrap();
        eprintln!(
            "s {s}: volume {v} exact {exact} bound {bound} counts {counts:?} {}",
            report.text
        );
        assert!(report.is_valid(), "s {s}: {}", report.text);
        assert_eq!(c.solid_count().unwrap(), 1, "s {s}");
        assert!((v - exact).abs() <= bound, "s {s}: {v} vs {exact}");
        // one closed shell without a handle (the groove is open at the top face): Euler's
        // V - E + F = 2
        let [f, e, n] = counts;
        assert_eq!(n + f, e + 2, "s {s}: {counts:?}");
        counts
    };
    // the mirror image first: it built before this change too
    let twin = cut(1.0);
    assert_eq!(twin, [11, 27, 18]);
    assert_eq!(cut(-1.0), twin);
}

/// #31011: a helical groove milled across a ring sector by a tapered cutter (the benchmark
/// case `swept/frustum-screwed-across-ring-sector`). The block is the ring about z of radii 8 to
/// 12 and z from -1 to 1, over 60 degrees. The cutter is the frustum about the upright line
/// through (10, 0) of radius 0.4 at z = -0.6 and 1 at z = 1.4, carried from its turn of -140
/// degrees to that of +140 along the screw about z that rises 2 a turn; it starts and ends
/// clear of the block.
///
/// What the cutter passes over is cut as three screw sweeps of planar regions. The cone
/// (half angle a, tan a = 0.3, apex A on the cutter's axis) has the outward normal
/// (cos a cos p, cos a sin p, -sin a) on its line at angle p, and a point there moves with
/// (-y, x, k) per radian, k = 2 / 2 pi: the two are square where 10 cos a sin p = k sin a,
/// on the two lines at p and 180 degrees - p. The plane through them cuts the cutter in a
/// trapezoid, which sweeps the groove's walls; the cutter's two end discs sweep the rest.
/// The discs' walls touch the trapezoid's along the helices of its corners: tangent
/// contacts along a shared edge, which the surface intersection traced in steps of 1.3e-4.
///
/// The volume has no closed form: the case's reference is 65.20000349, on which two other
/// kernels agree to 9e-10. Each tool's walls lie within the sweep's tolerance of their screw
/// surfaces, so the cut is within the tools' areas times that tolerance of it.
#[test]
#[allow(clippy::disallowed_methods)] // the test's construction, not ops computing geometry
fn a_frustum_screwed_across_a_ring_sector_cuts_its_groove() {
    use solidcore_ops::sweep::screw_sweep;
    all_fixes();
    let reference = 65.200_003_49;
    let tolerance = 1e-4;
    let (lead, start, stop) = (2.0_f64, -140.0_f64, 140.0_f64);
    let (low, high, r_low, r_high) = (-0.6_f64, 1.4_f64, 0.4_f64, 1.0_f64);
    let a = ((r_high - r_low) / (high - low)).atan();
    let apex_z = low - r_low / a.tan();
    let sin_p = lead / TAU * a.tan() / 10.0;
    let cos_p = (1.0 - sin_p * sin_p).sqrt();
    // the contact plane through the apex: along x, and up the plane along `up`
    let up = [0.0, a.sin() * sin_p, a.cos()];
    let up_len = up[1].hypot(up[2]);
    // the plane's point at height z, `half` times its distance from the apex either side
    let half = a.sin() * cos_p / up_len;
    let corner_at = |side: f64, z: f64| {
        let b = (z - apex_z) * up_len / a.cos();
        [
            10.0 + side * half * b,
            b * up[1] / up_len,
            apex_z + b * up[2] / up_len,
        ]
    };
    let polygon = |p: &[[f64; 3]]| -> Vec<Curve> {
        (0..p.len())
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % p.len()],
            })
            .collect()
    };
    let trapezoid = polygon(&[
        corner_at(-1.0, low),
        corner_at(1.0, low),
        corner_at(1.0, high),
        corner_at(-1.0, high),
    ]);
    let disc = |z: f64, r: f64| {
        vec![Curve::Arc {
            center: [10.0, 0.0, z],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        }]
    };
    // swept from where it is drawn, then carried back to the screw's turn of `start`
    let screwed = |profile: &[Curve]| {
        let z = [0.0, 0.0, 1.0];
        let turns = (stop - start) / 360.0;
        let b = screw_sweep(profile, [0.0; 3], z, lead, turns, None, tolerance).unwrap();
        b.transform(&solidcore_ops::affine::rotation([0.0; 3], z, start.to_radians()).unwrap())
            .unwrap();
        b.transform(&solidcore_ops::affine::translation([0.0, 0.0, lead * start / 360.0]).unwrap())
            .unwrap();
        b
    };
    let section = polygon(&[
        [8.0, 0.0, -1.0],
        [12.0, 0.0, -1.0],
        [12.0, 0.0, 1.0],
        [8.0, 0.0, 1.0],
    ]);
    let mut block = revolve(
        &section,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        60f64.to_radians(),
        true,
    )
    .unwrap();
    let mut bound = 0.0;
    for profile in [trapezoid, disc(high, r_high), disc(low, r_low)] {
        let tool = screwed(&profile);
        bound += tool.area(1e-8).unwrap() * tolerance;
        block = boolean(block, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    let report = block.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(block.solid_count().unwrap(), 1);
    let v = volume(&block);
    eprintln!("volume {v} reference {reference} bound {bound}");
    assert!(
        (v - reference).abs() <= bound,
        "{v} vs {reference} within {bound}"
    );
}

/// #31191: a tilted box pushed aslant wholly through a plate (the benchmark case
/// `swept/tilted-box-pushed-aslant-through-plate`). The plate is the box from (-15, -15, 0) to
/// (15, 15, 4). The tool is the 4 x 3 x 2 box about (-2, -1, -8) with its edges along the
/// orthonormal `e1 = (2, 1, 2)/3`, `e2 = (-2, 2, 1)/3` and `e3 = (1, 2, -2)/3`, slid without
/// turning by `d = (4, 2, 18)` from wholly below the plate to wholly above it. What it passes
/// over is the box where it starts and its three leading faces (those facing along the slide:
/// `e1 . d`, `e2 . d` and `-e3 . d` are positive) each swept by `d`: three slanted prisms,
/// whose walls are planes and were surfaces of extrusion, which the unions took 2.6 s to
/// intersect.
///
/// Every level of the plate loses the box's shadow along `d`, a hexagon of area
/// `H = (6 |e1 . d| + 8 |e2 . d| + 12 |e3 . d|) / 18 = 362/27` (each pair of faces, of areas
/// 6, 8 and 12, shadows its area times `|n . d| / d_z`), so the volume is `3600 - 4 H`. The
/// hole's six walls are the box's silhouette edges, two each of `4 e1`, `3 e2` and `2 e3`,
/// swept by the `4/18` of `d` that crosses the plate, so the area is
/// `2280 - 2 H + (4/9) (|4 e1 x d| + |3 e2 x d| + |2 e3 x d|)`, the lengths `56 sqrt(5)/3`,
/// `10 sqrt(29)` and `68 sqrt(2)/3`.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed forms, not ops computing geometry
fn a_tilted_box_pushed_aslant_through_a_plate_cuts_a_hexagonal_hole_of_planes() {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore_ops::sweep::{sweep_placed, SweepFrame};
    all_fixes();
    let add =
        |a: [f64; 3], b: [f64; 3], s: f64| [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]];
    let e1 = [2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0];
    let e2 = [-2.0 / 3.0, 2.0 / 3.0, 1.0 / 3.0];
    // e1 x e2 = -e3
    let f3 = [-1.0 / 3.0, -2.0 / 3.0, 2.0 / 3.0];
    let centre = [-2.0, -1.0, -8.0];
    let slide = [4.0, 2.0, 18.0];
    // the rectangle about `origin`, `u` either way along `x` and `v` either way along `y`
    let rect = |origin: [f64; 3], x: [f64; 3], u: f64, y: [f64; 3], v: f64| -> Vec<Curve> {
        let at = |a: f64, b: f64| add(add(origin, x, a), y, b);
        let p = [at(-u, -v), at(u, -v), at(u, v), at(-u, v)];
        (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect()
    };
    let planes_only = |b: &Body, what: &str| {
        let native = b.kernel();
        for &f in native.face_list() {
            let plane = native
                .face(f)
                .unwrap()
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
            assert!(plane, "{what}: a face is no plane");
        }
    };
    let mut swept = extrude(
        &rect(add(centre, f3, -1.0), e1, 2.0, e2, 1.5),
        f3,
        2.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let leading = [
        rect(add(centre, e1, 2.0), e2, 1.5, f3, 1.0),
        rect(add(centre, e2, 1.5), f3, 1.0, e1, 2.0),
        rect(add(centre, f3, 1.0), e1, 2.0, e2, 1.5),
    ];
    for face in &leading {
        let start = match &face[0] {
            Curve::Line { start, .. } => *start,
            _ => unreachable!(),
        };
        let path = [Curve::Line {
            start,
            end: add(start, slide, 1.0),
        }];
        let (prism, _, _) = sweep_placed(face, &path, SweepFrame::Follow, true).unwrap();
        assert_eq!(prism.counts().unwrap(), [6, 12, 8]);
        planes_only(&prism, "a slanted prism");
        swept = boolean(swept, prism, BooleanOp::Union).unwrap().unwrap();
    }
    let plate = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 4.0]).unwrap();
    let cut = boolean(plate, swept, BooleanOp::Subtract).unwrap().unwrap();
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(cut.solid_count().unwrap(), 1);
    planes_only(&cut, "the plate with its hole");
    assert_eq!(
        cut.kernel().face_list().len(),
        12,
        "the plate's six faces and the hole's six"
    );

    let shadow = 362.0 / 27.0;
    let want_volume = 3600.0 - 4.0 * shadow;
    let walls = 56.0 * 5.0_f64.sqrt() / 3.0 + 10.0 * 29.0_f64.sqrt() + 68.0 * 2.0_f64.sqrt() / 3.0;
    let want_area = 2280.0 - 2.0 * shadow + 4.0 / 9.0 * walls;
    let (v, a) = (volume(&cut), cut.area(1e-8).unwrap());
    assert!(
        (v - want_volume).abs() <= 1e-6 * want_volume,
        "volume {v} vs {want_volume}"
    );
    assert!(
        (a - want_area).abs() <= 1e-6 * want_area,
        "area {a} vs {want_area}"
    );
}

/// #13295: a bar of L section (100 long; its step's top edge along x at y 12.527, z 19.567)
/// cut by a circle of radius 4.717 sketched on the plane at 45 degrees through that edge and
/// extruded into the bar. The sketch puts the circle's centre 7.9e-6 off the edge, so the cut
/// wall's corner on the edge, where its seam edge ends, lies that far across the wall's
/// seam: inside the vertex's 1e-5 tolerance, with no sliver beside the seam. The check
/// refused it (face test 36) for centres 1e-7 to 1e-5 off. Every offset now gives one valid
/// solid, its volume moving with the offset by no more than the wall's swept area allows.
///
/// The seam's corner on the bar's edge `d` off (the seam vertex, made one with its drop on the
/// edge and placed midway) is `d` from where the seam crosses the step face beside the edge
/// and 1.118 `d` from the midway point: for `d` from 1e-5 to 1.3e-5 the crossing lies within
/// the seam vertex's tolerance of it but farther than that from the midway point, so it is
/// one point only by the vertex's own ball, which its proto vertex holds (docs/booleans.md,
/// "One point or two"). Without it the cut was refused (`MergedVertexReaches`) at 1e-5, 1.1e-5
/// and 1.3e-5 once two points are one only within the larger of their tolerances. From 2.05e-5
/// to 2.4e-5 the step face's curve leaves the seam where the seam's end vertex is past both
/// tolerances but within their sum: it no longer runs "along" the seam to there (docs/booleans.md,
/// "Seams and poles"), and the cut, refused (not a solid) or empty before, is valid.
#[test]
fn a_cut_whose_seam_edge_ends_within_tolerance_across_the_seam_is_valid() {
    all_fixes();
    let (y0, z1, yc, z2) = (
        16.423877938511588,
        13.06859205815335,
        12.527075811882755,
        19.566787029154483,
    );
    let p = [
        [0.0, 0.0, 0.0],
        [0.0, y0, 0.0],
        [0.0, y0, z1],
        [0.0, yc, z1],
        [0.0, yc, z2],
        [0.0, 0.0, z2],
    ];
    let profile: Vec<Curve> = (0..6)
        .map(|i| Curve::Line {
            start: p[i],
            end: p[(i + 1) % 6],
        })
        .collect();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let radius = 4.716_990_566_008_734;
    let cut = |d: f64| {
        let bar = extrude(
            &profile,
            [1.0, 0.0, 0.0],
            100.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        // the circle's centre `d` off the edge, in the sketch plane (normal (0, 1, 1) / sqrt 2)
        let centre = [20.4216146277246, yc + d * s, z2 - d * s];
        let circle = [Curve::Arc {
            center: centre,
            axis: [0.0, s, s],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.0,
            end: TAU,
        }];
        let tool = extrude(
            &circle,
            [0.0, -s, -s],
            60.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        boolean(bar, tool, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("d {d}: {e:?}"))
            .unwrap()
    };
    let exact = volume(&cut(0.0));
    // (1e-6 off, the cut is no solid, before this change too: #14840)
    for d in [
        1e-9,
        1e-7,
        3e-7,
        2e-6,
        7.868_858_162e-6,
        1e-5,
        1.1e-5,
        1.3e-5,
        1.5e-5,
        2e-5,
        2.2e-5,
        2.4e-5,
        3e-5,
        1e-4,
    ] {
        let r = cut(d);
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d {d}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "d {d}");
        // the wall moves by d: the volume by at most its perimeter times its length times d
        let bound = TAU * radius * 60.0 * d + 1e-7 * exact;
        assert!(
            (volume(&r) - exact).abs() <= bound,
            "d {d}: {} vs {exact}",
            volume(&r)
        );
    }
}

/// A 120 degree sector of height 119 with its apex at the origin, its legs ending at the
/// sketch point (±74.0452, 42.75) (85.5 at 30 and 150 degrees, rounded to four decimals, so
/// each leg turns 1.636e-7 rad outward), its arc about the origin, turned `turn` degrees
/// about z.
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn sector_of_rounded_sketch(turn: f64) -> Body {
    let (x, y) = (74.0452, 42.75);
    let profile = [
        Curve::Line {
            start: [0.0; 3],
            end: [x, y, 0.0],
        },
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: det::hypot(x, y),
            start: det::atan2(y, x),
            end: det::atan2(y, -x),
        },
        Curve::Line {
            start: [-x, y, 0.0],
            end: [0.0; 3],
        },
    ];
    let b = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        119.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let (s, c) = det::sin_cos(turn.to_radians());
    b.transform(&[
        [c, -s, 0.0, 0.0],
        [s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    b
}

/// Two copies of the sector of a sketch whose leg points were rounded, turned 120 degrees
/// apart (SolidCraft, a case joined from three such sectors): the legs that should coincide
/// cross at 3.3e-7 rad along the z axis, so the sectors overlap in a sliver, and the arc of
/// one runs 2.8e-5 past the other's leg. The imprint splits that arc there; once the leg is
/// gone the split vertex is redundant and its two arc pieces are joined back. The join kept
/// the split as a knot, a span of 1.6e-7 of the arc whose control points coincide, and the
/// cap faces' trim curves made from it failed the check (`SmBSplineCurve` test 15, the
/// polar conversion test): the union was refused as not a solid. Joined into one span, the
/// arc is the operand's again and the union is one valid solid of 6 faces, 12 edges and 8
/// vertices, V = (2α - 2d)/2 · r² · 119 for the sector angle α = 120° + 2d and the overlap
/// 2d, d = 30° - atan2(42.75, 74.0452).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn sectors_of_a_rounded_sketch_turned_120_degrees_union() {
    session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
    let r = det::hypot(74.0452_f64, 42.75);
    let d = 30_f64.to_radians() - det::atan2(42.75_f64, 74.0452);
    let alpha = 2.0 * PI / 3.0 + 2.0 * d;
    let want = (2.0 * alpha - 2.0 * d) / 2.0 * r * r * 119.0;
    let u = boolean(
        sector_of_rounded_sketch(0.0),
        sector_of_rounded_sketch(120.0),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 1);
    assert_eq!(u.counts().unwrap(), [6, 12, 8]);
    let v = volume(&u);
    let off = (v - want).abs() / want;
    assert!(!(off.is_nan() || off > 1e-9), "{v}, closed form {want}");
}

/// A 120° pie slice of height 119 symmetric about +y, turned by `turn` about z: its legs run
/// from the origin at 90° ∓ (60° + `widen`) to corners `rho` away, its arc is the circle about
/// (0, `c`) through the corners (SolidCraft draws the arc through its rounded end points, so
/// its centre can miss the apex).
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn sector(widen: f64, rho: f64, c: f64, turn: f64) -> Body {
    let half = PI / 3.0 + widen;
    let p0 = [
        rho * det::cos(PI / 2.0 - half),
        rho * det::sin(PI / 2.0 - half),
    ];
    let p1 = [-p0[0], p0[1]];
    let (ct, st) = (det::cos(turn), det::sin(turn));
    let at = |p: [f64; 2]| [ct * p[0] - st * p[1], st * p[0] + ct * p[1], 0.0];
    let profile = [
        Curve::Line {
            start: [0.0; 3],
            end: at(p0),
        },
        Curve::Arc {
            center: at([0.0, c]),
            axis: [0.0, 0.0, 1.0],
            reference: at([1.0, 0.0]),
            radius: (det::powi(p0[0], 2) + det::powi(p0[1] - c, 2)).sqrt(),
            start: det::atan2(p0[1] - c, p0[0]),
            end: det::atan2(p1[1] - c, p1[0]),
        },
        Curve::Line {
            start: at(p1),
            end: [0.0; 3],
        },
    ];
    extrude(
        &profile,
        [0.0, 0.0, 1.0],
        119.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// Two pie slices side by side, the second turned by 120° + `apart` about the apex: their
/// facing walls meet at the apex edge and part linearly, `apart` · 85.5 at the arc. Within
/// the 1e-5 tolerance across the wall (`apart` <= 1e-7) the walls are one and the slices join
/// into one solid; 3.3e-7 rad (2.8e-5 at the arc) and 1e-6 rad apart they are two walls, and
/// the union is the two slices touching along the apex edge, V = 2 · r²/2 · 2π/3 · h exactly.
/// Before, the radial sector read the two walls (closer than 0.001°) as coincident and merged
/// their corner edges 2.8e-5 apart: not a closed solid. Overlapping slices (`apart` < 0) join
/// into one solid of V = r²/2 · (4π/3 + apart) · h.
#[test]
fn pie_slices_whose_walls_part_beyond_tolerance_join_along_the_apex() {
    all_fixes();
    let (r, h) = (85.5, 119.0);
    let slice = r * r / 2.0 * (2.0 * PI / 3.0) * h;
    for apart in [0.0, 1e-8, 1e-7, 3.3e-7, 1e-6, -1e-8, -1e-7, -3.3e-7, -1e-6] {
        let a = sector(0.0, r, 0.0, 0.0);
        let b = sector(0.0, r, 0.0, 2.0 * PI / 3.0 + apart);
        let u = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
        let report = u.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{apart}: {}", report.text);
        let v = volume(&u);
        // the wedge between the walls, which a join within tolerance may absorb or keep
        let wedge = r * r * h * apart.abs();
        if apart > 2e-7 {
            assert_eq!(u.solid_count().unwrap(), 2, "{apart}");
            assert_eq!(u.counts().unwrap(), [10, 17, 10], "{apart}");
            assert!(near(v, 2.0 * slice), "{apart}: {v}");
        } else {
            assert_eq!(u.solid_count().unwrap(), 1, "{apart}");
            assert_eq!(u.counts().unwrap(), [6, 12, 8], "{apart}");
            let want = 2.0 * slice + r * r / 2.0 * apart.min(0.0) * h;
            let err = (v - want).abs();
            assert!(
                !(err.is_nan() || err > wedge + 1e-7 * want),
                "{apart}: {v}, closed form {want}"
            );
        }
    }
}

/// The half roll r 48..50 about the z axis, z 0..40, on the y > 0 side, its walls extruded from
/// a profile whose arcs are framed by `frame % 4` (counter-clockwise from +x or clockwise from
/// -x, about +z or -z), then mirrored onto itself in x (`frame & 4`) and in z (`frame & 8`):
/// sixteen frames of the walls' cylinders, one solid.
fn half_roll(frame: u32) -> Body {
    let (axis, reference, start, end) = match frame % 4 {
        0 => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.0, PI),
        1 => ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], 0.0, PI),
        2 => ([0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], -PI, 0.0),
        _ => ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0], -PI, 0.0),
    };
    let arc = |radius| Curve::Arc {
        center: [0.0; 3],
        axis,
        reference,
        radius,
        start,
        end,
    };
    let profile = [
        arc(50.0),
        Curve::Line {
            start: [-50.0, 0.0, 0.0],
            end: [-48.0, 0.0, 0.0],
        },
        arc(48.0),
        Curve::Line {
            start: [48.0, 0.0, 0.0],
            end: [50.0, 0.0, 0.0],
        },
    ];
    let b = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        40.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let sx = if frame & 4 == 0 { 1.0 } else { -1.0 };
    let (sz, tz) = if frame & 8 == 0 {
        (1.0, 0.0)
    } else {
        (-1.0, 40.0)
    };
    if frame >= 4 {
        b.transform(&[
            [sx, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, sz, 0.0],
            [0.0, 0.0, tz, 1.0],
        ])
        .unwrap();
    }
    b
}

/// The area of the disc of radius `rho` centred `c` from the origin inside the circle of radius
/// `r` about the origin (the lens of two circles).
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn lens(r: f64, rho: f64, c: f64) -> f64 {
    if rho <= 0.0 || c >= r + rho {
        return 0.0;
    }
    if c <= (r - rho).abs() {
        return PI * det::powi(r.min(rho), 2);
    }
    let a1 = det::acos(((c * c + r * r - rho * rho) / (2.0 * c * r)).clamp(-1.0, 1.0));
    let a2 = det::acos(((c * c + rho * rho - r * r) / (2.0 * c * rho)).clamp(-1.0, 1.0));
    let k = ((-c + r + rho) * (c + r - rho) * (c - r + rho) * (c + r + rho))
        .max(0.0)
        .sqrt();
    r * r * a1 + rho * rho * a2 - 0.5 * k
}

/// `f` integrated over `[a, b]` by tanh-sinh quadrature at step `h` (its error falls doubly
/// exponentially in `1/h`, the endpoint singularities of `f` included).
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn tanh_sinh(f: impl Fn(f64) -> f64, a: f64, b: f64, h: f64) -> f64 {
    let (mid, half) = ((a + b) / 2.0, (b - a) / 2.0);
    let mut sum = 0.0;
    for k in 0..10_000 {
        let t = f64::from(k) * h;
        let u = PI / 2.0 * det::sinh(t);
        let (x, w) = (
            det::tanh(u),
            PI / 2.0 * det::cosh(t) / det::powi(det::cosh(u), 2),
        );
        if w < 1e-300 || 1.0 - x < 1e-17 {
            break;
        }
        sum += w * f(mid + half * x);
        if k > 0 {
            sum += w * f(mid - half * x);
        }
    }
    sum * h * half
}

/// The r 6 ball about `center`, its seam meridian turned `turn` radians about its axis from +x.
#[allow(clippy::disallowed_methods)] // the test's operand, not ops computing geometry
fn ball(center: [f64; 3], turn: f64) -> Body {
    let b = make_sphere([0.0; 3], 6.0).unwrap();
    let (s, c) = det::sin_cos(turn);
    let [x, y, z] = center;
    b.transform(&[
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, z, 1.0],
    ])
    .unwrap();
    b
}

/// The volume of the r 6 ball about (0, `c`, 20) inside the radius `radius(z)` about the z axis:
/// the integral over z of the lens areas of the ball's section (radius √(36 - (z-20)²), centred
/// `c` from the axis) within that radius, by tanh-sinh quadrature over the pieces between the
/// heights where a lens turns whole or empty (the section's radius is |radius(z) - c|, found by
/// bisection). Asserts that steps 1/32 and 1/64 agree to 1e-13 relative.
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn ball_inside(radius: impl Fn(f64) -> f64, c: f64) -> f64 {
    let section = |z: f64| (36.0 - (z - 20.0) * (z - 20.0)).max(0.0).sqrt();
    let kink = |z: f64| section(z) - (radius(z) - c).abs();
    let mut cuts = vec![14.0];
    let n = 1200;
    for i in 0..n {
        let (mut a, mut b) = (
            14.0 + 12.0 * f64::from(i) / f64::from(n),
            14.0 + 12.0 * f64::from(i + 1) / f64::from(n),
        );
        if (kink(a) > 0.0) != (kink(b) > 0.0) {
            for _ in 0..200 {
                let m = (a + b) / 2.0;
                if (kink(a) > 0.0) == (kink(m) > 0.0) {
                    a = m;
                } else {
                    b = m;
                }
            }
            cuts.push((a + b) / 2.0);
        }
    }
    cuts.push(26.0);
    let v = |h: f64| {
        cuts.windows(2)
            .map(|w| tanh_sinh(|z| lens(radius(z), section(z), c), w[0], w[1], h))
            .sum::<f64>()
    };
    let (coarse, fine) = (v(1.0 / 32.0), v(1.0 / 64.0));
    assert!(
        (coarse - fine).abs() <= 1e-13 * fine.abs().max(1.0),
        "{coarse} {fine}"
    );
    fine
}

/// `a` less `b` is one solid that checks valid at every level, of `want` mm³ within 1e-8
/// relative (`what` names the case in the failure).
fn cut_is_valid_solid(a: Body, b: Body, want: f64, what: &str) -> Option<String> {
    match boolean(a, b, BooleanOp::Subtract) {
        Ok(Some(r)) => {
            let report = r.check(CheckLevel::All).unwrap();
            let v = volume(&r);
            let off = (v - want).abs() / want;
            (!report.is_valid() || r.solid_count().unwrap() != 1 || off.is_nan() || off > 1e-8)
                .then(|| format!("{what}: {v} mm³ ({off:e} off {want}), {}", report.text))
        }
        other => Some(format!("{what}: {other:?}")),
    }
}

/// The half roll less the r 6 ball about (0, 50, 20) (SolidCraft's sheet metal, a ball cut
/// centred on a roll's face): the ball's poles (0, 50, 14) and (0, 50, 26) lie on the roll's
/// outside, and the line where the ball crosses that wall runs into each pole along the ball's
/// seam meridian, so on the ball the line's trim ends at a corner of its domain, the pole on the
/// seam. The trace's UV tangent line met the seam a little before the pole, the step was cut
/// short there though the curve does not cross the seam, and a second step 1e-4 or less went
/// on to the pole: stepped back 1 % of that, the pole's UV tangent and singular parameter were
/// below the coordinates' precision, and 12 of the 16 frames gave trims with coincident control
/// points, cusps, jumps across the seam or ends outside the face, refused as not a solid. Each
/// frame is one valid solid of V = 3920π less the ball between radii 48 and 50
/// ([`ball_inside`]). The volume the kernel measures is 2.1e-9 to 2.5e-9 relative above it at
/// every accuracy asked (the traced trims' deviation), inside the 1e-8 bound.
#[test]
fn a_ball_centred_on_a_rolls_face_with_its_poles_on_the_face_is_cut_in_every_frame() {
    all_fixes();
    let want = 3920.0 * PI - (ball_inside(|_| 50.0, 50.0) - ball_inside(|_| 48.0, 50.0));
    let failed: Vec<String> = (0..16)
        .filter_map(|frame| {
            let b = ball([0.0, 50.0, 20.0], 0.0);
            cut_is_valid_solid(half_roll(frame), b, want, &format!("frame {frame}"))
        })
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Four frames of the cut above that failed, the ball's seam turned 1e-8, 1e-10 and -1e-8 rad
/// off the meridian the line runs into the poles along: the trim's end is then that far off the
/// corner of the ball's domain, and these were refused too. Each is one valid solid of the same
/// volume as above (turning the ball about its axis moves no point of it). The coincidence
/// crossing is found as the section curve (WR-647, #21306 parts C and D): the section's
/// meridian on the ball's seam runs into its pole, where the drop's pole adjustment once
/// moved its start across the seam (u 1 to u 1.8e-9), out of the ball face's domain
/// (Test #70, frame 2); it now keeps the seam side the drop point is on.
#[test]
fn a_ball_with_its_poles_on_a_rolls_face_and_its_seam_turned_slightly_off_is_cut() {
    all_fixes();
    let want = 3920.0 * PI - (ball_inside(|_| 50.0, 50.0) - ball_inside(|_| 48.0, 50.0));
    let mut failed = Vec::new();
    for turn in [1e-8, 1e-10, -1e-8] {
        for frame in [2, 5, 8, 14] {
            let what = format!("turned {turn:e}, frame {frame}");
            let b = ball([0.0, 50.0, 20.0], turn);
            failed.extend(cut_is_valid_solid(half_roll(frame), b, want, &what));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The ball's poles on a cylinder's seam and on a face's boundary edge, its own seam on the
/// line's meridian there or square to it. A solid cylinder r 50, z 0..40, extruded from a whole
/// circle starting at +x (its seam on +x), less the ball about (50, 0, 20): its poles are on
/// that seam, V = π·50²·40 less the ball inside radius 50. The half roll (frame 0) less the
/// same ball: its poles are on the edge between the roll's outside and its end at y = 0, and
/// the ball is symmetric about that end's plane, so V = 3920π less half the ball between radii
/// 48 and 50.
#[test]
fn a_ball_with_its_poles_on_a_cylinders_seam_or_on_a_faces_edge_is_cut() {
    all_fixes();
    let inside_50 = ball_inside(|_| 50.0, 50.0);
    let between = inside_50 - ball_inside(|_| 48.0, 50.0);
    let mut failed = Vec::new();
    for turn in [0.0, PI / 2.0] {
        let circle = [Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 50.0,
            start: 0.0,
            end: TAU,
        }];
        let cylinder = extrude(
            &circle,
            [0.0, 0.0, 1.0],
            40.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        failed.extend(cut_is_valid_solid(
            cylinder,
            ball([50.0, 0.0, 20.0], turn),
            PI * 2500.0 * 40.0 - inside_50,
            &format!("cylinder's seam, turned {turn}"),
        ));
        failed.extend(cut_is_valid_solid(
            half_roll(0),
            ball([50.0, 0.0, 20.0], turn),
            3920.0 * PI - between / 2.0,
            &format!("roll's end edge, turned {turn}"),
        ));
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The ball's poles on a plane and on a cone. A box on one side of the plane y = 0 (which holds
/// the ball's seam meridian) or of x = 0 (square to it) less the ball about the origin: the
/// plane cuts the ball in a great circle through both poles, V = 20·10·20 less half the ball,
/// 2/3·π·6³. A frustum about +z, radius 60 at z = 0 to 40 at z = 40, less the ball about
/// (0, 47, 20): its top pole (0, 47, 26) is on the cone (radius 60 - 26/2 = 47 there) and the
/// line runs into it along the ball's seam meridian; V = π·40/3·(60² + 60·40 + 40²) less the
/// ball inside radius 60 - z/2.
#[test]
fn a_ball_with_its_poles_on_a_plane_or_a_cone_is_cut() {
    all_fixes();
    let half_ball = 2.0 / 3.0 * PI * 216.0;
    let mut failed = Vec::new();
    failed.extend(cut_is_valid_solid(
        make_box([-10.0, 0.0, -10.0], [20.0, 10.0, 20.0]).unwrap(),
        ball([0.0; 3], 0.0),
        4000.0 - half_ball,
        "plane y = 0",
    ));
    failed.extend(cut_is_valid_solid(
        make_box([0.0, -10.0, -10.0], [10.0, 20.0, 20.0]).unwrap(),
        ball([0.0; 3], 0.0),
        4000.0 - half_ball,
        "plane x = 0",
    ));
    let frustum = PI * 40.0 / 3.0 * (3600.0 + 2400.0 + 1600.0);
    failed.extend(cut_is_valid_solid(
        make_cone([0.0; 3], 60.0, 40.0, 40.0).unwrap(),
        ball([0.0, 47.0, 20.0], 0.0),
        frustum - ball_inside(|z| 60.0 - z / 2.0, 47.0),
        "cone",
    ));
    assert!(failed.is_empty(), "{failed:#?}");
}

/// SolidCraft's cone (#18546): a frustum revolved about +z, radius 3 at z = 0 to 0.5 at
/// z = 1000, its seam in the half plane y = 0, x > 0. A round notch, r 0.06, centred on the top
/// rim and extruded from z = 999.5 to the top, crosses the rim 9.2e-5 rad past the seam. The
/// curve where the notch's wall meets the cone crosses the seam at a slant of about 2e-4 rad,
/// so the two lie within tolerance of each other along a short piece of the seam: two proto
/// edges overlapping there, running opposite ways. The boolean combined them and then
/// removed the second at proto vertices that no longer listed it, refused as "the proto edge
/// is not listed". It is one valid solid of 5 faces (side, base, top, notch wall, notch
/// floor), 10 edges and 7 vertices: the base circle, the seam below the overlap, the overlap
/// shared by the seam and the wall's curve, the wall's curve before and after it, the floor's
/// arcs on the cone and on the wall, the wall's curve on the cone's far side, the rim and the
/// top's arc on the wall; a vertex at the seam's foot, at each end of the overlap, and where
/// the floor and the top each meet the cone on either side. V = the frustum less the notch,
/// the notch the integral over z of the area the r 0.06 disc shares with the cone's circle
/// there (two circles' lens, in closed form), by Simpson's rule.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_round_notch_overlapping_a_cones_seam_backwards_is_cut() {
    all_fixes();
    let (r_base, r_top, height, r, depth) = (3.0, 0.5, 1000.0_f64, 0.06, 0.5);
    let section = [
        [0.0, 0.0, 0.0],
        [r_base, 0.0, 0.0],
        [r_top, 0.0, height],
        [0.0, 0.0, height],
    ];
    let profile: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: section[i],
            end: section[(i + 1) % 4],
        })
        .collect();
    let cone = || revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    let notch = |c: [f64; 2]| {
        let circle = [Curve::Arc {
            center: [c[0], c[1], height - depth],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        }];
        extrude(
            &circle,
            [0.0, 0.0, 1.0],
            depth,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let c: [f64; 2] = [0.496_405_514_95, 0.059_846_175_546_1];
    let removed = notch_in_the_seam_cones_rim(c);
    let frustum = PI * height / 3.0 * (r_base * r_base + r_base * r_top + r_top * r_top);
    let cut = boolean(cone(), notch(c), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    one_valid_solid_of_volume(&cut, [5, 10, 7], frustum - removed, 1e-9);
}

/// What a round notch, r 0.06 about `c` and from z = 999.5 to the top, takes from the frustum
/// of radius 3 at z = 0 to 0.5 at z = 1000 about +z: the integral over z of the area the disc
/// shares with the frustum's circle there (two circles' lens, in closed form), by Simpson's
/// rule.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn notch_in_the_seam_cones_rim(c: [f64; 2]) -> f64 {
    let (r_base, r_top, height, r, depth) = (3.0, 0.5, 1000.0_f64, 0.06, 0.5);
    let d = det::hypot(c[0], c[1]);
    // the area the disc of radius `r` about `c` shares with the disc of radius `big` about the
    // axis, `big` - r < d < `big` + r
    let lens = |big: f64| {
        let a = big * big * det::acos((d * d + big * big - r * r) / (2.0 * d * big));
        let b = r * r * det::acos((d * d + r * r - big * big) / (2.0 * d * r));
        let k = (-d + big + r) * (d + big - r) * (d - big + r) * (d + big + r);
        a + b - 0.5 * k.sqrt()
    };
    let radius_at = |z: f64| r_top + (r_base - r_top) * (height - z) / height;
    let n = 2000;
    let h = depth / f64::from(n);
    (0..=n)
        .map(|i| {
            let w = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            w * lens(radius_at(height - depth + f64::from(i) * h))
        })
        .sum::<f64>()
        * h
        / 3.0
}

/// SolidCraft's cone and notch of #22813, as its `solid.cone` and `solid.cylinder` build them
/// (the operands its boolean was handed, `data/issue_22813_*.smb`): the frustum of
/// [`a_round_notch_overlapping_a_cones_seam_backwards_is_cut`], revolved so that its side is
/// parametrised from the top rim down and clockwise, and the r 0.06 notch whose circle reaches
/// d = 1e-5 past the seam (centre at the angle (0.06 + d) / 0.5 on the rim), then turned
/// 1e-5 rad about +z (d = 5e-6). The wall's curve crosses the seam at a slant of about 2e-4
/// rad and comes out of the surface intersection in two pieces, one each side of the seam,
/// that overlap along it within tolerance. The top one was cut at its crossing, and its rest
/// ran on along the seam to its end, back along the floor's piece from the proto vertex at the
/// crossing, which the floor's piece ends at once the two pieces' overlap above it is
/// combined. Proto edges that meet at a proto vertex were never looked at for an overlap, so
/// the floor's piece kept its own run beside the seam's, the wall's loop stayed open between
/// the crossing and where the floor's piece meets the seam, the side face and the notch's
/// piece of it were one, and the cut came out empty. Each is one valid solid of the five
/// faces, ten edges and seven vertices of that test, V = the frustum less
/// [`notch_in_the_seam_cones_rim`].
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_round_notch_a_tolerance_over_a_revolved_cones_seam_is_cut() {
    all_fixes();
    let read = |smb: &[u8]| Body::from_smb(smb.to_vec(), false).unwrap();
    let cone = include_bytes!("data/issue_22813_cone.smb");
    let frustum = PI * 1000.0 / 3.0 * (9.0 + 1.5 + 0.25);
    let c = [0.496_405_514_949_725_07, 0.059_846_175_546_130_59];
    for turn in [0.0, 1e-5_f64] {
        let notch = read(include_bytes!("data/issue_22813_notch.smb"));
        let (s, co) = det::sin_cos(turn);
        notch
            .transform(&[
                [co, s, 0.0, 0.0],
                [-s, co, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
        let at = [c[0] * co - c[1] * s, c[0] * s + c[1] * co];
        let cut = boolean(read(cone), notch, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        one_valid_solid_of_volume(
            &cut,
            [5, 10, 7],
            frustum - notch_in_the_seam_cones_rim(at),
            1e-9,
        );
    }
}

/// SolidCraft's cone of #22814, as `solid.cone` and `solid.fillet` build it (the operands its
/// boolean was handed, `data/issue_22814_*.smb`): the frustum of
/// [`a_round_notch_a_tolerance_over_a_revolved_cones_seam_is_cut`], its top rim rounded r 0.05,
/// less the r 0.06 notch from z = 999.5 to the top, centred on the r 0.5 circle at the angle
/// (0.06 + d) / 0.5 from the seam (the half plane y = 0, x > 0), for d = 2e-5 (the issue's
/// script), turned about +z to d = 1e-5, 0 and -1e-5. The notch's wall dips across the round's
/// seam by up to 1.5e-4 between where it meets the seam at the round's foot and higher up the
/// round. The cut once kept the stretch of that curve within tolerance of the seam on the seam,
/// as an edge of its own ending at a vertex on the seam where the curve leaves it, 3.5e-5 away.
/// The step after the merge's cleanup that moves a vertex onto the corner its faces define moved
/// that vertex 3.5e-5 off the seam, onto the wall's corner with the round, and the round's seam
/// test refused the result (test 36, "Face Near missing Seam"). The cut is one edge along the
/// notch's wall from the round's foot to where the wall meets the seam's plane again on the
/// round, both ends worked by hand. Each turn is one valid solid of 7 faces, 15 edges and 10
/// vertices (14 edges and 9 vertices at d = -1e-5, where the notch's foot on the cone is on the
/// seam).
/// V = the rounded frustum less the notch: the frustum up to where the round meets the cone and
/// the round's torus above it, by Pappus in closed form, less the integral over z of the area
/// the notch's disc shares with the profile's circle there (two circles' lens, in closed form),
/// by Simpson's rule (over z on the cone and over the round's angle on the torus, where z would
/// have a square-root end). Turning the notch about the axis leaves V as it is.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_round_notch_beside_a_rounded_cone_rims_seam_is_cut() {
    all_fixes();
    let read = |smb: &[u8]| Body::from_smb(smb.to_vec(), false).unwrap();
    let (r_base, r_top, height, round, r) = (3.0, 0.5, 1000.0_f64, 0.05, 0.06);
    // the cone's slope, the round's centre circle (radius `rc` at height `zc`) and where it
    // meets the cone (height `zt`): the centre lies `round` from the top and from the cone
    let slope = (r_base - r_top) / height;
    let norm = det::hypot(1.0, slope);
    let zc = height - round;
    let rc = r_top + slope * round - round * norm;
    let zt = zc + round * slope / norm;
    let cone_at = |z: f64| r_top + slope * (height - z);
    let (a, b) = (r_base, cone_at(zt));
    let frustum = PI * zt / 3.0 * (a * a + a * b + b * b);
    // the integral over t = z - zc of π (rc + sqrt(round² - t²))²
    let torus = |t: f64| {
        let root = (round * round - t * t).max(0.0).sqrt();
        (rc * rc + round * round) * t - t * t * t / 3.0
            + rc * (t * root + round * round * det::asin(t / round))
    };
    let rounded = frustum + PI * (torus(round) - torus(zt - zc));
    let c = [0.496_401_923_285_664_5, 0.059_875_959_769_286_58];
    let d = det::hypot(c[0], c[1]);
    let lens = |big: f64| {
        let a = big * big * det::acos((d * d + big * big - r * r) / (2.0 * d * big));
        let b = r * r * det::acos((d * d + r * r - big * big) / (2.0 * d * r));
        let k = (-d + big + r) * (d + big - r) * (d - big + r) * (d + big + r);
        a + b - 0.5 * k.sqrt()
    };
    let simpson = |f: &dyn Fn(f64) -> f64, lo: f64, hi: f64| {
        let n = 2000;
        let h = (hi - lo) / f64::from(n);
        (0..=n)
            .map(|i| {
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * f(lo + f64::from(i) * h)
            })
            .sum::<f64>()
            * h
            / 3.0
    };
    let on_cone = simpson(&|z| lens(cone_at(z)), height - 0.5, zt);
    let on_round = simpson(
        &|th| lens(rc + round * det::cos(th)) * round * det::cos(th),
        det::asin((zt - zc) / round),
        PI / 2.0,
    );
    let want = rounded - on_cone - on_round;
    let cone = include_bytes!("data/issue_22814_rounded_cone.smb");
    for (d, counts) in [
        (2e-5, [7, 15, 10]),
        (1e-5, [7, 15, 10]),
        (0.0, [7, 15, 10]),
        (-1e-5_f64, [7, 14, 9]),
    ] {
        let notch = read(include_bytes!("data/issue_22814_notch.smb"));
        // the turn about +z that takes the notch's centre from d = 2e-5 to d (`p' = p·A`)
        let (s, co) = det::sin_cos((d - 2e-5) / r_top);
        notch
            .transform(&[
                [co, s, 0.0, 0.0],
                [-s, co, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
        let cut = boolean(read(cone), notch, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        one_valid_solid_of_volume(&cut, counts, want, 1e-9);
        // the notch's wall (centre `at`, radius r) meets the seam's plane on the round at `x`,
        // where the round's torus is at height `top[2]`; the cut runs there from the round's foot
        let at = [c[0] * co - c[1] * s, c[0] * s + c[1] * co];
        let x = at[0] - (r * r - at[1] * at[1]).sqrt();
        let foot = [cone_at(zt), 0.0, zt];
        let top = [x, 0.0, zc + (round * round - (x - rc) * (x - rc)).sqrt()];
        let (record, order) = cut.to_record().unwrap();
        let fractions: Vec<f64> = (0..=8).map(|i| f64::from(i) / 8.0).collect();
        let samples = cut.edge_samples(&order, &fractions).unwrap();
        let apart = |p: [f64; 3], q: [f64; 3]| {
            ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
        };
        let cuts = record
            .edges
            .iter()
            .zip(&samples)
            .filter(|(edge, points)| {
                let on_wall = points
                    .iter()
                    .all(|p| (det::hypot(p[0] - at[0], p[1] - at[1]) - r).abs() <= edge.tolerance);
                let tol = |end: usize| record.vertices[edge.vertices[end] as usize].tolerance;
                let ends = [points[0], points[points.len() - 1]];
                let joins = |a, b| apart(ends[0], a) <= tol(0) && apart(ends[1], b) <= tol(1);
                on_wall && (joins(foot, top) || joins(top, foot))
            })
            .count();
        assert_eq!(
            cuts, 1,
            "d {d}: edges on the notch's wall from the round's foot to its seam"
        );
    }
}

/// The half roll less the r 6 ball about (0, 50 + δ, 20), its poles δ off the roll's outside:
/// 1e-6 inside it and 1e-6 outside, within the tolerance the trace refines with, in the four
/// frames of the walls' cylinders that failed above. The line where the ball crosses the wall
/// passes the poles δ from them, and the trace takes each pole as a point of it (within that
/// tolerance) and ends two curves there. `StepBackFromSingularity` took the pole point's
/// singular parameter 1 % of the last span back from the pole, where the curve's direction
/// seen from the pole is set by the pole's offset (an angle of about δ over the distance), not
/// by the curve: every span into the pole failed the span test by about 100 δ, the steps
/// shrank to the tolerance, and the pole points got singular parameters a quarter turn off
/// (0.73 for 0.5) and UV tangents of 3e5, refused as not a solid. Each frame is one valid
/// solid of V = 3920π less the ball between radii 48 and 50 at that distance ([`ball_inside`]).
#[test]
fn a_ball_with_its_poles_within_tolerance_of_a_rolls_face_is_cut() {
    all_fixes();
    let mut failed = Vec::new();
    for delta in [-1e-6, 1e-6] {
        let d = 50.0 + delta;
        let want = 3920.0 * PI - (ball_inside(|_| 50.0, d) - ball_inside(|_| 48.0, d));
        for frame in [2, 5, 8, 14] {
            let what = format!("δ {delta:e}, frame {frame}");
            failed.extend(cut_is_valid_solid(
                half_roll(frame),
                ball([0.0, d, 20.0], 0.0),
                want,
                &what,
            ));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The half roll less the r 6 ball about (0, 50 - 1e-6, 20), its poles 1e-6 inside the roll's
/// outside (within the tolerance the trace refines with), its seam turned 0.01, 0.02 and 0.03
/// rad off the meridian the line runs into the poles along (#16637). The line passes each pole
/// 1e-6 away and crosses the seam δ/sin(turn) from it, 1e-4 to 3.3e-5: farther than the summed
/// tolerances (2e-5), within upstream's combine radius (1e-4). The crossing's vertex
/// definition was combined into the pole's and deleted, the proto vertex stayed at the average
/// of the two, and the curve that started at the crossing was continued past its start to that
/// average, out of the ball's UV domain (`SmBrep` test 70); every frame was refused as not a
/// solid. The merged vertex is now the pole, its tolerance the certified distance to the
/// crossing it absorbed, and that curve's end is moved onto the pole inside the domain. Each
/// frame is one valid solid of V = 3920π less the ball between radii 48 and 50 at that
/// distance ([`ball_inside`]), with the face, edge and vertex counts of the same frame with
/// the seam turned 0.1 (the crossing within the summed tolerances of the pole, one vertex
/// there before and after #16637): no vertex or sliver edge is left at the crossing.
#[test]
fn a_ball_with_its_poles_within_tolerance_and_its_seam_turned_off_the_line_is_cut() {
    all_fixes();
    let d = 50.0 - 1e-6;
    let want = 3920.0 * PI - (ball_inside(|_| 50.0, d) - ball_inside(|_| 48.0, d));
    let counts = |frame, turn: f64| {
        boolean(
            half_roll(frame),
            ball([0.0, d, 20.0], turn),
            BooleanOp::Subtract,
        )
        .ok()
        .flatten()
        .and_then(|r| r.counts().ok())
    };
    let mut failed = Vec::new();
    for frame in [2, 5, 8, 14] {
        let control = counts(frame, 0.1);
        for turn in [0.01, 0.02, 0.03] {
            let what = format!("turned {turn}, frame {frame}");
            failed.extend(cut_is_valid_solid(
                half_roll(frame),
                ball([0.0, d, 20.0], turn),
                want,
                &what,
            ));
            let got = counts(frame, turn);
            if got.is_none() || got != control {
                failed.push(format!("{what}: counts {got:?}, turned 0.1 {control:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The volume the r `big` ball about (0, ±`r`, `z`) shares with the r `r` post about the z axis
/// from z = 0 to `h`: the lens areas of the ball's section and the post's circle, whose centres
/// are `r` apart, integrated over z by tanh-sinh quadrature between the heights where the ball
/// begins and ends (its poles) and where its section's radius is the post's diameter.
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn ball_on_wall_inside(r: f64, h: f64, big: f64, z: f64) -> f64 {
    let wide = (big * big - 4.0 * r * r).max(0.0).sqrt();
    let cuts = [z - big, z - wide, z + wide, z + big].map(|c| c.clamp(0.0, h));
    cuts.windows(2)
        .filter(|w| w[1] > w[0])
        .map(|w| {
            let section = |at: f64| (big * big - (at - z) * (at - z)).max(0.0).sqrt();
            tanh_sinh(|at| lens(r, section(at), r), w[0], w[1], 1.0 / 64.0)
        })
        .sum()
}

/// The cases of the r `r` post of height `h` about the z axis, extruded from a whole circle that
/// starts 0.6131 rad past +x (as SolidCraft makes a cylinder), with the r `big` ball about
/// (0, `y`, `big` + 1), for each of `ops` (with `true`, the ball first), that do not give a
/// valid solid of their volume within 1e-9 relative, or, where `counts` are given, not of that
/// many faces, edges and vertices.
fn ball_on_wall_failures(
    r: f64,
    h: f64,
    big: f64,
    y: f64,
    ops: &[(BooleanOp, bool)],
    counts: Option<[usize; 3]>,
) -> Vec<String> {
    let z = big + 1.0;
    let post = || {
        let circle = [Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.6131,
            end: 0.6131 + TAU,
        }];
        let up = [0.0, 0.0, 1.0];
        extrude(&circle, up, h, 0.0, DraftCorner::Curvature, true).unwrap()
    };
    let shared = ball_on_wall_inside(r, h, big, z);
    let (post_volume, ball_volume) = (PI * r * r * h, 4.0 / 3.0 * PI * big * big * big);
    ops.iter()
        .filter_map(|&(op, ball_first)| {
            let ball = make_sphere([0.0, y, z], big).unwrap();
            let (a, b) = if ball_first {
                (ball, post())
            } else {
                (post(), ball)
            };
            let want = match op {
                BooleanOp::Union => post_volume + ball_volume - shared,
                BooleanOp::Intersect => shared,
                BooleanOp::Subtract if ball_first => ball_volume - shared,
                BooleanOp::Subtract => post_volume - shared,
            };
            let what = format!("post r {r} h {h}, ball r {big} at y {y}, {op:?} {ball_first}");
            match boolean(a, b, op) {
                Ok(Some(body)) => {
                    let report = body.check(CheckLevel::All).unwrap();
                    let v = body.volume(1e-11).unwrap();
                    let off = (v - want).abs() / want;
                    let got = body.counts().unwrap();
                    let other = counts.is_some_and(|counts| counts != got);
                    (!report.is_valid() || off.is_nan() || off > 1e-9 || other).then(|| {
                        format!(
                            "{what}: {v} mm³ ({off:e} off {want}), {got:?} of {counts:?}, {}",
                            report.text
                        )
                    })
                }
                other => Some(format!("{what}: {other:?}")),
            }
        })
        .collect()
}

/// #31802: a ball joined to a round post whose wall runs through the ball's lower pole, square
/// to the line between their axes, so along the ball's seam there. The last few thousandths of
/// a millimetre of the curve where they meet lie within tolerance of the seam, and the ball's
/// edge there is a piece of the seam. The joined edge keeps the curve on the post, up to 1e-5
/// mm beside the seam and across it from the ball's outside, so its trim on the ball went to
/// the far end of the period: refused ("Edge endpoints within face domain") at eleven of
/// these sizes, while the others met the pole in one piece.
#[test]
fn a_ball_whose_pole_lies_on_a_posts_wall_joins_it_at_every_size() {
    all_fixes();
    let join = [(BooleanOp::Union, false)];
    let mut failed = Vec::new();
    // the post's floor and wall and the ball, and the post's top where the ball leaves some of it
    // bare (the r 1.5 post's wall, touched by the r 3 ball on its far side, is in two faces); the
    // edges and vertices go by where the ball's own seam lies
    for (big, r, counts) in [
        (3.0, 1.0, [3, 5, 4]),
        (3.0, 1.5, [5, 10, 7]),
        (3.0, 2.0, [4, 9, 7]),
        (3.0, 2.5, [4, 8, 6]),
        (4.0, 1.0, [3, 5, 4]),
        (4.0, 1.5, [3, 5, 4]),
        (4.0, 2.0, [3, 6, 5]),
        (4.0, 2.5, [4, 9, 7]),
        (4.0, 3.0, [4, 9, 7]),
        (5.0, 1.0, [3, 6, 5]),
        (5.0, 1.5, [3, 6, 5]),
        (5.0, 2.0, [3, 6, 5]),
        (5.0, 2.5, [4, 8, 6]),
        (5.0, 3.0, [4, 8, 6]),
        (6.0, 1.0, [3, 6, 5]),
        (6.0, 1.5, [3, 5, 4]),
        (6.0, 2.0, [3, 6, 5]),
        (6.0, 2.5, [3, 5, 4]),
        (6.0, 3.0, [4, 9, 7]),
        (8.0, 1.0, [3, 5, 4]),
        (8.0, 1.5, [3, 6, 5]),
        (8.0, 2.0, [3, 6, 5]),
        (8.0, 2.5, [3, 5, 4]),
        (8.0, 3.0, [3, 5, 4]),
    ] {
        failed.extend(ball_on_wall_failures(r, 5.0, big, r, &join, Some(counts)));
    }
    assert!(failed.is_empty(), "{} failed: {failed:#?}", failed.len());
}

/// #32499: the ball of #31802 on the post's -y side. From the pole the wall leaves the ball's
/// seam by x²/2r at x along it, and the end of the piece the two share lies at x²/2r = 1.33e-5
/// mm (post r 2, x = 0.0073), 1.34e-5 (r 2.5, x = 0.0082) and 1.009e-5 (r 1.5, x = 0.0055):
/// past the joined edge's 1e-5, within the 2e-5 of both edges by which they were made one. The
/// edge's trim on the ball stayed at the far end of the period (a gap in U of 0.9997 in the
/// loop) though the volume was right. The reference integrates the circular section overlap
/// independently of the boolean; the rounded volumes are from the report.
#[test]
fn a_ball_on_the_minus_y_wall_joins_at_the_four_remaining_sizes() {
    all_fixes();
    let mut failed = Vec::new();
    for (r, h, big, rounded) in [
        (2.0, 5.0, 3.0, 146.9853),
        (2.5, 5.0, 5.0, 566.0309),
        (1.5, 5.0, 6.0, 913.9107),
        (1.5, 12.0, 6.0, 913.9107),
    ] {
        let want = PI * r * r * h + 4.0 / 3.0 * PI * big * big * big
            - ball_on_wall_inside(r, h, big, big + 1.0);
        assert!(
            (want - rounded).abs() < 0.00005,
            "post r {r} h {h}, ball r {big}: integral {want}, report {rounded}"
        );
        // both orders on this side, and the other side; every size is reported
        failed.extend(ball_on_wall_failures(
            r,
            h,
            big,
            -r,
            &[(BooleanOp::Union, false), (BooleanOp::Union, true)],
            None,
        ));
        failed.extend(ball_on_wall_failures(
            r,
            h,
            big,
            r,
            &[(BooleanOp::Union, false)],
            None,
        ));
    }
    assert!(failed.is_empty(), "{} failed: {failed:#?}", failed.len());
}

/// The post and ball of #31802 on either side of the post, the wall running through one pole or
/// (the taller post) through both: joined, cut and intersected, each either way round.
#[test]
fn a_ball_with_one_or_both_poles_on_a_posts_wall_is_joined_cut_and_intersected() {
    all_fixes();
    let ops = [
        (BooleanOp::Union, false),
        (BooleanOp::Union, true),
        (BooleanOp::Subtract, false),
        (BooleanOp::Subtract, true),
        (BooleanOp::Intersect, false),
        (BooleanOp::Intersect, true),
    ];
    let mut failed = Vec::new();
    for (r, big) in [(2.0, 5.0), (2.5, 4.0), (1.5, 8.0)] {
        for h in [big, 2.0 * big + 2.0] {
            for y in [r, -r] {
                failed.extend(ball_on_wall_failures(r, h, big, y, &ops, None));
            }
        }
    }
    assert!(failed.is_empty(), "{} failed: {failed:#?}", failed.len());
}

/// The controls of the cut above, valid before and after #16637: the seam turned ±1e-3 rad
/// (the crossing 1e-3 from the pole, beyond the combine radius) and ±0.1 rad (1e-5, within
/// the summed tolerances) with the poles 1e-6 inside the roll's outside, and every turn of the
/// test above and these with the poles 1e-6 outside it. Each frame is one valid solid of the
/// closed-form volume.
#[test]
fn a_ball_with_its_poles_within_tolerance_and_its_seam_turned_is_cut_in_the_controls() {
    all_fixes();
    let mut failed = Vec::new();
    for (delta, turns) in [
        (-1e-6, &[-1e-3, 1e-3, -0.1, 0.1][..]),
        (1e-6, &[0.01, 0.02, 0.03, -1e-3, 1e-3, -0.1, 0.1][..]),
    ] {
        let d = 50.0 + delta;
        let want = 3920.0 * PI - (ball_inside(|_| 50.0, d) - ball_inside(|_| 48.0, d));
        for &turn in turns {
            for frame in [2, 5, 8, 14] {
                let what = format!("δ {delta:e}, turned {turn}, frame {frame}");
                failed.extend(cut_is_valid_solid(
                    half_roll(frame),
                    ball([0.0, d, 20.0], turn),
                    want,
                    &what,
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The same cut with the poles 1e-4 inside and outside the roll's outside, past the
/// tolerance: each of the four frames is one valid solid of the closed-form volume, as it
/// was before the trace placed its points at poles.
#[test]
fn a_ball_with_its_poles_past_tolerance_of_a_rolls_face_is_cut() {
    all_fixes();
    let mut failed = Vec::new();
    for delta in [-1e-4, 1e-4] {
        let d = 50.0 + delta;
        let want = 3920.0 * PI - (ball_inside(|_| 50.0, d) - ball_inside(|_| 48.0, d));
        for frame in [2, 5, 8, 14] {
            let what = format!("δ {delta:e}, frame {frame}");
            failed.extend(cut_is_valid_solid(
                half_roll(frame),
                ball([0.0, d, 20.0], 0.0),
                want,
                &what,
            ));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A box read from its record and mirrored across x = 0 into one of two openings cut into the
/// side of a loft through two closed cubic splines, 0.2 mm clear of the loft on every side
/// (#15862). The mirror keeps each of the box's straight edges a line: before, each became the
/// degree 1 B-spline of the whole line, its control points some 1.8e7 mm out, and the loft
/// minus the box was nothing, the loft and the box intersected in the whole loft, and their union
/// was refused (1001). The loft is SolidCraft's, as its record (`data/`).
#[test]
fn a_box_mirrored_into_an_opening_of_a_spline_loft_stays_clear_of_it() {
    all_fixes();
    let record: Record = serde_json::from_str(include_str!(
        "data/issue_15862_spline_loft_with_openings.record.json"
    ))
    .unwrap();
    let loft = || Body::from_record(&record, true).unwrap().0;
    let lofted = volume(&loft());
    // the box as SolidCraft makes it: its rectangle extruded, read back from its record
    let mirrored = || {
        let corners = [[-24.8, 12.0], [-10.2, 12.0], [-10.2, 25.0], [-24.8, 25.0]];
        let rectangle: Vec<Curve> = (0..4)
            .map(|i| {
                let ([x0, y0], [x1, y1]) = (corners[i], corners[(i + 1) % 4]);
                Curve::Line {
                    start: [x0, y0, 16.2],
                    end: [x1, y1, 16.2],
                }
            })
            .collect();
        let made = extrude(
            &rectangle,
            [0.0, 0.0, 1.0],
            7.6,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let b = Body::from_record(&made.to_record().unwrap().0, true)
            .unwrap()
            .0;
        b.transform(&[
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        b
    };
    let boxed = 14.6 * 13.0 * 7.6;
    let cut = boolean(loft(), mirrored(), BooleanOp::Subtract).unwrap();
    assert!(cut.is_some(), "the loft minus the box is nothing");
    let cut = cut.unwrap();
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(cut.solid_count().unwrap(), 1);
    assert_eq!(cut.counts().unwrap(), [13, 27, 18]);
    assert!(
        near(volume(&cut), lofted),
        "{}, the loft {lofted}",
        volume(&cut)
    );

    for (a, b) in [(loft(), mirrored()), (mirrored(), loft())] {
        let common = boolean(a, b, BooleanOp::Intersect).unwrap();
        assert!(
            common.is_none(),
            "the loft and the box share {:?} mm3",
            common.map(|c| volume(&c))
        );
    }

    let u = boolean(loft(), mirrored(), BooleanOp::Union);
    assert!(
        matches!(u, Ok(Some(_))),
        "{:?}",
        u.as_ref().map(Option::is_some)
    );
    let u = u.unwrap().unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 2);
    assert_eq!(u.counts().unwrap(), [19, 39, 26]);
    assert!(
        near(volume(&u), lofted + boxed),
        "{}, the loft and the box {}",
        volume(&u),
        lofted + boxed
    );

    let (mirrored_record, _) = mirrored().to_record().unwrap();
    for e in &mirrored_record.edges {
        assert!(
            matches!(e.curve, solidcore_record::brep::Curve::Line { .. }),
            "{:?}",
            e.curve
        );
    }
    assert!(near(volume(&mirrored()), boxed), "{}", volume(&mirrored()));
}

/// Sets the calling thread's fixes: none, or every one (SolidCraft's set).
fn with_fixes(all: bool) {
    if all {
        all_fixes();
    } else {
        session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
    }
}

/// `body` as SolidCraft hands it to the next feature: through its record.
fn round_tripped(body: &Body) -> Body {
    let (record, _) = body.to_record().unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// solidcraft#12785 (solidcore #13650): a block with a hexagonal pocket through it and a
/// round hole drilled from an end face along the pocket's axis plane, ending exactly at a
/// corner of the pocket, so the hole's bottom meets the two pocket walls along a segment of
/// the corner edge (a solid touching itself along a line). The cut leaves that segment as one
/// edge of four faces; a record round trip (`to_record`, `from_record`: SolidCraft's body
/// between features) writes it as two edges of two faces each, and filling the pocket with
/// the same hexagon as a join failed there (`topology_intersector::p1::relate`, status 1001,
/// or a result that is not a closed solid). Without the hole, or without the round trip, the
/// same join works. Carried from bherbruck's
/// `boolean_join_fills_pocket_with_hole_at_its_corner.rs`.
#[allow(clippy::expect_used, clippy::panic)] // test helpers
mod pocket_with_hole_at_its_corner {
    use std::f64::consts::TAU;

    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use solidcore_ops::{Body, CheckLevel};

    use super::{round_tripped, with_fixes};

    /// The hexagon's circumradius.
    const R: f64 = 6.3685;
    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
        Curve::Line { start, end }
    }

    /// The regular hexagon of circumradius `R` about the origin with a corner on +X, at z = 0
    /// (the reporter's sketch: the corner at (R, 0), the next at (R/2, R sqrt(3)/2)).
    fn hexagon() -> Vec<Curve> {
        const H: f64 = 5.515_282_784_001_197;
        let corners = [
            [R, 0.0, 0.0],
            [R / 2.0, H, 0.0],
            [-R / 2.0, H, 0.0],
            [-R, 0.0, 0.0],
            [-R / 2.0, -H, 0.0],
            [R / 2.0, -H, 0.0],
        ];
        (0..6)
            .map(|i| line(corners[i], corners[(i + 1) % 6]))
            .collect()
    }

    /// The block 100.29 x 32 x 10.
    fn block() -> Body {
        extrude(
            &[
                line([-50.145, -16.0, 0.0], [50.145, -16.0, 0.0]),
                line([50.145, -16.0, 0.0], [50.145, 16.0, 0.0]),
                line([50.145, 16.0, 0.0], [-50.145, 16.0, 0.0]),
                line([-50.145, 16.0, 0.0], [-50.145, -16.0, 0.0]),
            ],
            Z,
            10.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    }

    /// The hexagon extruded through the block's height: the pocket's cutter and the join's
    /// tool.
    fn tool() -> Body {
        extrude(&hexagon(), Z, 10.0, 0.0, DraftCorner::Curvature, true).unwrap()
    }

    /// The block with the pocket through it and the hole: 2.5 mm across, along -X from the
    /// end face x = 50.145, 43.7765 deep, so it ends at the pocket's corner (R, 0).
    fn target() -> Body {
        let pocketed = boolean(block(), tool(), BooleanOp::Subtract)
            .unwrap()
            .expect("the pocketed block");
        let hole = extrude(
            &[Curve::Arc {
                center: [50.145, 0.0, 5.0],
                axis: [-1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius: 1.25,
                start: 0.0,
                end: TAU,
            }],
            [-1.0, 0.0, 0.0],
            50.145 - R,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        boolean(pocketed, hole, BooleanOp::Subtract)
            .unwrap()
            .expect("the drilled block")
    }

    /// Joins `target` and the hexagon, checks the result and compares its volume with the
    /// sum.
    fn join_fills(target: Body, what: &str) {
        let want = target.volume(1e-9).unwrap() + tool().volume(1e-9).unwrap();
        let b = match boolean(target, tool(), BooleanOp::Union) {
            Ok(Some(b)) => b,
            Ok(None) => panic!("{what}: no body"),
            Err(e) => panic!("{what}: {e}"),
        };
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what}:\n{}", report.text);
        let got = b.volume(1e-9).unwrap();
        assert!(
            (got - want).abs() <= 1e-6 * want,
            "{what}: volume {got} vs {want}"
        );
    }

    /// The cut's own body: the corner segment is one edge of four faces, and the join works.
    #[test]
    fn filling_a_pocket_whose_corner_a_hole_reaches_joins() {
        let target = target();
        assert_eq!(target.counts().unwrap(), [15, 37, 24]);
        join_fills(target, "the cut's body");
    }

    /// The same body after its record round trip: the corner segment is two coincident edges
    /// of two faces each, and the join works as well, with no fixes and with every fix.
    #[test]
    fn filling_a_pocket_whose_corner_a_hole_reaches_joins_after_a_record_round_trip() {
        for all in [false, true] {
            with_fixes(all);
            let target = round_tripped(&target());
            assert_eq!(target.counts().unwrap(), [15, 38, 24]);
            assert!(target.check(CheckLevel::All).unwrap().is_valid());
            join_fills(target, &format!("the round-tripped body, all fixes {all}"));
        }
    }

    /// The control: without the hole the same join works, round trip or not.
    #[test]
    fn filling_a_pocket_without_the_hole_joins() {
        let pocketed = boolean(block(), tool(), BooleanOp::Subtract)
            .unwrap()
            .expect("the pocketed block");
        join_fills(round_tripped(&pocketed), "the pocketed block");
    }
}

/// Two unit boxes touching along the edge x = y = 1 in one body (two solids), after a record
/// round trip (`split_shared` writes the edge once per solid, so the operand carries it as two
/// coincident edges, which the boolean glues back into the one edge the kernel's union shares).
/// Booleans on it give the exact volumes, whether the tool reaches the shared edge or not,
/// with no fixes and with every fix: subtract `[0.5, 1.5]^2 x [0, 0.5]` (an eighth of a unit
/// from each box, across the edge) leaves 1.75; intersect `[0.5, 1.5]^2 x [0, 1]` keeps 0.5;
/// union with a far unit box gives 3.
#[test]
fn two_solids_touching_along_an_edge_survive_a_round_trip_and_booleans() {
    for all in [false, true] {
        with_fixes(all);
        let touching = || {
            let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
            let b = make_box([1.0, 1.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
            round_tripped(&boolean(a, b, BooleanOp::Union).unwrap().unwrap())
        };
        let cases = [
            (
                BooleanOp::Subtract,
                make_box([0.5, 0.5, 0.0], [1.0, 1.0, 0.5]).unwrap(),
                1.75,
            ),
            (
                BooleanOp::Intersect,
                make_box([0.5, 0.5, 0.0], [1.0, 1.0, 1.0]).unwrap(),
                0.5,
            ),
            (
                BooleanOp::Union,
                make_box([5.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap(),
                3.0,
            ),
        ];
        for (op, tool, want) in cases {
            let r = boolean(touching(), tool, op).unwrap().unwrap();
            let report = r.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "all fixes {all}, {op:?}:\n{}",
                report.text
            );
            assert!(
                near(volume(&r), want),
                "all fixes {all}, {op:?}: {} vs {want}",
                volume(&r)
            );
        }
    }
}

/// #38620: a 10 x 4 x 3 block with a V notch whose tip runs along the middle of its bottom face
/// and ends inside it, at y = 2, so the block touches itself along the tip with its bottom face
/// on both sides of the line. The notch is `left` and `right` wide on its sides of the tip per
/// unit of height, so it takes `4.5 (left + right)` per unit of length off the 30 of the
/// section. Every boolean below gives its closed form, for the block as the cut leaves it and
/// after a record round trip, which writes the tip as two edges. They were not glued back
/// into one, so half of the block could not be cut away ("the result of two solids keeps faces
/// that bound no material"), and shortened to y < 1 it stayed one solid instead of the two the
/// notch parts it into; taking one of those away then failed or took the other with it.
#[test]
fn a_notch_whose_tip_ends_inside_the_bottom_face_cuts_on_as_a_block_touching_itself() {
    all_fixes();
    let sized = |corner: [f64; 3], size: [f64; 3]| make_box(corner, size).unwrap();
    for (left, right) in [(0.4, 0.4), (0.0, 0.4), (0.1, 0.7)] {
        let (l, r) = (15.0 - 4.5 * left, 15.0 - 4.5 * right);
        let corners = [
            [0.0, -1.0, 0.0],
            [5.0 * right, -1.0, 5.0],
            [-5.0 * left, -1.0, 5.0],
        ];
        let outline = [(0, 1), (1, 2), (2, 0)].map(|(a, b)| Curve::Line {
            start: corners[a],
            end: corners[b],
        });
        let vee = extrude(
            &outline,
            [0.0, 1.0, 0.0],
            3.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let block = sized([-5.0, 0.0, 0.0], [10.0, 4.0, 3.0]);
        let notched = boolean(block, vee, BooleanOp::Subtract).unwrap().unwrap();
        let grade = |what: &str, b: &Body, solids: usize, want: f64| {
            let what = format!("notch {left}/{right}, {what}");
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}:\n{}", report.text);
            assert_eq!(b.solid_count().unwrap(), solids, "{what}");
            assert!(near(volume(b), want), "{what}: {} vs {want}", volume(b));
        };
        grade("as cut", &notched, 1, 60.0 + 2.0 * (l + r));
        let left_half = || sized([-6.0, -1.0, -1.0], [6.0, 6.0, 6.0]);
        let right_half = || sized([0.0, -1.0, -1.0], [6.0, 6.0, 6.0]);
        for operand in [notched.copy().unwrap(), round_tripped(&notched)] {
            let less = |b: &Body, tool: Body| {
                boolean(b.copy().unwrap(), tool, BooleanOp::Subtract)
                    .unwrap()
                    .unwrap()
            };
            grade(
                "left half off",
                &less(&operand, left_half()),
                1,
                30.0 + 2.0 * r,
            );
            grade(
                "right half off",
                &less(&operand, right_half()),
                1,
                30.0 + 2.0 * l,
            );
            // y < 1 off: the notch still ends inside the bottom face
            let rest = less(&operand, sized([-6.0, -5.0, -1.0], [12.0, 6.0, 6.0]));
            grade("front off", &rest, 1, 60.0 + l + r);
            let rest = round_tripped(&rest);
            grade("front, left off", &less(&rest, left_half()), 1, 30.0 + r);
            grade("front, right off", &less(&rest, right_half()), 1, 30.0 + l);
            // y > 1 off: the notch runs through and parts the block in two along its tip
            let two = less(&operand, sized([-6.0, 1.0, -1.0], [12.0, 6.0, 6.0]));
            grade("shortened", &two, 2, l + r);
            let two = round_tripped(&two);
            grade("one of two", &less(&two, left_half()), 1, r);
            grade("other of two", &less(&two, right_half()), 1, l);
            // a slab under the tip joins them again
            let slab = sized([-1.0, 0.0, -1.0], [2.0, 1.0, 1.0]);
            let joined = boolean(two, slab, BooleanOp::Union).unwrap().unwrap();
            grade("joined", &joined, 1, l + r + 2.0);
        }
    }
}

/// #38620: material joined to a notched block that touches itself along the notch's tip, where the
/// join seals a cavity in the block. The merge lists the cavity's shell before the block's outer
/// one, and put that right only for a body whose every edge has two faces, so the next record of
/// the block was refused ("a closed shell bounds two regions and encloses one"). In both blocks
/// one notch's tip runs along the side x = 5 and ends inside it at y = 2.
///
/// The volumes are sums over the slabs between the steps' y values of the exact area of the
/// section there, worked out in rational numbers.
#[test]
fn a_join_that_seals_a_cavity_in_a_block_touching_itself_keeps_its_outer_shell_first() {
    use BooleanOp::{Subtract, Union};
    all_fixes();
    let prism = |p: &[[f64; 2]], from: f64, to: f64| {
        let at = |i: usize| [p[i % p.len()][0], from, p[i % p.len()][1]];
        let outline: Vec<_> = (0..p.len())
            .map(|i| Curve::Line {
                start: at(i),
                end: at(i + 1),
            })
            .collect();
        let along = [0.0, 1.0, 0.0];
        extrude(
            &outline,
            along,
            to - from,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let sized = |x: [f64; 2], y: [f64; 2], z: [f64; 2]| {
        make_box([x[0], y[0], z[0]], [x[1] - x[0], y[1] - y[0], z[1] - z[0]]).unwrap()
    };
    let bottom_notch = [[0.0, 0.0], [0.28, 1.912], [-0.28, 1.912]];
    let side_notch = [[5.0, 1.814], [1.357, 3.414], [0.182, -1.0]];
    let other_side_notch = [[5.0, 3.266], [2.76, 5.162], [1.85, -1.0]];
    let cases = vec![
        (
            2.414,
            vec![
                (prism(&bottom_notch, 0.5, 2.0), Subtract, 95.75696),
                (prism(&side_notch, -1.0, 2.0), Subtract, 81.78578651812367),
                (
                    sized([-6.0, 6.0], [0.356, 4.0], [1.798, 3.414]),
                    Union,
                    133.4638582383963,
                ),
                (
                    sized([-6.0, 0.0], [1.0, 5.0], [1.659, 2.666]),
                    Subtract,
                    115.79004297689004,
                ),
            ],
        ),
        (
            4.162,
            vec![
                (
                    prism(&other_side_notch, -1.0, 2.0),
                    Subtract,
                    152.87159122362868,
                ),
                (
                    sized([-6.0, 0.0], [2.0, 5.0], [0.0, 4.162]),
                    Subtract,
                    111.2515912236287,
                ),
                (
                    sized([-1.761, 0.0], [1.0, 1.573], [-1.0, 1.84]),
                    Subtract,
                    109.3949337036287,
                ),
                (
                    sized([-6.0, 0.0], [-1.0, 5.0], [0.0, 1.485]),
                    Union,
                    149.5033774086287,
                ),
            ],
        ),
    ];
    for (height, steps) in cases {
        for tripped in [false, true] {
            let mut body = sized([-5.0, 5.0], [0.0, 4.0], [0.0, height]);
            for (tool, op, want) in &steps {
                let operand = if tripped { round_tripped(&body) } else { body };
                body = boolean(operand, tool.copy().unwrap(), *op)
                    .unwrap()
                    .unwrap();
                let report = body.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{want}:\n{}", report.text);
                assert!(near(volume(&body), *want), "{} vs {want}", volume(&body));
            }
            let last = volume(&body);
            assert!(near(volume(&round_tripped(&body)), last), "{last}");
        }
    }
}

/// #38620: a V channel along the bottom of a 10 x 6 x 3 block, its tip in the bottom face from
/// inside the block (y = 1) to its end (y = 6), then closed by a web over 5 < y < 6: the tip ends
/// inside the bottom face at both ends. The channel is 0.4 wide per unit of height each way, 3.6
/// of the section's 30, so closed it leaves 180 - 4 x 3.6 = 165.6. The slice 2 < y < 4 taken off
/// flush with the block parts it in two: 165.6 - 2 x 26.4 = 112.8. A web joined to a block with
/// the two copies of the tip glued dropped the tip from the bottom face, and this cut was refused.
#[test]
fn a_block_cuts_across_a_channel_that_a_web_closed() {
    all_fixes();
    let vee = |from: f64, to: f64, top: f64| {
        let corners = [
            [0.0, from, 0.0],
            [0.4 * top, from, top],
            [-0.4 * top, from, top],
        ];
        let outline = [(0, 1), (1, 2), (2, 0)].map(|(a, b)| Curve::Line {
            start: corners[a],
            end: corners[b],
        });
        let along = [0.0, 1.0, 0.0];
        extrude(
            &outline,
            along,
            to - from,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let sized = |corner: [f64; 3], size: [f64; 3]| make_box(corner, size).unwrap();
    let mut body = sized([-5.0, 0.0, 0.0], [10.0, 6.0, 3.0]);
    for (tool, op, solids, want) in [
        (vee(1.0, 7.0, 5.0), BooleanOp::Subtract, 1, 162.0),
        (vee(5.0, 6.0, 3.0), BooleanOp::Union, 1, 165.6),
        (
            sized([-5.0, 2.0, 0.0], [10.0, 2.0, 3.0]),
            BooleanOp::Subtract,
            2,
            112.8,
        ),
    ] {
        body = boolean(round_tripped(&body), tool, op).unwrap().unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{want}:\n{}", report.text);
        assert_eq!(body.solid_count().unwrap(), solids, "{want}");
        assert!(near(volume(&body), want), "{} vs {want}", volume(&body));
    }
}

/// #38620: a block that touches itself along the tip of a notch in its side (x = 5, z = 1.5, for
/// 0.5 < y < 2), with a V notch in its bottom face, cut back to y < 2 where both notches end. The
/// V parts it in two, and its end face right of the V has two parts that meet at the end point
/// of the side notch's tip. The next cut covers them with two faces of its own: every edge
/// point of the end face lies on the tool, and the merge decided such a face from a point inside
/// it only for a body whose every edge has two faces, so the result was not closed.
///
/// The side notch, triangle (5, 1.5), (1, 4), (1, -1), is 8.4 of the 30 of the section, 4.592 of
/// it above z = 1.4; the V, 0.8 wide per unit of height each way, 7.2 and 5.632; both together
/// 1.225 and 1.216. So 120 - 1.5 x 8.4 = 107.4, less 2 x 7.2 - 1.5 x 1.225 is 94.8375, less the
/// 60 beyond y = 2 is 34.8375, less 16 - 4.592 - 5.632 + 1.216 = 6.992 is 27.8455.
#[test]
fn a_cut_over_the_end_of_a_block_touching_itself_decides_the_pinched_end_face() {
    all_fixes();
    let prism = |p: [[f64; 2]; 3], from: f64, to: f64| {
        let at = |i: usize| [p[i][0], from, p[i][1]];
        let outline = [(0, 1), (1, 2), (2, 0)].map(|(a, b)| Curve::Line {
            start: at(a),
            end: at(b),
        });
        let along = [0.0, 1.0, 0.0];
        extrude(
            &outline,
            along,
            to - from,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let sized = |corner: [f64; 3], size: [f64; 3]| make_box(corner, size).unwrap();
    let mut body = sized([-5.0, 0.0, 0.0], [10.0, 4.0, 3.0]);
    for (tool, solids, want) in [
        (
            prism([[5.0, 1.5], [1.0, 4.0], [1.0, -1.0]], 0.5, 2.0),
            1,
            107.4,
        ),
        (
            prism([[0.0, 0.0], [2.4, 3.0], [-2.4, 3.0]], -1.0, 2.0),
            1,
            94.8375,
        ),
        (sized([-6.0, 2.0, -1.0], [12.0, 2.0, 5.0]), 2, 34.8375),
        (sized([-6.0, 1.0, 1.4], [12.0, 1.0, 2.6]), 2, 27.8455),
    ] {
        body = boolean(round_tripped(&body), tool, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{want}:\n{}", report.text);
        assert_eq!(body.solid_count().unwrap(), solids, "{want}");
        assert!(near(volume(&body), want), "{} vs {want}", volume(&body));
    }
}

/// #39222: a 10 x 4 x 4 block with a notch along y whose tip runs along the middle of its bottom
/// face for 1 < y < 3, then the slice of one end of the notch (2 < y < 3, or 1 < y < 2) below
/// z = `top` cut off. The slice's end wall lies in the plane of the notch's end wall, and the
/// notch's outline there touches the block's bottom edge at the end of the tip. The merge made
/// one face of the two walls and left that point behind as a loop of its own, on the outline of
/// the same face: "Face has Coincident Vertices", "Face Loops must not share a Vertex".
///
/// The notch's section is `area(z)` below z, so the notch takes `2 area(4)` off the block's 160
/// and the slice `10 top - area(top)`.
#[test]
fn a_cut_ending_where_a_notch_ends_leaves_one_outline_on_their_common_wall() {
    all_fixes();
    let sized = |corner: [f64; 3], size: [f64; 3]| make_box(corner, size).unwrap();
    // z/2 to each side up to z = 2, then back to the middle at z = 4: the tip on the bottom and
    // the top point on the top face
    let diamond = [[0.0, 0.0], [1.0, 2.0], [0.0, 4.0], [-1.0, 2.0]];
    let diamond_area = |z: f64| {
        if z <= 2.0 {
            z * z / 2.0
        } else {
            4.0 - (4.0 - z) * (4.0 - z) / 2.0
        }
    };
    // 0.6 z to the right and 0.2 z to the left, open at the top
    let vee = [[0.0, 0.0], [3.0, 5.0], [-1.0, 5.0]];
    let vee_area = |z: f64| 0.4 * z * z;
    for (name, corners, tops) in [
        ("diamond", &diamond[..], [1.0, 2.5, 3.0]),
        ("vee", &vee[..], [1.0, 3.0, 5.0]),
    ] {
        let area = |z: f64| {
            if name == "vee" {
                vee_area(z)
            } else {
                diamond_area(z)
            }
        };
        let at = |i: usize| {
            let [x, z] = corners[i % corners.len()];
            [x, 1.0, z]
        };
        let outline: Vec<_> = (0..corners.len())
            .map(|i| Curve::Line {
                start: at(i),
                end: at(i + 1),
            })
            .collect();
        let along = [0.0, 1.0, 0.0];
        let notch = extrude(&outline, along, 2.0, 0.0, DraftCorner::Curvature, true).unwrap();
        let block = sized([-5.0, 0.0, 0.0], [10.0, 4.0, 4.0]);
        let notched = boolean(block, notch, BooleanOp::Subtract).unwrap().unwrap();
        for top in tops {
            for from in [1.0, 2.0] {
                for operand in [notched.copy().unwrap(), round_tripped(&notched)] {
                    let what = format!("{name}, slice below {top} from y = {from}");
                    let slice = sized([-6.0, from, -1.0], [12.0, 1.0, top + 1.0]);
                    let cut = boolean(operand, slice, BooleanOp::Subtract)
                        .unwrap()
                        .unwrap();
                    let height = top.min(4.0);
                    let want = 160.0 - 2.0 * area(4.0) - (10.0 * height - area(height));
                    for b in [&cut, &round_tripped(&cut)] {
                        let report = b.check(CheckLevel::All).unwrap();
                        assert!(report.is_valid(), "{what}:\n{}", report.text);
                        assert!(near(volume(b), want), "{what}: {} vs {want}", volume(b));
                    }
                }
            }
        }
    }
}

/// An 80 x 75 x 48 block (x from 0, y from -75, z from 0) less a stadium through it along y:
/// two half circles of radius 16 centred at x = 21 and 59, joined by flat sides 32 apart, its
/// bottom side at z = `bottom`. The stadium's flat bottom meets each half circle at a vertex
/// where the two are tangent.
fn block_less_stadium(bottom: f64) -> Body {
    let (low, high, centre) = (bottom, bottom + 32.0, bottom + 16.0);
    let arc = |x: f64, start: f64| Curve::Arc {
        center: [x, 5.0, centre],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 16.0,
        start,
        end: start + PI,
    };
    let profile = [
        arc(21.0, PI / 2.0),
        Curve::Line {
            start: [21.0, 5.0, low],
            end: [59.0, 5.0, low],
        },
        arc(59.0, -PI / 2.0),
        Curve::Line {
            start: [59.0, 5.0, high],
            end: [21.0, 5.0, high],
        },
    ];
    let stadium = extrude(
        &profile,
        [0.0, -1.0, 0.0],
        85.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let block = make_box([0.0, -75.0, 0.0], [80.0, 75.0, 48.0]).unwrap();
    boolean(block, stadium, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The stadium's area, 38 x 32 + pi 16^2.
fn stadium_area() -> f64 {
    38.0 * 32.0 + PI * 16.0 * 16.0
}

/// The block less the stadium whose bottom lies `h` below z = 12, less the rest of the block
/// from z = 12 up over y from -65 to 0: the stadium's part above z = 12 is its area less the
/// strip 38 h of its flat side and the two half segments of depth h of its circles, one whole
/// segment r^2 acos((r - h) / r) - (r - h) sqrt(2 r h - h^2).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn block_less_stadium_and_cut(h: f64) -> f64 {
    let r = 16.0;
    let segment = r * r * det::acos((r - h) / r) - (r - h) * (2.0 * r * h - h * h).sqrt();
    let above = stadium_area() - 38.0 * h - segment;
    80.0 * 75.0 * 48.0 - 75.0 * stadium_area() - 65.0 * (80.0 * 36.0 - above)
}

fn one_valid_solid_of_volume(r: &Body, counts: [usize; 3], want: f64, rel: f64) {
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    assert_eq!(r.counts().unwrap(), counts);
    let v = r.volume(1e-11).unwrap();
    assert!(
        (v - want).abs() <= rel * want,
        "volume {v}, closed form {want}"
    );
}

/// A box cut from z = 12 up, its bottom face on the stadium's flat bottom, which lies 3.756e-11
/// below it (as a sketch solve leaves it, #16237), and its back face flush with the block's. The
/// line where the box's bottom meets the block's back face runs along the stadium's bottom edge
/// and leaves it at the vertices where the edge and the half circles are tangent, into the back
/// face. The classification of that line against the back face stepped along it to settle the
/// tangency and read the stepped point against the stadium's loop, a hole: a point outside a
/// hole was taken for outside the face, the line was not imprinted there, and the merge failed
/// ("no radial edge use classifies the face's edge use"). A box past every side of the block
/// cut nothing instead, a valid body of the wrong volume. Both leave the closed form.
#[test]
fn a_cut_whose_bottom_is_a_hair_above_a_stadium_holes_flat_side_removes_the_rest() {
    all_fixes();
    let h = 3.756e-11;
    let want = block_less_stadium_and_cut(h);
    let flush = make_box([0.0, -65.0, 12.0], [80.0, 65.0, 36.0]).unwrap();
    let r = boolean(block_less_stadium(12.0 - h), flush, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    one_valid_solid_of_volume(&r, [11, 30, 20], want, 1e-9);
    let past = make_box([-5.0, -65.0, 12.0], [90.0, 70.0, 40.0]).unwrap();
    let r = boolean(block_less_stadium(12.0 - h), past, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    one_valid_solid_of_volume(&r, [11, 30, 20], want, 1e-9);
}

/// The real defect beside it: a cylinder through the stadium whose circle is tangent to the
/// stadium's flat bottom and its half circle at their common vertex, of a smaller radius, so it
/// bends into the hole there. It lies in the hole and cuts nothing: the classification still
/// takes the curves leaving that vertex into the hole for outside the back face.
#[test]
fn a_cylinder_in_a_stadium_hole_tangent_at_its_vertex_cuts_nothing() {
    all_fixes();
    let h = 3.756e-11;
    let want = 80.0 * 75.0 * 48.0 - 75.0 * stadium_area();
    for r in [15.0, 15.9, 15.99] {
        let circle = [Curve::Arc {
            center: [59.0, 0.0, 12.0 - h + r],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        }];
        let cylinder = extrude(
            &circle,
            [0.0, -1.0, 0.0],
            65.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let cut = boolean(block_less_stadium(12.0 - h), cylinder, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        one_valid_solid_of_volume(&cut, [10, 24, 16], want, 1e-9);
    }
}

/// The operand records of one of SolidCraft's failing cuts (`data/<name>.bodies.json.gz`), by
/// name.
fn traced_operands(name: &str) -> impl Fn(&str) -> Body {
    let path = format!(
        "{}/tests/data/{name}.bodies.json.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: Value = serde_json::from_str(&text).unwrap();
    move |key: &str| {
        let record: Record = serde_json::from_value(records[key].clone()).unwrap();
        Body::from_record(&record, true).unwrap().0
    }
}

/// #21581: a 15 × 1.7 × 20 mm box crosses one side of a loft between two
/// identical rounded spline profiles. Integrating (x + 20) dz along the
/// cubic profile spans inside x <= -20 and z <= 0 gives 32.675328686804
/// mm². The two straight clipping boundaries contribute zero to that
/// integral, and the same section runs through the box's 1.7 mm width.
#[test]
fn a_box_notches_a_periodic_spline_loft_and_leaves_valid_trim_curves() {
    all_fixes();
    let body = traced_operands("issue_21581_loft_box_cut");
    let (loft, tool) = (body("loft"), body("box"));
    let before = volume(&loft);
    let cut = boolean(loft, tool, BooleanOp::Subtract).unwrap().unwrap();
    assert_eq!(cut.solid_count().unwrap(), 1);
    let removed = before - volume(&cut);
    assert!(near(removed, 32.675328686804 * 1.7), "{removed}");
    let full_check = cut.check(CheckLevel::All).unwrap();
    assert!(full_check.is_valid(), "{}", full_check.text);
}

/// #36677: a lofted half and its mirror image, meeting face to face in the plane x = 0. The
/// end walls lean 6° to 7° out of that plane, so a wall and its mirror image cross at about
/// 13° along the cut edge they share, and the curve computed for them weaves about that edge
/// by up to 1.4e-4. Its pieces were imprinted beside the edge and the join was refused
/// ("wrong sector"). The halves share a face and no volume, so the join holds twice a half,
/// each cut leaves its target as it is, and the intersection is empty.
#[test]
fn a_half_with_leaning_end_walls_joins_to_its_mirror_image() {
    all_fixes();
    let body = traced_operands("issue_36677_mirrored_halves");
    let half = volume(&body("half"));
    // the reporter's reading of one half
    assert!((half - 6664.092).abs() < 1e-3, "{half}");
    for (a, b) in [("half", "mirrored"), ("mirrored", "half")] {
        for (op, want) in [(BooleanOp::Union, 2.0 * half), (BooleanOp::Subtract, half)] {
            let made = boolean(body(a), body(b), op).unwrap().unwrap();
            assert_eq!(made.solid_count().unwrap(), 1, "{a} {op:?} {b}");
            let report = made.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{a} {op:?} {b}: {}", report.text);
            let v = volume(&made);
            // a sliver 1.4e-4 wide along the 40 mm of shared edges, under a tolerance deep
            assert!((v - want).abs() < 1e-5, "{a} {op:?} {b}: {v}, not {want}");
        }
        let common = boolean(body(a), body(b), BooleanOp::Intersect).unwrap();
        assert!(common.is_none(), "{a} and {b} share no volume");
    }
}

/// #29376's join as SolidCraft passed it: a cylinder of radius 40 and height 6, and a bead
/// swept along a helix on its side face, the profile starting on the helix. The path is a
/// spline fitted to 0.01, so the two bead edges that should lie on the cylinder weave about
/// it by a few thousandths, crossing it several times; the cylinder cut a chain of slivers
/// off the bead's faces beside them and the join failed ("the intersection loop is left
/// open across the cut"). The edges now take those curves. The result is one valid solid;
/// the bead's round profile straddles the cylinder's surface, so the join adds a part of
/// the bead's volume that is neither a tenth of it nor nine tenths (loose bounds on purpose:
/// the overlap has no closed form here), to the cylinder's pi 40^2 6.
#[test]
fn a_bead_whose_edges_weave_about_a_cylinder_joins_to_it() {
    all_fixes();
    let body = traced_operands("issue_29376_bead_on_cylinder_r40");
    let (core, bead) = (body("core"), body("bead"));
    let (core_volume, bead_volume) = (volume(&core), volume(&bead));
    assert!(near(core_volume, PI * 40.0 * 40.0 * 6.0), "{core_volume}");
    let joined = boolean(core, bead, BooleanOp::Union).unwrap().unwrap();
    assert_eq!(joined.solid_count().unwrap(), 1);
    let report = joined.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let v = volume(&joined);
    assert!(
        v > core_volume + 0.1 * bead_volume && v < core_volume + 0.9 * bead_volume,
        "volume {v}, cylinder {core_volume}, bead {bead_volume}"
    );
}

/// #16237's cut as SolidCraft passed it: the block less a stadium sketched with its bottom
/// 3.756e-11 below z = 12, less the rectangle cut from z = 12 up, flush with the block's top and
/// back. It failed in the merge; it is the closed form of the block, the stadium and the cut.
#[test]
fn a_traced_cut_flush_with_an_earlier_stadium_cut_is_its_closed_form() {
    all_fixes();
    let body = traced_operands("issue_16237_cut_flush_with_earlier_cut");
    let r = boolean(body("target"), body("tool"), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    one_valid_solid_of_volume(
        &r,
        [11, 30, 20],
        block_less_stadium_and_cut(3.756e-11),
        1e-9,
    );
}

/// #15700's operands from the reporter's files: `cavity` (folds over itself at its nose),
/// `front` (the cavity cut back to x < 20) and `tool` (overlaps the nose).
fn folded_cavity() -> impl Fn(&str) -> Body {
    traced_operands("folded_cavity_and_nose_tool")
}

/// The kernel misses where the tool meets the cavity's fold and answered empty, so the cavity
/// vanished without an error. On the empty-refuted path the bounded self-intersection probe now
/// identifies the cavity's nose fold (faces 2 and 4 crossing transversely), or a cut keeps at
/// least the cavity less the tool.
#[test]
fn a_cut_answered_empty_while_the_body_has_a_vertex_outside_the_tool_is_refused() {
    all_fixes();
    let body = folded_cavity();
    let (vc, vt) = (volume(&body("cavity")), volume(&body("tool")));
    match boolean(body("cavity"), body("tool"), BooleanOp::Subtract) {
        Err(Error::OperandSelfIntersects {
            face_a,
            face_b,
            in_other,
            at,
        }) => {
            assert_eq!((face_a, face_b, in_other), (2, 4, false));
            assert!(at.iter().all(|c| c.is_finite()), "{at:?}");
        }
        Ok(Some(r)) => {
            let v = volume(&r);
            assert!(v >= vc - vt && v <= vc, "{v} of {vc} less at most {vt}");
        }
        other => panic!("the cavity less the tool: {:?}", other.map(|r| r.is_some())),
    }
}

/// The same missed crossing made a real overlap "empty". On the empty-refuted path the bounded
/// self-intersection probe now identifies `front`'s nose fold (faces 49 and 92 crossing
/// transversely), or an intersection is no larger than the tool.
#[test]
fn an_intersection_answered_empty_while_a_vertex_lies_in_the_other_operand_is_refused() {
    all_fixes();
    let body = folded_cavity();
    let tool = body("tool");
    match boolean(body("front"), body("tool"), BooleanOp::Intersect) {
        Err(Error::OperandSelfIntersects {
            face_a,
            face_b,
            in_other,
            at,
        }) => {
            assert_eq!((face_a, face_b, in_other), (49, 92, false));
            assert!(at.iter().all(|c| c.is_finite()), "{at:?}");
        }
        Ok(Some(r)) => {
            let (v, vt) = (volume(&r), volume(&tool));
            assert!(v > 0.0 && v <= vt, "{v} of at most {vt}");
        }
        other => panic!(
            "the front of the cavity and the tool: {:?}",
            other.map(|r| r.is_some())
        ),
    }
}

/// A cylinder of radius `r` and height `h` about +Z from base centre `base`, its seam turned
/// `seam_deg` about its axis (SolidCraft's cylinders put the seam where the sketch put it).
#[allow(clippy::disallowed_methods)] // the test's own placement, not ops computing geometry
fn cylinder_with_seam(base: [f64; 3], r: f64, h: f64, seam_deg: f64) -> Body {
    let c = solidcore_ops::make_cylinder([0.0, 0.0, 0.0], r, h).unwrap();
    let (s, co) = det::sin_cos(seam_deg.to_radians());
    c.transform(&[
        [co, s, 0.0, 0.0],
        [-s, co, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [base[0], base[1], base[2], 1.0],
    ])
    .unwrap();
    c
}

/// #22582: a point in the plane of a cylinder's cap, on a line along x or y that touches the
/// rim circle, is at distance sqrt(a^2 + r^2) > r from the axis (`a` its offset along the
/// line from the touching point): outside. The classifier's first ray runs along that line,
/// grazing the rim, and its sector answer was a rounding error: inside at some seam angles.
#[test]
fn a_point_in_a_cylinder_cap_plane_whose_ray_grazes_the_rim_is_outside() {
    all_fixes();
    let mut wrong = Vec::new();
    // the issue's scales: 0.05 and 1 failed, 40 did not
    for scale in [0.05, 1.0, 40.0] {
        let ([cx, cy, z0], r, h) = (
            [10.0 * scale, 22.5 * scale, 30.0 * scale],
            2.5 * scale,
            5.0 * scale,
        );
        let mut points = Vec::new();
        for z in [z0, z0 + h] {
            for a in [0.5 * scale, 1.5 * scale, 3.0 * scale] {
                // rays along +x and -x touch the rim at (cx, cy +- r); along +y and -y at (cx +- r, cy)
                points.extend([
                    [cx - a, cy + r, z],
                    [cx + a, cy + r, z],
                    [cx - a, cy - r, z],
                    [cx + a, cy - r, z],
                    [cx + r, cy - a, z],
                    [cx - r, cy + a, z],
                ]);
            }
        }
        // every 5 degrees at scale 1; at the other scales, the seams that failed at scale 1
        let seams: Vec<u16> = if scale == 1.0 {
            (0..3600).step_by(50).chain([175, 200, 351, 425]).collect()
        } else {
            vec![0, 175, 200, 351, 425, 900]
        };
        for tenth in seams {
            let seam = f64::from(tenth) / 10.0;
            let c = cylinder_with_seam([cx, cy, z0], r, h, seam);
            for (p, l) in points.iter().zip(c.locate_points(&points).unwrap()) {
                if l != Ok(solidcore_ops::PointLocation::Outside) {
                    wrong.push((scale, seam, *p, l));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} not outside: {wrong:?}", wrong.len());
}

/// #22582's intersect: box A spans x 7.5..12.5, y 25..30, z 10..30; cylinder B (r 2.5, z
/// 30..35, axis through (10, 22.5)) stands on A's top plane, where its rim touches A only at
/// (10, 25, 30) (its other points on that plane are at y < 25). They share one point, so the
/// intersection is empty, in either order. It was refused as "an intersection was missed":
/// A's corner (7.5, 25, 30), 3.54 from B's axis, was classified inside B.
#[test]
fn a_box_and_a_cylinder_touching_at_a_rim_point_intersect_to_nothing() {
    all_fixes();
    for scale in [0.05, 1.0, 40.0] {
        for seam in [0.0, 35.13, 90.0, 215.13] {
            let a = || {
                make_box(
                    [7.5 * scale, 25.0 * scale, 10.0 * scale],
                    [5.0 * scale, 5.0 * scale, 20.0 * scale],
                )
                .unwrap()
            };
            let b = || {
                cylinder_with_seam(
                    [10.0 * scale, 22.5 * scale, 30.0 * scale],
                    2.5 * scale,
                    5.0 * scale,
                    seam,
                )
            };
            for (x, y) in [(a(), b()), (b(), a())] {
                let r = boolean(x, y, BooleanOp::Intersect);
                assert!(
                    matches!(r, Ok(None)),
                    "scale {scale}, seam {seam}: {:?}",
                    r.map(|r| r.is_some())
                );
            }
        }
    }
}

/// A wall `length` long with a section of 1 x 12, its middle at `at` along its lowest edge, which
/// runs `heading_deg` from +X at the level of `at`: its section turned `turn_deg` about that way.
/// It is a box with its length along axis `axis`, so that each of the box's edges can be the lowest.
#[allow(clippy::disallowed_methods)] // the test's own placement, not ops computing geometry
fn leaning_wall(axis: usize, at: [f64; 3], length: f64, turn_deg: f64, heading_deg: f64) -> Body {
    let (st, ct) = det::sin_cos(turn_deg.to_radians());
    let (sh, ch) = det::sin_cos(heading_deg.to_radians());
    // the section's corner that is lowest when turned
    let low = [
        length / 2.0,
        if st > 0.0 { 0.0 } else { 1.0 },
        if ct > 0.0 { 0.0 } else { 12.0 },
    ];
    let ways = [
        [ch, sh, 0.0, 0.0],
        [-sh * ct, ch * ct, st, 0.0],
        [sh * st, -ch * st, ct, 0.0],
    ];
    let (mut origin, mut size, mut matrix) = ([0.0; 3], [0.0; 3], [[0.0; 4]; 4]);
    for k in 0..3 {
        let to = (axis + k) % 3;
        origin[to] = -low[k];
        size[to] = [length, 1.0, 12.0][k];
        matrix[to] = ways[k];
    }
    matrix[3] = [at[0], at[1], at[2], 1.0];
    let wall = make_box(origin, size).unwrap();
    wall.transform(&matrix).unwrap();
    wall
}

/// Two leaning walls stand side by side, more than 30 apart, on one level but for a rounding: they
/// share nothing, and a cut by one leaves the other whole. A line along x from the lowest edge of
/// the one passes that of the other 1e-10 or 2e-10 off. The kernel's ray along it met one of the
/// two faces there and not the other, and so put the one wall inside the other: their
/// intersection was the whole wall.
#[test]
fn leaning_walls_standing_side_by_side_share_nothing() {
    all_fixes();
    let (mut wrong, mut tried) = (Vec::new(), 0);
    for (axis, off) in (0..3).flat_map(|k| [-2e-10, -1e-10, 1e-10, 2e-10].map(|d| (k, d))) {
        for turn in [20.0, 70.0, 110.0, 160.0, 200.0, 250.0, 290.0, 340.0] {
            // the far wall's lowest edge spans y -20..20 at least, the near one's -10..10
            for heading in [30.0, 100.0] {
                let far = || leaning_wall(axis, [100.3, 0.7, 0.0], 80.0, turn, heading);
                let near_one = || leaning_wall(axis, [0.1, 0.2, off], 20.0, turn, 97.0);
                for (a, b) in [(far(), near_one()), (near_one(), far())] {
                    tried += 1;
                    let r = boolean(a, b, BooleanOp::Intersect).map(|b| b.map(|b| volume(&b)));
                    if r != Ok(None) {
                        wrong.push((axis, off, turn, heading, r));
                    }
                }
            }
        }
    }
    let n = wrong.len();
    wrong.truncate(8);
    assert!(n == 0, "{n} of {tried}: {wrong:?}");
}

/// #33591: a tube (bore 7.5, outside 15, z from -27.5 to 0) whose bore's bottom edge has a round
/// of radius 1, and a box whose side y = 7.5 touches the bore along the line x = 0. The round's
/// torus (radii 8.5 and 1 about z = -26.5) is a saddle at its inner equator, so that side also
/// meets the round in two branches that start at P = (0, 7.5, -26.5), the end of the touching
/// line, at atan √(1/7.5) = 20.1° to the equator. The trace runs through P from one branch to
/// the other, and both pieces left P along the equator: the hook's control point lay 5.6e-6 off
/// its branch, past the tolerance 5e-6, though the curve itself only 2.5e-6, so it was not
/// turned onto the branch. Where the hook stood past the round's domain the split at P was put
/// back too, P became no vertex, and the boolean was refused (no radial sector); elsewhere the
/// result had a near kink there, which the check refuses. Which of the two came out changed from
/// one height of the box to the next.
///
/// The section of the common at the bore radius ρ is the box's, 2.5 wide, less its part in the
/// disc of radius ρ. ρ is 7.5 above the round and 8.5 - cos θ at z = -26.5 - sin θ on it. The
/// round takes 1 - π/4 of the profile away, its centroid (1/2 - π/4 + 1/3) / (1 - π/4) from the
/// bore (Pappus).
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops computing geometry
fn a_box_side_tangent_to_a_bore_where_its_round_starts_joins_cuts_and_intersects() {
    all_fixes();
    let tube = || {
        let corners = [[7.5, 0.0], [15.0, 0.0], [15.0, -27.5], [7.5, -27.5]];
        let at = |i: usize| [corners[i % 4][0], 0.0, corners[i % 4][1]];
        let profile: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: at(i),
                end: at(i + 1),
            })
            .collect();
        let tube = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
        let rim = common::edge_at(&tube, [-7.5, 0.0, -27.5]);
        blend(&tube, Blend::Round, &[rim], &[1.0], &[], Corners::Filled).unwrap();
        through_record(&tube)
    };
    let cut_corner = 1.0 - PI / 4.0;
    let centroid = (0.5 - PI / 4.0 + 1.0 / 3.0) / cut_corner;
    let tube_volume = PI * (15.0 * 15.0 - 7.5 * 7.5) * 27.5 - TAU * (7.5 + centroid) * cut_corner;
    // the disc of radius `rho` over 0..x and y in 5..7.5, odd in x: under y = 7.5 up to where the
    // circle comes down to it, then under the circle until it reaches y = 5
    let disc = |rho: f64, x: f64| {
        let under =
            |x: f64| 0.5 * (x * (rho * rho - x * x).sqrt() + rho * rho * det::asin(x / rho));
        let flat = (rho * rho - 7.5 * 7.5).max(0.0).sqrt().min(x.abs());
        let far = (rho * rho - 25.0).sqrt().min(x.abs());
        (2.5 * flat + under(far) - under(flat) - 5.0 * (far - flat)).copysign(x)
    };
    // the box's corner x and z; it is 10 x 2.5 x 10
    for (x, z) in [
        (-7.5_f64, -28.0_f64),
        (-7.5, -28.5),
        (-7.5, -27.5),
        (-7.5, -27.0),
        (-5.0, -28.0),
    ] {
        let section = |rho: f64| 25.0 - disc(rho, x + 10.0) + disc(rho, x);
        let on_round = |t: f64| section(8.5 - det::cos(t)) * det::cos(t);
        let deepest = det::asin((-26.5 - z).min(1.0));
        let shared = section(7.5) * (z + 10.0 + 26.5) + simpson(on_round, 0.0, deepest, 20_000);
        let block = || through_record(&make_box([x, 5.0, z], [10.0, 2.5, 10.0]).unwrap());
        for (tube_first, op, want) in [
            (true, BooleanOp::Union, tube_volume + 250.0 - shared),
            (true, BooleanOp::Subtract, tube_volume - shared),
            (false, BooleanOp::Subtract, 250.0 - shared),
            (true, BooleanOp::Intersect, shared),
        ] {
            let (a, b) = if tube_first {
                (tube(), block())
            } else {
                (block(), tube())
            };
            let r = boolean(a, b, op)
                .unwrap_or_else(|e| panic!("box at ({x}, {z}), {op:?}: {e}"))
                .unwrap();
            let report = r.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "box at ({x}, {z}), {op:?}: {}",
                report.text
            );
            let v = volume(&r);
            assert!(
                near(v, want),
                "box at ({x}, {z}), {op:?}: {v}, closed form {want}"
            );
        }
    }
}

/// #36299: the join of a pocketed part and a fill plugging half of its arch-shaped pocket
/// (the run-on of `round_ring_step(RingPocket::Arch, 1.0)` in `tests/blend.rs`, the first of
/// its two unions). The point is a corner of both operands and inside the join, 1.72 mm from
/// its nearest face. The +x ray from it, and from it moved along x, runs through a vertex of
/// the join 4.6 mm away, where two tangent pocket-wall cylinders meet the floor cone, and
/// stays in the material past it to the r 12 cylinder at x 6.6. The vertex's vote said
/// outside. The +y ray from the point leaves through that r 12 cylinder at y 11.78 and meets
/// nothing after it, so a point beyond it on that ray is outside.
#[test]
fn a_point_inside_a_joined_pocket_fill_is_not_outside() {
    all_fixes();
    let body = traced_operands("issue_36299_run_on_arch_union");
    let (filled, fill, joined) = (body("filled"), body("fill"), body("joined"));
    let p = [-2.3, 10.020204102886728, -12.78078257057836];
    assert_eq!(filled.classify_point(p).unwrap(), PointClass::OnBoundary);
    assert_eq!(fill.classify_point(p).unwrap(), PointClass::OnBoundary);
    assert_eq!(joined.classify_point(p).unwrap(), PointClass::Inside);
    for d in [1e-3, 0.05, 0.3, 1.0] {
        for s in [-1.0, 1.0] {
            let q = [p[0] + s * d, p[1], p[2]];
            assert_eq!(
                joined.classify_point(q).unwrap(),
                PointClass::Inside,
                "{q:?}"
            );
        }
    }
    assert_eq!(
        joined.classify_point([p[0], 12.5, p[2]]).unwrap(),
        PointClass::Outside
    );
}

/// #36299: the +x ray from the point above meets the join first at the vertex 4.6 mm away
/// (2.3, 10.0202, -12.7808), whose edges and faces vote for different regions. The
/// classification refuses that ray and fires its next one (above); a ray fire, which answers
/// what the ray meets and not where its start lies, still names the vertex.
#[test]
fn a_ray_through_a_vertex_whose_votes_split_still_names_the_vertex() {
    use solidcore_ops::RayEntity;
    all_fixes();
    let joined = traced_operands("issue_36299_run_on_arch_union")("joined");
    let (_, order) = joined.to_record().unwrap();
    let p = [-2.3, 10.020204102886728, -12.78078257057836];
    let hit = joined
        .fire_ray(&order, p, [1.0, 0.0, 0.0])
        .unwrap()
        .unwrap();
    assert!(matches!(hit.entity, RayEntity::Vertex(_)), "{hit:?}");
    assert!((hit.distance - 4.6).abs() < 1e-9, "{hit:?}");
}

/// #38420: a tube of radii 13.7127 and 8.5831, both rims of its bore chamfered, and a box inside
/// its wall's height whose side reaches 0.00002 past the bore's wall. A test ray along that wall
/// put a piece on the wrong side with the tube first, and the union was refused as not solid;
/// with the box first it builds. By hand: the tube less its two chamfers, plus the box, less what
/// both hold (the box's strip of the ring, by circle segments, over the box's height).
#[test]
fn a_box_a_hair_past_a_chamfered_bore_joins_whichever_body_is_first() {
    all_fixes();
    let body = traced_operands("issue_38420_box_joined_beside_a_chamfered_bore");
    let (tube, tool) = (body("tube"), body("box"));
    for (a, b) in [(&tube, &tool), (&tool, &tube)] {
        let joined = union_copies(a, b).unwrap().unwrap();
        assert_eq!(joined.solid_count().unwrap(), 1);
        let got = volume(&joined);
        assert!((got - 13_021.387_8).abs() < 1e-3, "{got}");
    }
}

#[test]
fn a_refused_empty_cut_names_a_vertex_of_the_body_outside_the_tool() {
    all_fixes();
    let body = folded_cavity();
    let (vc, vt) = (volume(&body("cavity")), volume(&body("tool")));
    match boolean(body("cavity"), body("tool"), BooleanOp::Subtract) {
        Err(Error::OperandSelfIntersects {
            face_a,
            face_b,
            in_other,
            at,
        }) => {
            assert_eq!((face_a, face_b, in_other), (2, 4, false));
            assert!(
                (at[0] - 3.8580).abs() <= 0.05
                    && (at[1] - 16.6684).abs() <= 0.05
                    && (at[2] - -1.0263).abs() <= 0.05,
                "crossing point {at:?} moved off the cavity nose fold"
            );
        }
        Ok(Some(r)) => {
            let v = volume(&r);
            assert!(v >= vc - vt && v <= vc, "{v} of {vc} less at most {vt}");
        }
        other => panic!("{:?}", other.map(|r| r.is_some())),
    }
}

/// The volume of a tube of radius 1 swept 20 along +x from a circle on a plane turned `deg`
/// about z from square to x, joined to a ball of radius 1 centred on the far cap's centre
/// (#35905). The tube is an oblique cylinder: its volume is the disc's area times its height
/// along the disc's normal, 20 pi cos a. A point of it is `c + rho u + t x` with `u` a unit
/// vector of the cap's plane at angle `th`, `u . x = -sin a sin th`, and `t <= 0` from the far
/// cap, so it lies in the ball where `rho^2 + t^2 - 2 t rho sin a sin th <= 1`: for `t` between
/// the roots, of product `rho^2 - 1 <= 0`, the length on `t <= 0` is
/// `sqrt(1 - rho^2 (1 - s^2 sin^2 th)) - rho s sin th` (`s = sin a`). The second term
/// integrates to 0 over a turn, and with the volume element `cos a rho` the overlap is
/// `cos a Int_0^2pi (1 - |s sin th|^3) / (3 (1 - s^2 sin^2 th)) dth` (2 pi / 3, half the ball,
/// at 0), taken by Simpson's rule over a quarter turn (a smooth integrand there; 2000
/// intervals leave an error far below 1e-12). Returns (tube, union).
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn tilted_tube_and_ball(deg: f64) -> (f64, f64) {
    let (s, c) = det::sin_cos(deg.to_radians());
    let f = |th: f64| {
        let q = s * det::sin(th);
        (1.0 - det::powi(q, 3)) / (3.0 * (1.0 - q * q))
    };
    let n: u32 = 2000;
    let h = PI / 2.0 / f64::from(n);
    let mut sum = f(0.0) + f(PI / 2.0);
    for i in 1..n {
        sum += f(f64::from(i) * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    let overlap = c * 4.0 * sum * h / 3.0;
    let tube = 20.0 * PI * c;
    (tube, tube + 4.0 * PI / 3.0 - overlap)
}

/// #35905: a ball joined onto the far end of a tube swept with its circle 0.75°, 1° or 1.5° off
/// square to its path (the app's bodies, `data/issue_35905_tilted_tube_and_ball.bodies.json.gz`)
/// came back as the ball alone, 4 pi / 3, with no error: the kernel missed where the tube's
/// side crosses the ball beside the cap's circle, which lies on the ball, and dropped every
/// face of the tube. A union holds all of both operands, so the result is the closed form or
/// a refusal naming a vertex of an operand the result left outside; never a body smaller than
/// the tube.
#[test]
fn a_ball_on_the_end_of_a_slightly_tilted_tube_joins_or_is_refused() {
    all_fixes();
    let body = traced_operands("issue_35905_tilted_tube_and_ball");
    for (key, deg) in [
        ("tube_0_75deg", 0.75),
        ("tube_1deg", 1.0),
        ("tube_1_5deg", 1.5),
    ] {
        let (tube, want) = tilted_tube_and_ball(deg);
        assert!(
            near(volume(&body(key)), tube),
            "{deg}°: tube {}",
            volume(&body(key))
        );
        let tries = [
            (
                "boolean",
                boolean(body(key), body("ball"), BooleanOp::Union),
            ),
            ("union_copies", union_copies(&body(key), &body("ball"))),
            (
                "union_all",
                union_all(vec![body(key), body("ball")]).map(Some),
            ),
        ];
        for (call, r) in tries {
            match r {
                Ok(Some(u)) => {
                    let v = volume(&u);
                    assert!(
                        (v - want).abs() <= 1e-6 * want,
                        "{deg}° {call}: {v}, want {want}"
                    );
                    assert_eq!(u.solid_count().unwrap(), 1, "{deg}° {call}");
                }
                Err(Error::UnionLostMaterial { at }) => {
                    let (t, b) = (body(key), body("ball"));
                    let on = |c: PointClass| c == PointClass::OnBoundary;
                    assert!(
                        on(t.classify_point(at).unwrap()) || on(b.classify_point(at).unwrap()),
                        "{deg}° {call}: {at:?} is on no operand's boundary"
                    );
                }
                // the kernel's own refusals of this family (#35904) leave the tube as it was
                Err(e) => println!("{deg}° {call}: refused: {e}"),
                Ok(None) => panic!("{deg}° {call}: an empty union of two solids"),
            }
        }
    }
}

/// #38227: four cylinders of radius 2 and length 20, their level axes turned half a degree from
/// one to the next, their heights a few nanometres apart. Joining the fourth onto the other
/// three gave the fourth alone. At height `z` each cylinder cuts a rectangle 20 long and
/// `2 sqrt(4 - (z - z_i)^2)` wide; the area of the rectangles' union, taken exactly from the
/// pieces of their sides that lie in no other rectangle, integrated over `z = z0 + 2 sin u` by
/// Simpson's rule (1000 and 4000 intervals agree to 3e-7) gives the volumes of the first one,
/// two, three and four below. Joined one at a time or all in one call, they have it or are
/// refused: this union can stop earlier, where a crossing of two nearly level sides is left open,
/// and then nothing is lost. (The engine's test of the same rods joins them in turn.)
#[test]
fn four_nearly_coplanar_cylinders_join_whole_or_are_refused() {
    all_fixes();
    // (base centre, level axis)
    let placed: [([f64; 3], [f64; 2]); 4] = [
        (
            [
                -1.567_280_050_326_156_6,
                14.911_673_600_635_213,
                24.089_991_141_275_76,
            ],
            [-0.994_521_895_368_273_2, -0.104_528_463_267_654_54],
        ),
        (
            [
                -1.697_515_297_432_162,
                14.898_900_552_125_38,
                24.089_993_598_526_79,
            ],
            [-0.993_571_855_676_587_2, -0.113_203_213_767_909_01],
        ),
        (
            [
                -1.827_613_421_163_259_8,
                14.884_716_838_369_858,
                24.089_995_486_012_096,
            ],
            [-0.992_546_151_641_322_4, -0.121_869_343_405_143_95],
        ),
        (
            [
                -1.957_561_707_107_690_7,
                14.869_157_387_676_776,
                24.089_996_906_220_733,
            ],
            [-0.991_444_861_373_810_7, -0.130_526_192_220_049_3],
        ),
    ];
    let cylinder = |i: usize| {
        let (base, [x, y]) = placed[i];
        let body = solidcore_ops::make_cylinder([0.0; 3], 2.0, 20.0).unwrap();
        // rows: the images of x, y and z, then the move
        body.transform(&[
            [-y, x, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, y, 0.0, 0.0],
            [base[0], base[1], base[2], 1.0],
        ])
        .unwrap();
        body
    };
    let want = [251.327_412, 259.784_425, 268.263_178, 276.761_183];
    let check = |what: &str, u: &Body, want: f64| {
        let v = volume(u);
        assert!((v - want).abs() <= 1e-6 * want, "{what}: {v}, want {want}");
        assert_eq!(u.solid_count().unwrap(), 1, "{what}");
    };

    match union_all((0..4).map(cylinder).collect()) {
        Ok(u) => check("all at once", &u, want[3]),
        Err(e) => println!("all at once: refused: {e}"),
    }

    let mut so_far = cylinder(0);
    for (i, &volume_so_far) in want.iter().enumerate().skip(1) {
        match union_copies(&so_far, &cylinder(i)) {
            Ok(Some(u)) => so_far = u,
            Ok(None) => panic!("an empty union of two solids"),
            Err(e) => {
                println!("one at a time, {i}: refused: {e}");
                check("kept", &so_far, want[i - 1]);
                break;
            }
        }
        check("one at a time", &so_far, volume_so_far);
    }
}

#[test]
fn truly_empty_differences_and_intersections_are_not_refuted() {
    all_fixes();
    let inner = || make_box([1.0, 1.0, 1.0], [1.0, 1.0, 1.0]).unwrap();
    let outer = || make_box([0.0, 0.0, 0.0], [3.0, 3.0, 3.0]).unwrap();
    let apart = || make_box([5.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    assert!(boolean(inner(), outer(), BooleanOp::Subtract)
        .unwrap()
        .is_none());
    assert!(boolean(inner(), apart(), BooleanOp::Intersect)
        .unwrap()
        .is_none());
}

/// #15247's second cut as SolidCraft passed it: a plate already cut by one half of a 0.8 mm
/// outline wall around an arrow, less the other half, which meets the faces the first cut left.
/// It failed in the merge. The tool lies inside the plate, so the cut removes exactly its volume.
#[test]
fn a_traced_cut_meeting_an_earlier_cut_removes_its_tool() {
    all_fixes();
    let body = traced_operands("issue_15247_cut_arrow_outline");
    let want = body("target").volume(1e-11).unwrap() - body("tool").volume(1e-11).unwrap();
    let r = boolean(body("target"), body("tool"), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    one_valid_solid_of_volume(&r, [46, 132, 88], want, 1e-9);
}

/// #14599's cut as SolidCraft passed it: a 0.3 x 6 x 5 rib less a tool as long as the rib, whose
/// profile is the rib's top, its side x = -19.1 down to z = 2.5 and a round of radius 10.5667
/// tangent to that side at z = 2.5. The rib's side runs along the round's tangent line at the
/// front and lies 5.8e-10 inside the round at the back, where the two crossed 2.2e-4 apart; the
/// cut was not a solid. The tool lies inside the rib, so the cut removes exactly its volume and
/// leaves the rib's six faces with the round in place of its top.
#[test]
fn a_traced_cut_whose_round_is_tangent_to_a_thin_ribs_side_removes_its_tool() {
    all_fixes();
    let body = traced_operands("issue_14599_cut_flush_with_a_thin_rib");
    let want = body("target").volume(1e-11).unwrap() - body("tool").volume(1e-11).unwrap();
    let r = boolean(body("target"), body("tool"), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    one_valid_solid_of_volume(&r, [6, 12, 8], want, 1e-9);
    // the vertices are the rib's bottom corners, its top corners on the far side and the
    // round's tangent points at z = 2.5, none at the second crossing 1.1e-4 above them
    let (_, brep) = common::kernel_copy(&r);
    for &v in brep.vertex_list() {
        let z = solidcore::query::api_queries::vertex_get_point(&brep, v)
            .unwrap()
            .z;
        assert!(
            [0.0, 2.5, 5.0].iter().any(|h| (z - h).abs() < 1e-6),
            "a vertex at z = {z}"
        );
    }
}

/// #16935's intersect as SolidCraft passed it. Both bodies are a decagon of side 10, 10 tall, with
/// a 6 tall top tapered at 45°. The target has a 6 mm groove down the middle of each slope, its
/// edges rounded at 1 mm; the tool has the ten edges between the slopes rounded at 5 mm. Near the
/// top each 5 mm round's cylinder runs within the tolerance of a 1 mm round and the corner patch
/// beside it, so each of the twenty gaps it leaves in the intersection loop is closed along the
/// target's edge between them. Ten passes of one closure each left ten of them open, and the
/// first closure taken at a corner ran up the round's tangent line: the faces were classified
/// across the gaps, the intersect lost eight of the ten 5 mm rounds and said nothing.
///
/// The intersection is the target less the ten wedges between the tool's sharp edges and its
/// rounds, `V(sharp tool) - V(tool)`, plus what the target's 1 mm rounds and their corner
/// patches already took out of those wedges near the top: under 1e-3 (the wedges classified
/// against the target, column by column along the slopes' normals). Before, the intersect gave
/// 6.38 more: eight wedges kept.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_traced_intersect_keeps_every_5_mm_round_beside_the_grooves_1_mm_rounds() {
    all_fixes();
    let body = traced_operands("issue_16935_hip_rounds_over_groove_rounds");
    // the decagon's apothem and area, the top's apothem 6 less (45°), the frustum on the prism
    let apothem = 10.0 / (2.0 * det::tan(18_f64.to_radians()));
    let base = 10.0 * apothem * apothem * det::tan(18_f64.to_radians());
    let top = base * det::powi((apothem - 6.0) / apothem, 2);
    let sharp_tool = 10.0 * base + 6.0 / 3.0 * (base + top + (base * top).sqrt());
    let wedges = sharp_tool - body("tool").volume(1e-11).unwrap();
    let want = body("target").volume(1e-11).unwrap() - wedges;
    let r = boolean(body("target"), body("tool"), BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    // the target's 92 faces and the ten rounds
    assert_eq!(r.counts().unwrap(), [102, 320, 220]);
    let v = r.volume(1e-11).unwrap();
    assert!(
        v >= want && v <= want + 1e-3,
        "volume {v}, target less the wedges {want}"
    );
}

/// #14477's join as SolidCraft passed it: a 14 x 20 x 35 block with a 3.2 mm hole whose rim on
/// the y = -20 face is chamfered 0.5 mm, joined with that face extruded 10 mm (a slab with a
/// 4.2 mm hole, the chamfer's outer rim). The two touch on the face; the join is their sum.
#[test]
fn a_traced_join_onto_a_chamfered_holes_face_is_their_sum() {
    all_fixes();
    let body = traced_operands("issue_14477_join_over_chamfered_hole");
    // the block less the 1.6 hole and the chamfer's ring (Pappus), the slab less its 2.1 hole
    let block = 14.0 * 20.0 * 35.0 - PI * 1.6 * 1.6 * 20.0 - TAU * (1.6 + 0.5 / 3.0) * 0.125;
    let slab = 14.0 * 10.0 * 35.0 - PI * 2.1 * 2.1 * 10.0;
    let r = boolean(body("target"), body("tool"), BooleanOp::Union)
        .unwrap()
        .unwrap();
    one_valid_solid_of_volume(&r, [9, 19, 12], block + slab, 1e-9);
}

/// #17118's cut as SolidCraft passed it: the target of #16935 (its 1 mm groove rounds) less one
/// of the wedges between the plain decagon's sharp sloping edges and their 5 mm rounds. The
/// wedge's two faces are tangent at its knife edges, so within about 0.01 of them it is thinner
/// than the tolerance. Near the top, a vertex of the target where a groove round meets its corner
/// patch lies 0.0115 from a knife edge, on the wedge's plane and 1.3e-5 off its cylinder: the
/// round's edge on the plane and the patch's curve on the cylinder each imprinted a vertex for it
/// in the wedge, 2.4e-5 apart, and relating the target's vertex to the second failed with
/// "another entity is already related". Once the two are one vertex, a sliver of the round
/// between that vertex and the knife edge, within the tolerance of both of the wedge's faces,
/// was left to a ray and kept, so the result was not closed.
///
/// The cut removes the wedge less what the target's rounds and corner patches had already taken
/// out of it near the top: under 1e-4, a tenth of the 1e-3 bound for all ten wedges in the
/// intersect above.
#[test]
fn a_traced_cut_by_a_wedge_grazing_the_grooves_1_mm_rounds_removes_the_wedge() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    let want = body("target").volume(1e-11).unwrap() - body("tool").volume(1e-11).unwrap();
    let r = boolean(body("target"), body("tool"), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    // the target's 92 faces and the wedge's cylinder
    assert_eq!(r.counts().unwrap(), [93, 266, 175]);
    let v = r.volume(1e-11).unwrap();
    assert!(
        v >= want && v <= want + 1e-4,
        "volume {v}, target less the wedge {want}"
    );
}

/// #17118's cut repeated with all ten wedges, one at a time in the order SolidCraft cut them
/// (`wedge0` to `wedge9`), each cut on what the earlier ones left. The wedges are rotated copies,
/// but the faces are visited in a different order at each: where the sliver of a groove's round
/// in the wedge's thin edge first meets the wedge's plane before that plane is classified, the
/// two faces were not paired (they lie on surfaces of different kinds), the sliver was left to a
/// ray and kept: the fifth cut here, and the sixth wedge alone on the target, left bodies that
/// were not closed. The result is
/// the intersect above: the target less the ten wedges, plus what the target's rounds had already
/// taken out of them, under 1e-3.
#[test]
fn a_traced_cut_by_each_of_ten_wedges_in_turn_is_the_target_less_the_wedges() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    let mut r = body("target");
    let mut want = r.volume(1e-11).unwrap();
    for i in 0..10 {
        let wedge = body(&format!("wedge{i}"));
        want -= wedge.volume(1e-11).unwrap();
        r = boolean(r, wedge, BooleanOp::Subtract).unwrap().unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "after wedge {i}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "after wedge {i}");
    }
    // the target's 92 faces and the ten cylinders, as the intersect gives
    assert_eq!(r.counts().unwrap(), [102, 320, 220]);
    let v = r.volume(1e-11).unwrap();
    assert!(
        v >= want && v <= want + 1e-3,
        "volume {v}, target less the wedges {want}"
    );
}

/// The ten wedges of the test above joined to the target one at a time. Each wedge reaches out
/// of the target only where the target's groove rounds and corner patches dip below the slopes,
/// so each join adds the part the cut leaves behind, 6.8e-5. The sliver of a groove's round in
/// a wedge's thin edge lies on the wedge's plane within the tolerance; the plane is kept, so
/// the sliver goes. Classified as a coincident face the join keeps, it was kept beside the
/// plane, and the first join left a body that was not closed; the face count and the check below
/// catch that.
///
/// The volume bound is the precision of the volume of these traced bodies, not a tolerance on the
/// joins. The bodies' edges may end anywhere within the tolerance of their vertices: the sixth
/// wedge as traced (`wedge5`) has an arc on the top face that ends 4.5e-7 short of its vertex,
/// where `wedge0`'s ends on it. The join keeps that arc, so the result's top face is open by that
/// gap, and its integrated area is 2.1e-6 larger than in the first join (half the cross product of
/// the arc's end with the gap); the volume integration over the open loops then depends on the
/// point it is taken about. Moved 40 above the centre of the bounding box, where `Body::volume`
/// takes it, that point changes the target's own volume by 1.3e-4 and what the sixth join adds by
/// 1.8e-4. So nine joins add 7.3e-5 each, the sixth 1.0e-4 alone and 2.0e-4 after the other five,
/// and the bound allows 3e-5 a wedge. The test after this one checks each join's vertices
/// against the first join's, which the volume cannot do to better than that.
#[test]
fn a_traced_join_of_each_of_ten_wedges_in_turn_adds_what_lies_outside_the_target() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    let target = body("target").volume(1e-11).unwrap();
    // what the first wedge leaves when it is cut from the target: the part outside it
    let wedge = body("wedge0");
    let inside = target
        - boolean(body("target"), body("wedge0"), BooleanOp::Subtract)
            .unwrap()
            .unwrap()
            .volume(1e-11)
            .unwrap();
    let outside = wedge.volume(1e-11).unwrap() - inside;
    let mut r = body("target");
    for i in 0..10 {
        r = boolean(r, body(&format!("wedge{i}")), BooleanOp::Union)
            .unwrap()
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "after wedge {i}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "after wedge {i}");
    }
    // the target's 92 faces and two faces of each wedge, its cylinder and its plane's piece
    assert_eq!(r.counts().unwrap()[0], 112);
    let added = r.volume(1e-11).unwrap() - target;
    assert!(
        (added - 10.0 * outside).abs() <= 10.0 * 3e-5,
        "added {added}, ten times the part of a wedge outside the target {outside}"
    );
}

/// The ten wedges of the test above, each joined alone to the target. The wedges and the target
/// are ten turns of one part about the z axis, so each join, turned back by its wedge's multiple
/// of 36 degrees, must have the first join's counts and its vertices, each within 1e-6 (a tenth of
/// the tolerance) of one of the first join's and the other way round. This checks the geometry of
/// every join directly, where the volume bound above only measures it as precisely as the traced
/// bodies' open loops allow.
#[test]
#[allow(clippy::disallowed_methods)] // the test's comparison, not ops computing geometry
fn a_traced_join_of_each_wedge_alone_is_the_first_join_turned_into_place() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    let angle = |b: &Body| {
        let [x, y, _] = b.mass_properties(1e-11).unwrap().centroid;
        det::atan2(y, x)
    };
    let joined = |i: usize| {
        let wedge = body(&format!("wedge{i}"));
        let turn = angle(&wedge);
        let r = boolean(body("target"), wedge, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "wedge {i}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "wedge {i}");
        (r, turn)
    };
    // each vertex of the join, turned about z by `turn`
    let vertices = |r: &Body, turn: f64| -> Vec<[f64; 3]> {
        let (_, brep) = common::kernel_copy(r);
        let (s, c) = det::sin_cos(turn);
        brep.vertices()
            .ids()
            .map(|v| {
                let p = brep.vertex(v).unwrap().point;
                [c * p.x - s * p.y, s * p.x + c * p.y, p.z]
            })
            .collect()
    };
    let nearest = |p: &[f64; 3], set: &[[f64; 3]]| {
        set.iter()
            .map(|q| {
                (det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2) + det::powi(p[2] - q[2], 2))
                    .sqrt()
            })
            .fold(f64::INFINITY, f64::min)
    };
    let (first, first_turn) = joined(0);
    let counts = first.counts().unwrap();
    let want = vertices(&first, 0.0);
    for i in 1..10 {
        let (r, turn) = joined(i);
        assert_eq!(r.counts().unwrap(), counts, "wedge {i}");
        // the wedge's whole number of tenths of a turn from the first
        let steps = ((turn - first_turn) / (TAU / 10.0)).round();
        let got = vertices(&r, -steps * TAU / 10.0);
        for (a, b, which) in [
            (&got, &want, "of this join"),
            (&want, &got, "of the first join"),
        ] {
            for p in a {
                let d = nearest(p, b);
                assert!(
                    d <= 1e-6,
                    "wedge {i}: a vertex {which} at {p:?} is {d} from the other"
                );
            }
        }
    }
}

/// The ten wedges joined to the target one at a time, compared with each joined alone. Each
/// wedge changes the target only near itself, so the vertices of the joint result are the
/// target's, less those each join alone removed and plus those each join alone added, and the
/// same holds for the midpoints of the edges. Every point must be within 1e-6 (a tenth of the
/// tolerance) of one expected and the other way round, which checks the faces' trims in the
/// sequential result without its volume.
#[test]
#[allow(clippy::disallowed_methods)] // the test's comparison, not ops computing geometry
fn a_traced_join_of_the_ten_wedges_in_turn_has_the_vertices_and_edges_of_each_join_alone() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    // the body's vertices, then the midpoints of its edges
    let points = |r: &Body| -> [Vec<[f64; 3]>; 2] {
        let (k, brep) = common::kernel_copy(r);
        let vertices = brep
            .vertices()
            .ids()
            .map(|v| {
                let p = brep.vertex(v).unwrap().point;
                [p.x, p.y, p.z]
            })
            .collect();
        let midpoints = brep
            .edges()
            .ids()
            .filter_map(|e| {
                let edge = brep.edge(e).unwrap();
                let p = edge
                    .curve
                    .as_ref()?
                    .evaluate_point(&k, edge.interval.evaluate(0.5))
                    .unwrap();
                Some([p.x, p.y, p.z])
            })
            .collect();
        [vertices, midpoints]
    };
    let near = |p: &[f64; 3], set: &[[f64; 3]]| {
        set.iter().any(|q| {
            (det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2) + det::powi(p[2] - q[2], 2))
                .sqrt()
                <= 1e-6
        })
    };
    let target = points(&body("target"));
    let mut want = target.clone();
    let mut r = body("target");
    for i in 0..10 {
        let wedge = || body(&format!("wedge{i}"));
        let alone = points(
            &boolean(body("target"), wedge(), BooleanOp::Union)
                .unwrap()
                .unwrap(),
        );
        for kind in 0..2 {
            let removed: Vec<_> = target[kind]
                .iter()
                .filter(|p| !near(p, &alone[kind]))
                .copied()
                .collect();
            want[kind].retain(|p| !near(p, &removed));
            want[kind].extend(alone[kind].iter().filter(|p| !near(p, &target[kind])));
        }
        r = boolean(r, wedge(), BooleanOp::Union).unwrap().unwrap();
    }
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = points(&r);
    for (kind, name) in [(0, "vertex"), (1, "edge midpoint")] {
        assert_eq!(got[kind].len(), want[kind].len(), "{name}s");
        for (a, b, which) in [
            (&got[kind], &want[kind], "of the result is not expected"),
            (&want[kind], &got[kind], "expected is not in the result"),
        ] {
            for p in a {
                assert!(near(p, b), "a {name} {which}: {p:?}");
            }
        }
    }
}

/// The ten wedges joined to the target one at a time, checked against the operands alone, with
/// nothing taken from a join. The boundary of a union lies on the boundaries of its operands and
/// inside none of them. So every point sampled from the result, nine along each edge's curve and
/// one on each face (the face's point closest to the centroid of its area), must classify on the
/// boundary of the target or of a wedge, and inside none of the eleven. A face kept on the wrong
/// surface, a trim curve that leaves its surfaces, or a piece kept where another operand covers it
/// fails this, whatever the volume and the counts say.
#[test]
#[allow(clippy::disallowed_methods)] // sampling the result to check it, not ops computing geometry
fn a_traced_join_of_the_ten_wedges_in_turn_lies_on_its_operands_and_inside_none() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    let operands: Vec<(String, Body)> = std::iter::once("target".to_string())
        .chain((0..10).map(|i| format!("wedge{i}")))
        .map(|name| {
            let b = body(&name);
            (name, b)
        })
        .collect();
    let mut r = body("target");
    for i in 0..10 {
        r = boolean(r, body(&format!("wedge{i}")), BooleanOp::Union)
            .unwrap()
            .unwrap();
    }
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);

    // nine points along each edge's curve, over its interval
    let (k, brep) = common::kernel_copy(&r);
    let mut points: Vec<([f64; 3], String)> = Vec::new();
    for e in brep.edges().ids() {
        let edge = brep.edge(e).unwrap();
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        for j in 1..10 {
            let p = curve
                .evaluate_point(&k, edge.interval.evaluate(f64::from(j) / 10.0))
                .unwrap();
            points.push(([p.x, p.y, p.z], format!("edge {e:?} at {j}/10")));
        }
    }
    // one point on each face: its point closest to the centroid of its area
    let (record, order) = r.to_record().unwrap();
    for f in 0..record.faces.len() {
        let c = r.face_centroid(&order, f, 1e-6).unwrap().centroid;
        let on = r
            .closest_to_point(&order, &[f], &[], c)
            .unwrap()
            .unwrap()
            .to;
        points.push((on, format!("face {f}")));
    }
    assert!(points.len() > 1000, "{} points", points.len());

    let classes: Vec<Vec<PointClass>> = operands
        .iter()
        .map(|(_, b)| {
            b.classify_points(&points.iter().map(|(p, _)| *p).collect::<Vec<_>>())
                .unwrap()
                .into_iter()
                .map(Result::unwrap)
                .collect()
        })
        .collect();
    for (n, (p, from)) in points.iter().enumerate() {
        let inside: Vec<_> = operands
            .iter()
            .zip(&classes)
            .filter(|(_, c)| c[n] == PointClass::Inside)
            .map(|((name, _), _)| name.as_str())
            .collect();
        assert!(inside.is_empty(), "{from} at {p:?} is inside {inside:?}");
        assert!(
            classes.iter().any(|c| c[n] == PointClass::OnBoundary),
            "{from} at {p:?} is on no operand's boundary"
        );
    }
}

/// #21931: #17118's cut the other way round, each of the ten wedges less the target. A wedge
/// reaches out of the target only where the target's groove rounds dip below its slopes near the
/// top, so what is left is the wedge less its part inside the target, which the intersect of the
/// target with the wedge gives. The sliver of a groove's round in the wedge's thin edge lies within
/// the tolerance of the wedge's plane, which the cut keeps (it lies outside the target), so the
/// sliver must be kept to close the leftover beside it. Deleted, the result was open; kept, it was
/// made in the wedge's outside, so no face split the wedge's inside and the result had no solid
/// region. Both came back as "not a closed solid".
///
/// The leftover is two pieces, at the two groove rounds the wedge's round passes into, each of
/// three faces of the wedge and two of the target's round (the sliver one of them): 5 faces,
/// 9 edges and 6 vertices (6 - 9 + 5 = 2). The cut
/// and the intersect split the wedge along the same faces of the target, the sliver among them
/// (the film between the sliver and the wedge's plane goes with the cut), so their volumes add
/// up to the wedge's exactly. The bound is the accuracy the integration is asked for, 1e-11 of
/// each volume, about 1.6e-11 over the wedge and the intersect, with a margin: 1e-10, against a
/// leftover of 6.7e-5.
#[test]
fn each_traced_wedge_less_the_grooved_target_leaves_the_part_of_the_wedge_outside_it() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    for i in 0..10 {
        let w = format!("wedge{i}");
        let inside = boolean(body("target"), body(&w), BooleanOp::Intersect)
            .unwrap()
            .unwrap()
            .volume(1e-11)
            .unwrap();
        let want = body(&w).volume(1e-11).unwrap() - inside;
        let r = boolean(body(&w), body("target"), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{w}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 2, "{w}");
        assert_eq!(r.counts().unwrap(), [10, 18, 12], "{w}");
        let v = r.volume(1e-11).unwrap();
        assert!(
            (v - want).abs() <= 1e-10,
            "{w}: volume {v}, the wedge less its part inside the target {want}"
        );
    }
}

/// #21931: the intersect of each of the ten wedges with the target, the wedge first, is the
/// intersect the other way round, which builds. The same sliver of a groove's round, kept here
/// as the copy of the wedge's plane, was made in the wedge's outside, so the faces of the target
/// that bound the intersect split no region of the wedge and the result had no solid region.
/// Both orders keep the same faces, so the counts agree and the volumes differ by no more than
/// ten times the accuracy the integration is asked for.
#[test]
fn each_traced_wedge_intersected_with_the_grooved_target_is_the_intersect_either_way_round() {
    all_fixes();
    let body = traced_operands("issue_17118_wedge_cut_over_groove_rounds");
    for i in 0..10 {
        let w = format!("wedge{i}");
        let want = boolean(body("target"), body(&w), BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let r = boolean(body(&w), body("target"), BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{w}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "{w}");
        assert_eq!(r.counts().unwrap(), want.counts().unwrap(), "{w}");
        let (v, u) = (r.volume(1e-11).unwrap(), want.volume(1e-11).unwrap());
        assert!(
            (v - u).abs() <= 1e-10,
            "{w}: volume {v}, the other way round {u}"
        );
    }
}

/// A 10 mm cube with the vertical edge at x = 0, y = 0 rounded to radius 2.
fn filleted_cube() -> Body {
    let block = make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap();
    let edge = common::edge_at(&block, [0.0, 0.0, 5.0]);
    blend(&block, Blend::Round, &[edge], &[2.0], &[], Corners::Filled).unwrap();
    block
}

/// A 6 x 10 x 5 slab through the cube's front, its near face `dx` past the fillet spring at x = 2.
fn slab_past_spring(dx: f64) -> Body {
    make_box([2.0 + dx, -5.0, 0.0], [6.0, 10.0, 5.0]).unwrap()
}

/// Every vertex under the intersection tolerance of each of its faces, none wider than `max_tol`.
fn vertex_gaps_within_xsect(body: &Body, max_tol: f64) {
    let (k, mut brep) = common::kernel_copy(body);
    let xsect = corner::xsect_tol_3d_of_brep(&k, &brep);
    for v in brep.vertices().ids().collect::<Vec<_>>() {
        let (_, gap, _) = corner::is_within_xsect_tol_3d_of_faces(&k, &mut brep, v, true).unwrap();
        assert!(gap < xsect, "vertex gap {gap} vs {xsect}");
        let tol = brep.vertex(v).unwrap().tolerance;
        assert!(tol <= max_tol, "vertex tolerance {tol}");
    }
}

/// #16532: a slab whose near face is `dx` past a fillet spring. The cube less one rounded edge is
/// `960 + 10 PI`; the overlap is the slab's 6 by 5 section over the 5 mm both bodies share, 150
/// (the offset keeps both of the slab's x faces inside the cube). The result must check valid and
/// no vertex may grow past 5e-5.
///
/// The volume bound is derived from the move. The join places the vertex between the round and
/// the slab face within `dx` of the slab face (the round meets the flat face at x = 2, the slab
/// face stands at x = 2 + dx), so the notch's near face is displaced by at most `dx`, and
/// displacing a face by `d` changes the volume by at most `d` times its area. That face is the
/// slab's x face inside the cube: `width` (the slab's y extent -5..5 cut to the cube's 0..10,
/// so 5) by `height` (z 0..5, so 5). The bound is that, plus the file's `near` tolerance for the
/// volume integral itself.
fn slab_past_spring_case(dx: f64, op: BooleanOp) {
    all_fixes();
    let block = filleted_cube();
    let report = block.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let fillet = 960.0 + 10.0 * PI;
    let expected = match op {
        BooleanOp::Union => fillet + 300.0 - 150.0,
        BooleanOp::Subtract => fillet - 150.0,
        BooleanOp::Intersect => 150.0,
    };
    let built = boolean(filleted_cube(), slab_past_spring(dx), op);
    assert!(built.is_ok(), "{op:?} dx {dx}: {:?}", built.as_ref().err());
    let result = built.ok().flatten();
    assert!(result.is_some(), "{op:?} dx {dx}: the boolean left no body");
    let result = result.unwrap();
    let report = result.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{op:?} dx {dx}: {}", report.text);
    let got = volume(&result);
    let (width, height) = (5.0, 5.0);
    let moved_volume = dx * width * height;
    assert!(
        near(got, expected) || (got - expected).abs() <= moved_volume + 1e-7 * expected.abs(),
        "{op:?} dx {dx}: {got} vs {expected}, bound {moved_volume}"
    );
    vertex_gaps_within_xsect(&result, 5e-5 + 1e-12);
}

macro_rules! slab_past_spring_cases {
    ($($name:ident: $dx:expr, $op:ident;)*) => {$(
        #[test]
        fn $name() {
            slab_past_spring_case($dx, BooleanOp::$op);
        }
    )*};
}

slab_past_spring_cases! {
    issue_16532_union_slab_on_the_spring: 0.0, Union;
    issue_16532_union_slab_2e5_past_the_spring: 2e-5, Union;
    issue_16532_union_slab_2_5e5_past_the_spring: 2.5e-5, Union;
    issue_16532_subtract_slab_on_the_spring: 0.0, Subtract;
    issue_16532_subtract_slab_2e5_past_the_spring: 2e-5, Subtract;
    issue_16532_subtract_slab_2_5e5_past_the_spring: 2.5e-5, Subtract;
    issue_16532_intersect_slab_on_the_spring: 0.0, Intersect;
    issue_16532_intersect_slab_2e5_past_the_spring: 2e-5, Intersect;
    issue_16532_intersect_slab_2_5e5_past_the_spring: 2.5e-5, Intersect;
}

/// A rectangle `size` from the origin at height `z`, as four lines.
fn rectangle_at(z: f64, size: [f64; 2]) -> Vec<Curve> {
    let [w, h] = size;
    let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
    (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            Curve::Line {
                start: [a[0], a[1], z],
                end: [b[0], b[1], z],
            }
        })
        .collect()
}

/// #17285: a 40 x 30 x 6 plate with a 4 mm hole at (10, 10) cut through it, joined to a 10 mm
/// plate on its top whose outline is the same rectangle and the same hole, drawn as two half
/// arcs split at `split` degrees and joined into one circle clockwise from +X, as SolidCraft
/// sweeps a circle drawn in pieces. The two bores' rims at z = 6 are one circle run opposite
/// ways. The join's face of the top bore took the trim of its rim from the top plate's own
/// rim, which the points at its ends and middle (the same either way round) took for a copy of
/// the bottom bore's rim: the trim ran backwards along the use, the loop jumped a period on the
/// cylinder (SMLib's UVEdge/UVEdge gap) and the two bores stayed two faces. The join is the 40 x
/// 30 x 16 block less the hole, its bores one face: 7 faces, 15 edges, 10 vertices.
fn join_on_a_holed_plate(split: f64) -> Body {
    let hole = extrude(
        &[Curve::Arc {
            center: [10.0, 10.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 2.0,
            start: 0.0,
            end: TAU,
        }],
        [0.0, 0.0, 1.0],
        6.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let plate = extrude(
        &rectangle_at(0.0, [40.0, 30.0]),
        [0.0, 0.0, 1.0],
        6.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let holed = boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap();
    let a = split * PI / 180.0;
    let half = |start: f64| Curve::Arc {
        center: [10.0, 10.0, 6.0],
        axis: [0.0, 0.0, -1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 2.0,
        start,
        end: start + PI,
    };
    let circle = join_arcs(
        &[half(-a), half(-a - PI)],
        Join::ClosedAtFrameStart,
        zone_tolerance().unwrap(),
    )
    .unwrap();
    let mut outline = rectangle_at(6.0, [40.0, 30.0]);
    outline.push(circle);
    let top = extrude(
        &outline,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    boolean(holed, top, BooleanOp::Union).unwrap().unwrap()
}

#[test]
fn a_join_whose_hole_lines_up_with_a_bore_run_the_other_way_is_one_bore() {
    all_fixes();
    let want = 40.0 * 30.0 * 16.0 - PI * 4.0 * 16.0;
    for split in [0.0, 60.0, 135.0] {
        one_valid_solid_of_volume(&join_on_a_holed_plate(split), [7, 15, 10], want, 1e-9);
    }
}

/// A counter-clockwise arc from `a` to `b` about `c`, of radius |a − c|.
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn arc_through(a: Vec2, b: Vec2, c: Vec2) -> Seg2 {
    let start = det::atan2(a.y - c.y, a.x - c.x);
    let mut end = det::atan2(b.y - c.y, b.x - c.x);
    while end <= start {
        end += TAU;
    }
    Seg2::Arc {
        center: c,
        radius: (det::powi(a.x - c.x, 2) + det::powi(a.y - c.y, 2)).sqrt(),
        start,
        sweep: end - start,
    }
}

/// `l` run the other way round.
fn reversed(l: Loop2) -> Loop2 {
    let segs = l.segs.into_iter().rev().map(|s| match s {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center,
            radius,
            start: start + sweep,
            sweep: -sweep,
        },
        s => s,
    });
    Loop2 {
        segs: segs.collect(),
    }
}

/// The two bodies of tangency-labs/solidcraft#11749. A half pipe along x from -40 to 40: the
/// region 23 ≤ r ≤ 25, z ≥ 0 of the YZ plane, closed by two half discs below z = 0 whose centres
/// sit at (±24, -0.005) (the sketch's numbers), so their radius is 1.0000125 and they bulge
/// 1.25e-5 past y = ±25. And a ring from z = -h to h: an 84 × 54 rectangle less a rounded
/// rectangle, its sides y = ±25 and x = ±40 joined by corner arcs of radius 24 about (±16, ±1).
fn half_pipe_and_ring(h: f64) -> (Body, Body) {
    let v = Vec2::new;
    let dz = -0.005_000_000_000_023_874;
    let inner = reversed(Loop2 {
        segs: vec![arc_through(v(23.0, 0.0), v(-23.0, 0.0), v(0.0, 0.0))],
    });
    let pipe = Loop2 {
        segs: [
            vec![
                arc_through(v(25.0, 0.0), v(-25.0, 0.0), v(0.0, 0.0)),
                arc_through(v(-25.0, 0.0), v(-23.0, 0.0), v(-24.0, dz)),
            ],
            inner.segs,
            vec![arc_through(v(23.0, 0.0), v(25.0, 0.0), v(24.0, dz))],
        ]
        .concat(),
    };
    let pipe = Region2 {
        outer: pipe,
        holes: vec![],
    };
    let arc = |c: Vec2, start: f64| Seg2::Arc {
        center: c,
        radius: 24.0,
        start,
        sweep: PI / 2.0,
    };
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let hole = Loop2 {
        segs: vec![
            line(v(-16.0, -25.0), v(16.0, -25.0)),
            arc(v(16.0, -1.0), -PI / 2.0),
            line(v(40.0, -1.0), v(40.0, 1.0)),
            arc(v(16.0, 1.0), 0.0),
            line(v(16.0, 25.0), v(-16.0, 25.0)),
            arc(v(-16.0, 1.0), PI / 2.0),
            line(v(-40.0, 1.0), v(-40.0, -1.0)),
            arc(v(-16.0, -1.0), PI),
        ],
    };
    let ring = Region2 {
        outer: Loop2::polygon(&[
            v(-42.0, -27.0),
            v(42.0, -27.0),
            v(42.0, 27.0),
            v(-42.0, 27.0),
        ]),
        holes: vec![reversed(hole)],
    };
    (
        extrude_planar_regions(&Plane::YZ, &[pipe], -40.0, 40.0).unwrap(),
        extrude_planar_regions(&Plane::XY, &[ring], -h, h).unwrap(),
    )
}

/// A symmetric cut through the half pipe gives the same body for every length past the pipe
/// (tangency-labs/solidcraft#11749). At each corner (±16, ±25, 0) the ring's corner cylinder
/// only touches a cap: along x the cap is straight and the corner cylinder curves away from it.
/// A longer ring once read one of those touches as a 5e-4 crossing curve, which split the
/// pipe's edge there and kept that corner of the pipe whole (+575.19 mm³ and one face less per
/// corner: 9 faces at h = 36.75, 8 at 250).
#[test]
fn a_symmetric_cut_through_a_half_pipe_is_the_same_for_every_length_past_it() {
    all_fixes();
    for h in [30.0, 36.65, 36.75, 50.0, 250.0] {
        let (pipe, ring) = half_pipe_and_ring(h);
        let cut = boolean(pipe, ring, BooleanOp::Subtract).unwrap().unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "h {h}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1, "h {h}");
        assert_eq!(cut.counts().unwrap(), [10, 28, 20], "h {h}");
        assert!(
            near(volume(&cut), 10_015.883_451_427),
            "h {h}: {}",
            volume(&cut)
        );
    }
}

/// A 6 deep, 11 high slab whose long wall lies in the plane of the wall of #17595's join,
/// moved `shift` into the slab (at 0 it is that wall), from `from` to `to` along the wall's
/// 120 long line, standing on z = `z0`.
fn slab_on_the_join_wall(from: f64, to: f64, shift: f64, z0: f64) -> Body {
    let start = [-77.110_635_008_193_54, 233.891_523_985_808_33];
    let end = [-137.110_634_991_806_45, 129.968_476_014_191_62];
    let inward = [0.866_025_403_784_438_6, -0.5];
    let at = |along: f64, deep: f64| {
        [
            start[0] + along / 120.0 * (end[0] - start[0]) + deep * inward[0],
            start[1] + along / 120.0 * (end[1] - start[1]) + deep * inward[1],
            z0,
        ]
    };
    let corners = [
        at(from, shift),
        at(to, shift),
        at(to, shift + 6.0),
        at(from, shift + 6.0),
    ];
    let profile: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect();
    extrude(
        &profile,
        [0.0, 0.0, 1.0],
        11.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// The union of `corner` and `slab` (and of `slab` and `corner` with `either_order`) is one
/// valid solid of `counts`, on the default kernel and with every fix on, whose volume is the
/// two less what they share (as the default kernel intersects them), within `rel`.
fn joins_as_both_less_the_shared(
    corner: &dyn Fn() -> Body,
    slab: &dyn Fn() -> Body,
    either_order: bool,
    counts: [usize; 3],
    rel: f64,
) {
    let no_fixes: &[&str] = &[];
    session::set_thread_fixes(no_fixes.iter().copied()).unwrap();
    let shared = boolean(corner(), slab(), BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let both = corner().volume(1e-11).unwrap() + slab().volume(1e-11).unwrap()
        - shared.volume(1e-11).unwrap();
    for fixes in [no_fixes, solidcore::kernel::UpstreamFixes::NAMES] {
        session::set_thread_fixes(fixes.iter().copied()).unwrap();
        let joined = boolean(corner(), slab(), BooleanOp::Union)
            .unwrap()
            .unwrap();
        one_valid_solid_of_volume(&joined, counts, both, rel);
        if either_order {
            let joined = boolean(slab(), corner(), BooleanOp::Union)
                .unwrap()
                .unwrap();
            one_valid_solid_of_volume(&joined, counts, both, rel);
        }
    }
}

/// #17595: a block joined onto an imported part came back as the part alone. In the part two
/// spline faces meet in an edge of tolerance 4.0e-3, which the join's wall crosses at 1.3° to
/// 1.8° (measured there). Each face's curve ends where its own surface meets the wall, so the
/// two ends lie 0.057 apart along the edge; they were two vertices and the intersection loop
/// stayed open between them. The fixture is a 3 mm cube of the part around that crossing
/// (`data/issue_17595_imported_corner.smb`: 9 faces, 13.57 mm³; the edge's tolerance there is
/// 9.1e-3). The wall's face was not cut through, the flood crossed the gap, and every face of
/// the slab was taken for inside the corner: the union was the corner alone (11 faces,
/// 13.57 mm³, the slab's 792 missing). The same with the wall 0.05 out. The two ends are one
/// crossing of the edge with the wall: the union is the corner and the slab less what they
/// share. (The edge's tolerance over the cube's 3 x 3 section lets two results differ by
/// 0.08, 1e-4 of the volume; measured 0.0085 at most.)
///
/// With the slab first the same two unions are refused on this cube as not a solid (the
/// part itself joins in either order): open, and not asserted here.
///
/// A wall that misses the edge is untouched: 1 mm in, the same sum in either order; 1 mm out
/// the slab holds the corner and the union is the slab, 12 x 6 x 11.
#[test]
fn a_join_whose_wall_crosses_a_loose_spline_edge_at_a_shallow_angle_keeps_the_tool() {
    let corner = || {
        Body::from_smb(
            include_bytes!("data/issue_17595_imported_corner.smb").to_vec(),
            false,
        )
        .unwrap()
    };
    assert_eq!(corner().counts().unwrap(), [9, 20, 13]);
    for (shift, either_order, counts) in [
        (0.0, false, [10, 21, 14]),
        (-0.05, false, [10, 21, 14]),
        (1.0, true, [15, 35, 23]),
    ] {
        let slab = || slab_on_the_join_wall(80.35, 92.35, shift, -46.0);
        joins_as_both_less_the_shared(&corner, &slab, either_order, counts, 1e-4);
    }
    let slab = boolean(
        corner(),
        slab_on_the_join_wall(80.35, 92.35, -1.0, -46.0),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    one_valid_solid_of_volume(&slab, [6, 12, 8], 12.0 * 6.0 * 11.0, 1e-8);
}

/// #17595, the same join farther along its wall, where the wall leaves a spline face through
/// an edge whose curve lies 3.3e-3 outside the face's surface, past the edge's tolerance of
/// 2.8e-3 (as the STEP import left it; the fixture is a 3 mm cube of the part there, 7 faces,
/// with that edge's tolerance:
/// `data/issue_17595_imported_edge_off_its_face.record.json`). The wall's curve on the face
/// ends on the surface's natural boundary, 3.3e-3 from the edge's curve, where the curve/edge
/// intersection finds no crossing: the end was taken for a point inside the face, became a
/// vertex 8.8e-3 short of the one where the next face's curve starts on the edge, and the
/// intersection loop stayed open between the two. The face's trims put that end on the edge.
/// The union, in either order, is the corner and the slab less what they share (within 1e-4
/// of the volume, as above; measured 0.0098 of 799).
#[test]
fn a_join_past_an_imported_edge_that_lies_off_its_face_keeps_the_tool() {
    let record: Record = serde_json::from_str(include_str!(
        "data/issue_17595_imported_edge_off_its_face.record.json"
    ))
    .unwrap();
    let corner = || Body::from_record(&record, true).unwrap().0;
    let slab = || slab_on_the_join_wall(49.8, 61.8, 0.0, -50.0);
    assert_eq!(corner().counts().unwrap(), [7, 15, 10]);
    joins_as_both_less_the_shared(&corner, &slab, true, [12, 27, 18], 1e-4);
    // The check excuses the slab's join its two wide vertices, so it keeps the slab's tolerance.
    let joined = boolean(slab(), corner(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    assert_eq!(joined.tolerance().unwrap(), slab().tolerance().unwrap());
}

/// `b` written to a record and read back, as the app hands its operands to the kernel.
fn through_record(b: &Body) -> Body {
    Body::from_record(&b.to_record().unwrap().0, true)
        .unwrap()
        .0
}

/// #17596: a block with a bore of radius 149 up to z = 100 and one of radius 143 on through the
/// top, the bore's ceiling edge rounded 2 mm, less a cylinder of radius 155 up to z = 100. The
/// tool's top merges with the ceiling, an annulus with the 143 bore as its inner loop, and the
/// merge turns the surviving face over: the inner loop must move onto the face use that keeps its
/// side. It landed on the other one, and the result was refused as no solid (in the app: "Face
/// Loop has bad orientation", "Edgeuses share same region"). The round lies inside the tool (r 147
/// to 149, z 98 to 100), so the result is the block less the r 155 cylinder up to z = 100 and the
/// r 143 one above it: 400 · 400 · 108 − π (155² · 100 + 143² · 8).
#[test]
fn a_cylinder_cut_flush_with_a_rounded_bore_ceiling_is_one_valid_solid() {
    all_fixes();
    let block = make_box([-200.0, -200.0, 0.0], [400.0, 400.0, 108.0]).unwrap();
    let bore = solidcore_ops::make_cylinder([0.0, 0.0, -1.0], 149.0, 101.0).unwrap();
    let block = boolean(block, bore, BooleanOp::Subtract).unwrap().unwrap();
    let upper = solidcore_ops::make_cylinder([0.0, 0.0, 99.0], 143.0, 10.0).unwrap();
    let block = boolean(block, upper, BooleanOp::Subtract).unwrap().unwrap();
    let ceiling = common::edge_at(&block, [0.0, 149.0, 100.0]);
    blend(
        &block,
        Blend::Round,
        &[ceiling],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(block.check(CheckLevel::All).unwrap().is_valid());
    let tool = solidcore_ops::make_cylinder([0.0, 0.0, -11.0], 155.0, 111.0).unwrap();
    let r = boolean(
        through_record(&block),
        through_record(&tool),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let want = 400.0 * 400.0 * 108.0 - PI * (155.0 * 155.0 * 100.0 + 143.0 * 143.0 * 8.0);
    one_valid_solid_of_volume(&r, [9, 18, 12], want, 1e-9);
}

/// The closed drum of #16133: radius 105.5, 82 tall, walls 3 thick all round (a void of radius
/// 102.5 from z = 3 to 79), a radius 9 hole through its axis.
fn drum_with_a_hole() -> Body {
    let drum = solidcore_ops::make_cylinder([0.0; 3], 105.5, 82.0).unwrap();
    let void = solidcore_ops::make_cylinder([0.0, 0.0, 3.0], 102.5, 76.0).unwrap();
    let drum = boolean(drum, void, BooleanOp::Subtract).unwrap().unwrap();
    let hole = solidcore_ops::make_cylinder([0.0, 0.0, -1.0], 9.0, 97.0).unwrap();
    boolean(drum, hole, BooleanOp::Subtract).unwrap().unwrap()
}

/// #16133: Split Body keeps what lies on each side of a plane by intersecting with a box whose
/// face lies in it, here the plane of the drum's void ceiling, z = 79. Above it, the box's bottom
/// merges with the ceiling, an annulus whose inner loop is the hole, and the merge turns the
/// surviving face over: the hole's loop must move onto the face use that keeps its side. It
/// landed on the other one and the part was refused as no solid (in the app: "Face Loop has bad
/// orientation", "Edgeuses share same region"). Operands go through the record as the app's do.
/// Below: π (105.5² · 79 − 102.5² · 76 − 9² · 3); above, the 3 mm lid: π (105.5² − 9²) · 3.
#[test]
fn a_drum_cut_on_its_void_ceiling_with_a_hole_through_both_is_two_valid_solids() {
    all_fixes();
    let drum = drum_with_a_hole();
    assert!(drum.check(CheckLevel::All).unwrap().is_valid());
    let below = make_box([-200.0, -200.0, -10.0], [400.0, 400.0, 89.0]).unwrap();
    let above = make_box([-200.0, -200.0, 79.0], [400.0, 400.0, 20.0]).unwrap();
    for (tool, counts, want) in [
        (
            below,
            [6, 9, 6],
            PI * (105.5 * 105.5 * 79.0 - 102.5 * 102.5 * 76.0 - 9.0 * 9.0 * 3.0),
        ),
        (above, [4, 6, 4], PI * (105.5 * 105.5 - 9.0 * 9.0) * 3.0),
    ] {
        let r = boolean(
            through_record(&drum_with_a_hole()),
            through_record(&tool),
            BooleanOp::Intersect,
        )
        .unwrap()
        .unwrap();
        one_valid_solid_of_volume(&r, counts, want, 1e-9);
    }
}

/// #18064's bin: a 168 x 252 x 35 block with a pocket from z = 7 up, its walls x = 2.85 and
/// 165.15, y = 2.85 and 249.15, its corners rounds of radius 1.15 about (4, 4), (4, 248),
/// (164, 4) and (164, 248).
fn pocketed_bin() -> Body {
    let (x0, x1, y0, y1, r, z) = (2.85, 165.15, 2.85, 249.15, 1.15, 7.0);
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], z],
        end: [b[0], b[1], z],
    };
    let round = |c: [f64; 2], start: f64| Curve::Arc {
        center: [c[0], c[1], z],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start,
        end: start + PI / 2.0,
    };
    let outline = [
        line([x0 + r, y0], [x1 - r, y0]),
        round([x1 - r, y0 + r], -PI / 2.0),
        line([x1, y0 + r], [x1, y1 - r]),
        round([x1 - r, y1 - r], 0.0),
        line([x1 - r, y1], [x0 + r, y1]),
        round([x0 + r, y1 - r], PI / 2.0),
        line([x0, y1 - r], [x0, y0 + r]),
        round([x0 + r, y0 + r], PI),
    ];
    let pocket = extrude(
        &outline,
        [0.0, 0.0, 1.0],
        35.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let block = make_box([0.0, 0.0, 0.0], [168.0, 252.0, 35.0]).unwrap();
    boolean(block, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The top of #18064's insert: the quadratic spline from (y, z) = (2.85, 28) through the
/// control point (`ym`, 7) to (249.15, 7), tangent there to the pocket's floor z = 7, as
/// (y, height above the floor, dy/dt) at `t`. The issue's insert has `ym` = 200.
fn insert_top(ym: f64, t: f64) -> [f64; 3] {
    let (y0, y1) = (2.85, 249.15);
    let u = 1.0 - t;
    let y = u * u * y0 + 2.0 * t * u * ym + t * t * y1;
    let dy = 2.0 * (1.0 - t) * (ym - y0) + 2.0 * t * (y1 - ym);
    [y, 21.0 * u * u, dy]
}

/// The parameter of `insert_top` at `y`.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing it
fn insert_top_at(ym: f64, y: f64) -> f64 {
    let (y0, y1) = (2.85_f64, 249.15_f64);
    let (a, b, c) = (y0 - 2.0 * ym + y1, 2.0 * (ym - y0), y0 - y);
    (-b + (b * b - 4.0 * a * c).sqrt()) / (2.0 * a)
}

/// #18064's insert against the pocket's wall x = 2.85: a prism along y from 2.85 to 249.15
/// whose section is the quadrilateral of the wall from z = 7 to 28, the floor out to
/// x = 26.868841 and a side up to x = 9.247749 at z = 28, cut through along x by the region
/// above `insert_top` with the control point at `ym`. Its top meets the floor tangentially
/// along the line y = 249.15, which touches the corner round there at its end.
fn insert_flush_with_a_wall(ym: f64) -> Body {
    let (f, top) = (7.0, 28.0);
    let q = [[2.85, f], [26.868841, f], [9.247749, top], [2.85, top]];
    let section: Vec<Curve> = (0..4)
        .map(|i| {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            Curve::Line {
                start: [a[0], 2.85, a[1]],
                end: [b[0], 2.85, b[1]],
            }
        })
        .collect();
    let prism = extrude(
        &section,
        [0.0, 1.0, 0.0],
        246.3,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let x = -5.0;
    let above = [
        Curve::Nurbs {
            degree: 2,
            points: vec![[x, 2.85, top, 1.0], [x, ym, f, 1.0], [x, 249.15, f, 1.0]],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        },
        Curve::Line {
            start: [x, 249.15, f],
            end: [x, 249.15, top],
        },
        Curve::Line {
            start: [x, 249.15, top],
            end: [x, 2.85, top],
        },
    ];
    let cut = extrude(
        &above,
        [1.0, 0.0, 0.0],
        200.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    boolean(prism, cut, BooleanOp::Subtract).unwrap().unwrap()
}

/// `f` integrated over [a, b] by Simpson's rule on `n` (even) intervals.
fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: u32) -> f64 {
    let h = (b - a) / f64::from(n);
    let inner: f64 = (1..n)
        .map(|i| f(a + f64::from(i) * h) * if i % 2 == 1 { 4.0 } else { 2.0 })
        .sum();
    (f(a) + f(b) + inner) * h / 3.0
}

/// #18064: a Gridfinity bin's insert joined into it, flush with the pocket's wall x = 2.85,
/// its floor and its end walls, its spline top meeting the floor tangentially along the far
/// wall y = 249.15. That line is tangent to the corner round about (4, 248) at its end
/// (4, 249.15), and the curve where the top crosses the round runs within 1e-10 of the
/// round's floor edge for 0.027 before it ends there, touching it to fourth order. The
/// curve/edge intersection took the last 0.027 for a coincident stretch (both its ends
/// within the scaled zero) and split the curve there, which the insert's own topology did
/// not follow: the join was refused (`SM_ERR`; on the issue's insert, "not a closed solid"),
/// while the mirror image against x = 165.15, whose subdivision found the touching point,
/// joined. The range is the flank of the tangency at the touching point and is dropped. The
/// join is the bin and the insert less what they share: the insert's corners
/// inside the walls outside the two rounds, its full section there, of height the top's.
///
/// WR-647 part A: the curve where the top crosses the corner round reaches the round's floor
/// edge only at its end vertex (4, 249.15, 7), so the curve/edge range there is that one
/// contact. The top's other boundary, the floor's line y = 249.15, meets the round's floor
/// arc only at that point, as its tangent; the face/face tangency witness proves the range
/// is the point from those two carriers.
#[test]
fn an_insert_whose_top_is_tangent_to_the_floor_at_a_corner_round_joins_its_bin() {
    insert_with_its_top_tangent_to_the_floor_joins_its_bin(200.0);
}

/// #18064's insert with its top's control point at y = 100 instead of 200: the top is ten
/// times flatter where it meets the floor, so the curve where it crosses the corner round
/// stays within the scaled zero of the round's floor edge for longer before the touch. The
/// witness makes the longer range at the round's end vertex the one contact there (WR-647
/// part A).
#[test]
fn an_insert_whose_flatter_top_is_tangent_to_the_floor_at_a_corner_round_joins_its_bin() {
    insert_with_its_top_tangent_to_the_floor_joins_its_bin(100.0);
}

/// The join of `insert_flush_with_a_wall(ym)` into `pocketed_bin`: the bin and the insert
/// less what they share, the insert's corners inside the walls outside the two rounds, its
/// full section there, of height the top's.
fn insert_with_its_top_tangent_to_the_floor_joins_its_bin(ym: f64) {
    all_fixes();
    let r = 1.15_f64;
    // what the insert shares with the bin: over each corner square outside its round, the
    // insert's height above the floor
    #[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing it
    let width = |dy: f64| 4.0 - (r * r - dy * dy).max(0.0).sqrt() - 2.85;
    let shared_over = |ya: f64, yb: f64, centre: f64| {
        simpson(
            |t| {
                let [y, h, dy] = insert_top(ym, t);
                width(y - centre) * h * dy
            },
            insert_top_at(ym, ya),
            insert_top_at(ym, yb),
            200_000,
        )
    };
    let shared = shared_over(2.85, 4.0, 4.0) + shared_over(248.0, 249.15, 248.0);
    let bin = pocketed_bin();
    let insert = insert_flush_with_a_wall(ym);
    let want = bin.volume(1e-11).unwrap() + insert.volume(1e-11).unwrap() - shared;
    let joined = boolean(bin, insert, BooleanOp::Union).unwrap().unwrap();
    // the bin's 15 faces with the insert's top and slanted side
    one_valid_solid_of_volume(&joined, [17, 41, 27], want, 1e-9);
}

/// The upper half (z >= 0) of the torus of radii 1.8 and 0.6 about z, revolved from its
/// profile circle starting at the circle's outer point (2.4, 0, 0) as SolidCraft revolves it:
/// the seam meridian lies in the xz plane on +x and ends at (2.4, 0, 0) on the flat face's
/// outer edge, which is the profile circle's own seam.
fn half_torus() -> Body {
    let profile = [Curve::Arc {
        center: [1.8, 0.0, 0.0],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 0.6,
        start: 0.0,
        end: TAU,
    }];
    let torus = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    let below = make_box([-3.4, -3.4, -1.6], [6.8, 6.8, 1.6]).unwrap();
    boolean(torus, below, BooleanOp::Subtract).unwrap().unwrap()
}

/// A half torus of any radii. Kept for the notch case moved to its own issue (see the
/// finding `heal-face-props-seam-review-18804.md`); no test calls it until that returns.
#[allow(dead_code)]
fn half_torus_of_radii(major: f64, tube: f64) -> Body {
    torus_above(major, tube, 0.0)
}

fn torus_above(major: f64, tube: f64, bottom: f64) -> Body {
    let profile = [Curve::Arc {
        center: [major, 0.0, 0.0],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: tube,
        start: 0.0,
        end: TAU,
    }];
    let torus = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    let outside = major + tube + 1.0;
    let below = make_box(
        [-outside, -outside, -tube - 1.0],
        [2.0 * outside, 2.0 * outside, tube + 1.0 + bottom],
    )
    .unwrap();
    boolean(torus, below, BooleanOp::Subtract).unwrap().unwrap()
}

/// A cylinder of `radius` about z from `base` up `height`, its seam at the angle SolidCraft
/// gives a cylinder's (0.6131 rad from +x).
#[allow(clippy::disallowed_methods)] // the test's operand, not ops computing geometry
fn rod(base: [f64; 3], radius: f64, height: f64) -> Body {
    let (s, c) = det::sin_cos(0.6131_f64);
    let circle = [Curve::Arc {
        center: base,
        axis: [0.0, 0.0, 1.0],
        reference: [c, s, 0.0],
        radius,
        start: 0.0,
        end: TAU,
    }];
    extrude(
        &circle,
        [0.0, 0.0, 1.0],
        height,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// tangency-labs/solidcraft#37662: two cylinders of radius 5 (or 5 and 3) along z that overlap by
/// a hair, turned so that the line they touch along lies near a seam of one: the seam lies
/// `share` half widths of the overlap from its middle, just inside or just outside the lines the
/// walls cross in. A seam just outside leaves two slivers, one of each wall, between the crossing
/// and the seam. One was kept and the other deleted, and the join and the intersection were
/// refused ("SMLib's result is not a closed solid"). Volumes: two circles of radii `r` and `q`,
/// `d` apart, share `r² (α − sin α cos α) + q² (β − sin β cos β)`, with `cos α` and `cos β` the
/// crossing's distances along the line between the axes over the radii.
///
/// The volume holds to a millionth of what the two share. A join may keep either wall over the
/// sliver, so it may also be off by the sliver: at `x` half widths from the middle the walls stand
/// apart as `x² - 1`, so between 1 and `share` that is `(share³ / 3 - share + 2/3) / (4/3)` of what
/// they share.
///
/// Some results are closed and hold the right volume, but fail the body check, for edges that lie
/// on each other in part (test 34), and SolidCraft refuses them, as before. They are counted here,
/// so one that starts to pass shows.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own measure, not ops geometry
fn cylinders_crossing_by_a_hair_beside_a_seam_build() {
    all_fixes();
    let (r, h) = (5.0_f64, 20.0);
    let mut failed = Vec::new();
    let mut refused = Vec::new();
    let mut n = 0;
    for q in [5.0_f64, 3.0] {
        for (low, height) in [(0.0, h), (5.0, 10.0)] {
            for overlap in [2.1e-5, 5e-5, 1e-4] {
                let d = r + q - overlap;
                // the crossing's distance from the first axis, and the half angle at it, from the
                // part of `r` past it, which keeps its digits
                let past = overlap * (2.0 * q - overlap) / (2.0 * d);
                let half = 2.0 * (past / (2.0 * r)).sqrt().asin();
                let other = 2.0 * ((overlap - past) / (2.0 * q)).sqrt().asin();
                // a - sin a cos a, by its series: the angles are small
                let part = |a: f64, r: f64| {
                    let a2 = a * a;
                    r * r * a * a2 * (2.0 / 3.0 - a2 * (2.0 / 15.0 - a2 * 4.0 / 315.0))
                };
                let lens = (part(half, r) + part(other, q)) * height;
                for share in [0.98, 1.01, 1.02, 1.1, 1.15, -1.02] {
                    for turn in [0.0, PI] {
                        let near = if turn == 0.0 { half } else { other };
                        let (s, c) = det::sin_cos(0.6131 + share * near + turn);
                        for op in [BooleanOp::Union, BooleanOp::Intersect] {
                            n += 1;
                            let whole = PI * r * r * h;
                            let second = PI * q * q * height;
                            // what the sliver of a join may hold, of what the two share
                            let x = f64::abs(share);
                            let (expected, sliver) = if op == BooleanOp::Union {
                                (
                                    whole + second - lens,
                                    0.75 * (x.powi(3) / 3.0 - x + 2.0 / 3.0),
                                )
                            } else {
                                (lens, 0.0)
                            };
                            let a = rod([0.0; 3], r, h);
                            let b = rod([d * c, d * s, low], q, height);
                            let body = boolean(a, b, op);
                            if let Ok(Some(b)) = &body {
                                if !b.check(CheckLevel::All).unwrap().is_valid() {
                                    refused.push((format!("{op:?}"), overlap, share));
                                }
                            }
                            let got = body.map(|b| b.map(|b| volume(&b)));
                            let within = (1e-6 + sliver) * lens + 1e-13 * expected;
                            if !matches!(&got, Ok(Some(v)) if (v - expected).abs() <= within) {
                                failed.push(format!(
                                    "{op:?} q {q} height {height} overlap {overlap:e} share \
                                     {share} turn {turn:.1}: {got:?}, expected {expected}"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {n}\n{}",
        failed.len(),
        failed.join("\n")
    );
    // How many of each operation, overlap and share fail the check, 20 in all.
    let still = [
        ("Union", 1e-4, 1.01, 4),
        ("Union", 1e-4, 1.02, 4),
        ("Union", 1e-4, -1.02, 4),
        ("Union", 2.1e-5, 1.01, 2),
        ("Intersect", 1e-4, 0.98, 6),
    ];
    for (op, overlap, share, count) in still {
        let of = |r: &&(String, f64, f64)| r.0 == op && r.1 == overlap && r.2 == share;
        let found = refused.iter().filter(of).count();
        assert_eq!(found, count, "{op}, overlap {overlap:e}, share {share}");
    }
    assert_eq!(refused.len(), 20, "{refused:?}");
}

/// The record's vertex nearest `corner`, its distance from the seam (`off_seam` of its
/// point) and the record's tolerance.
#[allow(clippy::disallowed_methods)] // the test's own measure, not ops geometry
fn seam_vertex_gap(r: &Body, corner: [f64; 3], off_seam: impl Fn([f64; 3]) -> f64) -> (f64, f64) {
    let (rec, _) = r.to_record().unwrap();
    let dist = |p: [f64; 3]| (0..3).map(|i| det::powi(p[i] - corner[i], 2)).sum::<f64>();
    let v = rec
        .vertices
        .iter()
        .min_by(|a, b| dist(a.point).total_cmp(&dist(b.point)))
        .unwrap();
    (off_seam(v.point), rec.tolerance)
}

/// #18274: a boss of radius 0.07 and height 0.14 joined under the flat face of a half
/// torus, centred on the torus's seam meridian, its side `d` beyond the flat face's outer
/// edge, both through their records as SolidCraft hands them on. The boss's top crosses
/// that edge 1.2e-3 either side of the seam at 1 degree, a crossing fixed only to the
/// tolerance over that sine, so the two crossings and the seam's vertex between them are one
/// point. The vertex the merge kept was a crossing's, 1.2e-3 off the seam, so the seam edge
/// ended off the seam and the check refused the join (face test 36) for d 1e-5 and 2e-5. The
/// seam's vertex now stays. Below the contact tolerance (d up to 9e-6) the boss's top circle
/// and the edge touch at one point (docs/booleans.md §6, "Circles a hair less than
/// tangent"), the seam's vertex; the surface intersection of the torus with the boss's wall
/// met the lens at its two crossings as well, and the flat face's plane cut the boss's
/// circle at the side of its domain, 8.4e-4 off the seam for d 5e-6: for d from 3e-6 to
/// 9.9e-6 the check refused the join ("partially coincident edges", face test 34), and below
/// it one of the crossings (1.2e-4 off the seam for d 1e-7) was kept as a vertex of its
/// own, an edge and a vertex more. The join is one
/// valid solid of the two volumes added, π²·1.8·0.6² + π·0.07²·0.14: they share only part of
/// a face.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own measure, not ops geometry
fn a_boss_overhanging_a_half_torus_flat_face_by_a_tolerance_at_its_seam_joins() {
    all_fixes();
    let want = PI * PI * 1.8 * 0.36 + PI * 0.07 * 0.07 * 0.14;
    for d in [1e-7, 1e-6, 3e-6, 5e-6, 7e-6, 9e-6, 1e-5, 1.5e-5, 2e-5] {
        let boss = round_tripped(&rod([2.33 + d, 0.0, -0.14], 0.07, 0.14));
        let r = boolean(round_tripped(&half_torus()), boss, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("d {d}: {e:?}"))
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d {d}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "d {d}");
        // the torus, its flat face, the boss's side and bottom
        assert_eq!(r.counts().unwrap(), [4, 7, 4], "d {d}");
        // the seam meridian: radius 0.6 about (1.8, 0, 0) in the xz plane
        let (gap, tol) = seam_vertex_gap(&r, [2.4, 0.0, 0.0], |[x, y, z]| {
            det::hypot(y, det::hypot(x - 1.8, z) - 0.6)
        });
        assert!(gap <= tol, "d {d}: the seam's vertex is {gap} off the seam");
        let v = volume(&r);
        assert!((v - want).abs() <= 1e-8 * want, "d {d}: {v} vs {want}");
    }
}

/// tangency-labs/solidcraft#18235: a half torus of radii 30 and 8 (cut flat at z = 0), and
/// two pins of radius 0.95 and height 1.9 joined in turn under its flat face at x = 36.4,
/// their axes 1.9 − ε apart so that they overlap by ε, all through their records as SolidCraft
/// hands them on. At ε = 1e-5, exactly the contact tolerance, the second join failed the check
/// (`SmFace` tests 32 and 39), as the two cylinders of
/// `two_cylinders_overlapping_by_up_to_the_tolerance_unite_as_touching` did: each pin's rim
/// point at the touch lay the tolerance inside the other's bottom, and each bottom got an
/// isolated vertex there. The join is one valid solid of the volumes added,
/// π² · 30 · 8² + 2 · π · 0.95² · 1.9 (the pins' lens is under 1e-7 mm³).
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands, not ops computing geometry
fn two_pins_overlapping_by_the_tolerance_join_under_a_half_torus() {
    all_fixes();
    let want = PI * PI * 30.0 * 64.0 + 2.0 * PI * 0.95 * 0.95 * 1.9;
    for eps in [5e-6, 1e-5] {
        let torus = round_tripped(&torus_above(30.0, 8.0, 0.0));
        let first = round_tripped(&rod([36.4, -0.95 + eps / 2.0, -1.9], 0.95, 1.9));
        let one = boolean(torus, first, BooleanOp::Union).unwrap().unwrap();
        let second = round_tripped(&rod([36.4, 0.95 - eps / 2.0, -1.9], 0.95, 1.9));
        let two = boolean(round_tripped(&one), second, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("{eps}: {e:?}"))
            .unwrap();
        let report = two.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{eps}: {}", report.text);
        assert_eq!(two.solid_count().unwrap(), 1, "{eps}");
        assert_eq!(two.counts().unwrap(), [6, 13, 8], "{eps}");
        assert!(
            near(volume(&two), want),
            "{eps}: {}, closed form {want}",
            volume(&two)
        );
    }
}

/// The band past `two_cylinders_overlapping_by_up_to_the_tolerance_unite_as_touching`
/// (tangency-labs/solidcraft#18235): the same two cylinders (radius 5, z −30..30, at x = 26
/// and x = 36 − ε), with SolidCraft's seam (`rod`, through records), overlapping past
/// touching by ε more than the contact tolerance (1e-5) and up to the intersection tolerance
/// (2e-5). The walls cross in two lines √(20ε − ε²) apart, and between them each lies within ε
/// of the other along a thin strip whose edge points lie on the other cylinder's boundary
/// (docs/booleans.md §6, "Circles a hair less than tangent"): since the remaining faces'
/// edge points are classified with the boundary solve (#24065) the strips took no class, and
/// at 1.99e-5 the radial sector at the crossing lines read them outside; the union was not a
/// closed solid. They are merged now where their distance from the other wall is proved
/// within the tolerance (`wall_strips`): each union, in either order, is one valid solid of
/// the two cylinders less their lens, 2·π·5²·60 − 60·L(5, 10 − ε), L the two circles' common area
/// (`lens_area`; 9424.77795037708 at 1.5e-5). With solidcore's seam (`make_cylinder`, its seam on the line the walls touch
/// along) the unions that built before, the first operand at x = 26 for ε 1.01e-5 and 1.2e-5,
/// still do.
#[test]
fn two_cylinders_overlapping_a_hair_past_the_contact_tolerance_join_as_one_solid() {
    all_fixes();
    for eps in [1.01e-5, 1.2e-5, 1.5e-5, 1.8e-5, 1.99e-5] {
        let want = 60.0 * (2.0 * PI * 25.0 - lens_area(5.0, 10.0 - eps));
        let a = round_tripped(&rod([26.0, 0.0, -30.0], 5.0, 60.0));
        let b = round_tripped(&rod([36.0 - eps, 0.0, -30.0], 5.0, 60.0));
        let mut cases = vec![
            ("x = 26 first", a.copy().unwrap(), b.copy().unwrap()),
            ("x = 36 - eps first", b, a),
        ];
        if eps <= 1.2e-5 {
            cases.push((
                "solidcore's seam, x = 26 first",
                solidcore_ops::make_cylinder([26.0, 0.0, -30.0], 5.0, 60.0).unwrap(),
                solidcore_ops::make_cylinder([36.0 - eps, 0.0, -30.0], 5.0, 60.0).unwrap(),
            ));
        }
        for (first, a, b) in cases {
            let u = boolean(a, b, BooleanOp::Union)
                .unwrap_or_else(|e| panic!("{eps}, {first}: {e:?}"))
                .unwrap();
            let report = u.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{eps}, {first}: {}", report.text);
            assert_eq!(u.solid_count().unwrap(), 1, "{eps}, {first}");
            assert!(
                (volume(&u) - want).abs() <= 1e-9 * want,
                "{eps}, {first}: {}, closed form {want}",
                volume(&u)
            );
        }
    }
}

/// tangency-labs/solidcraft#29896: a ball centred on the axis of a cone (base radius 30000,
/// height 40000, the centre 20000 up) or of a cylinder of radius 12000, whose radius is 12000,
/// the distance to the wall, and `eps` more; and the same a thousand times smaller. The two
/// surfaces cross in two circles about the axis, and between them each lies within `eps` of the
/// other along a band all round, whose edge points lie on the other operand's boundary
/// (docs/booleans.md §6, "Circles a hair less than tangent"): since the remaining faces' edge
/// points are classified with the boundary solve (#24065) the bands took no class, and the cut
/// was not a closed solid. With k the wall's slope and z₁ < z₂ the circles' heights, the ball
/// has π (1 + k²) (z₂ − z₁)³ / 6 outside the wall. The cut is two valid solids, of the body's
/// volume less the ball's and plus that; the upper is what the body has above z₂ less the
/// ball's cap there. The union is one valid solid, of the body's volume and that.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_ball_a_hair_past_touching_the_wall_round_it_cuts_the_body_in_two() {
    all_fixes();
    let mut wrong = Vec::new();
    for (scale, slope) in [(1.0, 0.75), (1e-3, 0.75), (1.0, 0.0), (1e-3, 0.0)] {
        let (base, height, up, touch) = (
            if slope > 0.0 { 30000.0 } else { 12000.0 } * scale,
            40000.0 * scale,
            20000.0 * scale,
            12000.0 * scale,
        );
        let body = || {
            if slope > 0.0 {
                make_cone([0.0; 3], base, 0.0, height).unwrap()
            } else {
                solidcore_ops::make_cylinder([0.0; 3], base, height).unwrap()
            }
        };
        // the sine and cosine of the wall's angle to the axis
        let (sin, cos) = if slope > 0.0 { (0.6, 0.8) } else { (0.0, 1.0) };
        // the volume of the body above a height
        let above = |z: f64| {
            let rest = height - z;
            if slope > 0.0 {
                PI * slope * slope * rest * rest * rest / 3.0
            } else {
                PI * base * base * rest
            }
        };
        for eps in [
            -2e-5, 5e-6, 1e-5, 1.1e-5, 1.5e-5, 1.9e-5, 2e-5, 2.1e-5, 2.5e-5, 3e-5, 1e-4, 1e-3,
        ] {
            let r = touch + eps;
            let middle = up + touch * sin;
            let half = (eps.max(0.0) * (r + touch)).sqrt() * cos;
            let cap = up + r - (middle + half);
            let upper = above(middle + half) - PI * cap * cap * (3.0 * r - cap) / 3.0;
            let outside =
                PI * (1.0 + slope * slope) * (2.0 * half) * (2.0 * half) * (2.0 * half) / 6.0;
            let ball = 4.0 / 3.0 * PI * r * r * r;
            let mut judge = |what: &str, got: Result<Option<Body>, Error>, solids, want: f64| {
                let got = match got {
                    Ok(Some(got)) => got,
                    other => {
                        wrong.push(format!("{scale} {slope} {eps} {what}: {other:?}"));
                        return None;
                    }
                };
                let report = got.check(CheckLevel::All).unwrap();
                let (n, v) = (got.solid_count().unwrap(), volume(&got));
                // the cone's cut at 1e-4 fails edge test 2 (an edge's interval not within its
                // curve's), with the bands' rule and without it: its own defect
                let checked = (scale, slope, eps, what) != (1.0, 0.75, 1e-4, "cut");
                if (checked && !report.is_valid()) || n != solids || (v - want).abs() > 1e-10 * want
                {
                    wrong.push(format!(
                        "{scale} {slope} {eps} {what}: {n} solids of {v}, closed form {want}: {}",
                        report.text
                    ));
                }
                Some(got)
            };
            let sphere = || make_sphere([0.0, 0.0, up], r).unwrap();
            let cut = judge(
                "cut",
                boolean(body(), sphere(), BooleanOp::Subtract),
                if eps > 0.0 { 2 } else { 1 },
                above(0.0) - ball + outside,
            );
            if let (Some(cut), true) = (cut, eps > 0.0) {
                let side = 4.0 * base;
                let below = make_box(
                    [-0.5 * side, -0.5 * side, -base],
                    [side, side, middle + base],
                )
                .unwrap();
                judge("upper", boolean(cut, below, BooleanOp::Subtract), 1, upper);
            }
            if eps > 0.0 {
                let joined = boolean(round_tripped(&body()), sphere(), BooleanOp::Union);
                judge("union", joined, 1, above(0.0) + outside);
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// tangency-labs/solidcraft#34750 (#31836): a 30000/8000 torus about Z and a coaxial cylinder of
/// radius 22000.00002, 2e-5 past touching the tube's inner side. The two cross in two circles,
/// and between them the torus's band lies within the tube's sagitta over their chord, 2e-5, of
/// the cylinder all round (docs/booleans.md §6): the bands are proved the same way as a ball's
/// on a cone's axis. The intersection is the ring inside the cylinder, the segment of the tube
/// past d = 7999.99998 from its centre turned about the axis. With w = √(b² − d²) the
/// segment's half chord, its area is A = b² (2θ − sin 2θ) / 2, sin θ = w / b, and its centroid
/// lies (2/3) w³ / A inside the tube's centre: the ring is 2π (a A − (2/3) w³). It was refused
/// as empty.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_torus_a_hair_past_a_coaxial_cylinder_keeps_its_band() {
    all_fixes();
    let (a, b, r): (f64, f64, f64) = (30000.0, 8000.0, 22000.00002);
    let d = a - r;
    let w = ((b - d) * (b + d)).sqrt();
    // 2θ − sin 2θ as its series: θ is under 1e-4
    let x = 2.0 * det::asin(w / b);
    let x_less_sin = x.powi(3) / 6.0 - x.powi(5) / 120.0 + x.powi(7) / 5040.0;
    let area = 0.5 * b * b * x_less_sin;
    let ring = 2.0 * PI * (a * area - 2.0 / 3.0 * w * w * w);
    let got = boolean(
        solidcore_ops::make_torus([0.0; 3], a, b).unwrap(),
        solidcore_ops::make_cylinder([0.0, 0.0, -16000.0], r, 32000.0).unwrap(),
        BooleanOp::Intersect,
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
    .expect("the ring");
    let report = got.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(got.solid_count().unwrap(), 1);
    // the ring's faces lie 22000 from the axis: its volume is read to about 1e-7 of it
    assert!(
        (volume(&got) - ring).abs() <= 1e-6 * ring,
        "{}, closed form {ring}",
        volume(&got)
    );
}

/// tangency-labs/solidcraft#34750 (#31836): a 30/8 torus, k times as large, and a coaxial cylinder
/// or cone whose wall passes g inside the tube's outer side, square to a direction leaning by
/// `lean` from the radius. The torus's own seam circle, its outer equator, lies between the two
/// circles they cross in and splits the torus's band in two faces (docs/booleans.md §6). At
/// k 300 and 1000 the torus's part inside the wall and its part outside it were refused ("keeps
/// faces that bound no material") or failed the check. A leaning wall puts the seam off the
/// band's middle: at a lean of 2e-5 it is 0.16 from it, of the 0.69 to either circle.
///
/// With d = b − g the wall's distance from the tube's centre and w = √(b² − d²), the part outside
/// is the tube's segment past d turned about the axis: area A = b² (x − sin x) / 2,
/// sin (x / 2) = w / b, its centroid (2/3) w³ / A from the tube's centre along the lean, so
/// 2π (a A + (2/3) w³ cos lean). The torus is 2π² a b², the wall's solid of height h a frustum.
/// The part outside is a ring as thin as g, so it is read to 1e-5 of itself.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_torus_a_hair_past_a_coaxial_wall_keeps_the_band_its_seam_splits() {
    all_fixes();
    let turn = solidcore_ops::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 0.7).unwrap();
    let back = solidcore_ops::affine::inverse(&turn).unwrap();
    let far = [100_000.0, -200_000.0, 50_000.0];
    let mut wrong = Vec::new();
    for (k, g, lean, at, turned) in [
        (1000.0, 2e-5, 0.0_f64, [0.0; 3], false),
        (1000.0, 3e-5, 0.0, far, true),
        (1000.0, 2.5e-5, 1e-5, [0.0; 3], true),
        (1000.0, 3e-5, 2e-5, far, false),
        (300.0, 2.05e-5, -1e-5, [0.0; 3], true),
        (1.0, 4e-5, 0.0, far, true),
        (0.01, 2e-5, 0.0, [0.0; 3], false),
    ] {
        let (a, b): (f64, f64) = (30.0 * k, 8.0 * k);
        let (d, h) = (b - g, 4.0 * b);
        let w = ((b - d) * (b + d)).sqrt();
        let x = 2.0 * det::asin(w / b);
        // x − sin x as its series: x is under 0.05
        let x_less_sin = x.powi(3) / 6.0 - x.powi(5) / 120.0 + x.powi(7) / 5040.0;
        let area = 0.5 * b * b * x_less_sin;
        let outside = 2.0 * PI * (a * area + 2.0 / 3.0 * w.powi(3) * det::cos(lean));
        let torus = 2.0 * PI * PI * a * b * b;
        let radius = |z: f64| a + (d - z * det::sin(lean)) / det::cos(lean);
        let (low, high) = (radius(-0.5 * h), radius(0.5 * h));
        let wall = PI * h * (low * low + low * high + high * high) / 3.0;
        let base = [at[0], at[1], at[2] - 0.5 * h];
        let operands = || {
            let tube = solidcore_ops::make_torus(at, a, b).unwrap();
            let within = if lean == 0.0 {
                solidcore_ops::make_cylinder(base, low, h)
            } else {
                make_cone(base, low, high, h)
            }
            .unwrap();
            if turned {
                tube.transform(&turn).unwrap();
                within.transform(&turn).unwrap();
            }
            (tube, within)
        };
        for (what, op, swapped, want) in [
            ("inside", BooleanOp::Intersect, false, torus - outside),
            ("outside", BooleanOp::Subtract, false, outside),
            (
                "wall less torus",
                BooleanOp::Subtract,
                true,
                wall - torus + outside,
            ),
            ("union", BooleanOp::Union, false, wall + outside),
        ] {
            let (tube, within) = operands();
            let (first, second) = if swapped {
                (within, tube)
            } else {
                (tube, within)
            };
            let name = format!("k {k} g {g:e} lean {lean:e} turned {turned} {what}");
            let got = match boolean(first, second, op) {
                Ok(Some(got)) => got,
                other => {
                    wrong.push(format!("{name}: {:?}", other.err()));
                    continue;
                }
            };
            let report = got.check(CheckLevel::All).unwrap();
            let bound = if what == "outside" { 1e-5 } else { 1e-10 } * want;
            let off = volume(&got) - want;
            if !report.is_valid() || got.solid_count().unwrap() != 1 || off.abs() > bound {
                wrong.push(format!("{name}: {off:e} off {want}, {}", report.text));
            }
            // Two circles where the surfaces cross, the torus's seam where its band is kept, the
            // wall's two rims where the wall is: a closed edge and a vertex each. Every face but
            // the wall's flat ends runs round the axis between two of them, and has one edge
            // more, its slit along a meridian.
            let (faces, seams, rims) = match what {
                "inside" => (2, 0, 0),
                "outside" => (3, 1, 0),
                "wall less torus" => (5, 0, 2),
                _ => (6, 1, 2),
            };
            let circles = 2 + seams + rims;
            let counts = got.counts().unwrap();
            if counts != [faces, circles + faces - rims, circles] {
                wrong.push(format!("{name}: {counts:?}"));
            }
            // Eight points of every edge: each edge lies on the torus or the wall, and each of the
            // circles where the closed form puts it. The crossings are w either side of the
            // tube's middle along the wall, as both surfaces are within g of the other between.
            let record = got.to_record().unwrap().0;
            let mut found = [0; 3];
            for edge in 0..record.edges.len() {
                let (mut on_torus, mut on_wall) = (0.0_f64, 0.0_f64);
                let (mut crossing, mut seam, mut rim) = (0.0_f64, 0.0_f64, 0.0_f64);
                for step in 0..8 {
                    let fraction = f64::from(step) / 8.0;
                    let mut p = solidcore_ops::datum::point_along_edge(&record, edge, fraction)
                        .unwrap()
                        .point;
                    if turned {
                        p = solidcore_ops::affine::apply_point(&back, p);
                    }
                    let out = det::hypot(p[0] - at[0], p[1] - at[1]) - a;
                    let up = p[2] - at[2];
                    let along = up * det::cos(lean) - out * det::sin(lean);
                    let past = out * det::cos(lean) + up * det::sin(lean) - d;
                    on_torus = on_torus.max((det::hypot(out, up) - b).abs());
                    on_wall = on_wall.max(past.abs());
                    crossing = crossing.max((along.abs() - w).abs());
                    seam = seam.max(up.abs());
                    rim = rim.max((up.abs() - 0.5 * h).abs());
                }
                if on_torus.min(on_wall) > 1e-6 {
                    wrong.push(format!("{name}: edge {edge} {on_torus:e}, {on_wall:e} off"));
                }
                let both = on_torus.max(on_wall);
                found[0] += usize::from(both <= 1e-9 && crossing <= 1e-6);
                found[1] += usize::from(on_torus <= 1e-9 && seam <= 1e-9);
                found[2] += usize::from(on_wall <= 1e-9 && rim <= 1e-9);
            }
            if found != [2, seams, rims] {
                wrong.push(format!("{name}: circles found {found:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The record index of the face of `r` all of whose vertices have coordinate `axis` at `at`.
fn flat_record_face(r: &Record, axis: usize, at: f64) -> usize {
    (0..r.faces.len())
        .find(|&f| {
            r.edges
                .iter()
                .filter(|e| e.uses.iter().any(|u| u.face as usize == f))
                .flat_map(|e| e.vertices)
                .all(|v| (r.vertices[v as usize].point[axis] - at).abs() < 1e-9)
        })
        .unwrap()
}

/// tangency-labs/solidcraft#32349: a 60k x 40k x 25k block, its four sides drafted about the
/// base to lean in by s = (3k + g) / 25k, less, joined with or intersected with the box over
/// [3k, 57k] x [3k, 37k] from 3k up to 28k, for k 0.01, 1 and 1000, at the origin and moved to
/// (100000, -200000, 50000). The drafted sides cross the box's walls at z* = 3k / s, g / s below
/// the top, whose edges stop g inside the walls; between the crossing and the top each side lies
/// within g of its wall (docs/booleans.md §6, two planes' strips). For every g from 5e-6 to 2e-5
/// the strips were kept and the merge refused (status 1001); g 0 and 2.5e-5 up built. With A(z)
/// the drafted section (60k - 2 s z)(40k - 2 s z) and F its integral, the box's part in the
/// block is I = (54k)(34k)(z* - 3k) + F(z*, 25k): the cut is F(0, 25k) - I, the union
/// F(0, 25k) + (54k)(34k)(25k) - I, the intersection I. Moved far, a coordinate rounds by about
/// 1e5 x 2^-52 = 2.2e-11, which over the small block's 1.3 mm2 of faces is 3e-11 mm3, 2.4e-9 of
/// its volume: the bound is 1e-8 there and 1e-9 elsewhere. Open: the union at g exactly the
/// intersection tolerance (2e-5), refused or failing face test 34 at three of the six poses,
/// where the strips' vertex tolerances grow past g.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_drafted_block_less_a_box_whose_walls_its_top_stops_a_hair_inside() {
    all_fixes();
    let mut wrong = Vec::new();
    for k in [0.01, 1.0, 1000.0] {
        let (a, b, c, t) = (60.0 * k, 40.0 * k, 25.0 * k, 3.0 * k);
        for at in [[0.0; 3], [100_000.0, -200_000.0, 50_000.0]] {
            for g in [0.0, 5e-6, 1e-5, 1.5e-5, 1.9e-5, 2e-5, 2.5e-5, 1e-4] {
                let s = (t + g) / c;
                let block = || {
                    let body = make_box(at, [a, b, c]).unwrap();
                    let (r, order) = body.to_record().unwrap();
                    let sides = [
                        flat_record_face(&r, 0, at[0]),
                        flat_record_face(&r, 0, at[0] + a),
                        flat_record_face(&r, 1, at[1]),
                        flat_record_face(&r, 1, at[1] + b),
                    ];
                    let up = [0.0, 0.0, 1.0];
                    solidcore_ops::draft(&body, &order, &sides, at, up, up, det::atan(s)).unwrap();
                    body
                };
                let tool = || {
                    let corner = [at[0] + t, at[1] + t, at[2] + t];
                    make_box(corner, [a - 2.0 * t, b - 2.0 * t, c]).unwrap()
                };
                let section = |p: f64, q: f64| {
                    a * b * (q - p) - (a + b) * s * (q * q - p * p)
                        + 4.0 / 3.0 * s * s * (q * q * q - p * p * p)
                };
                let z = (t / s).min(c);
                let inside = (a - 2.0 * t) * (b - 2.0 * t) * (z - t) + section(z, c);
                let whole = section(0.0, c);
                let union = whole + (a - 2.0 * t) * (b - 2.0 * t) * c - inside;
                for (what, op, want) in [
                    ("cut", BooleanOp::Subtract, whole - inside),
                    ("union", BooleanOp::Union, union),
                    ("intersection", BooleanOp::Intersect, inside),
                ] {
                    // open: the union at g exactly the intersection tolerance
                    if what == "union" && g == 2e-5 {
                        continue;
                    }
                    let bound = if at[0] == 0.0 { 1e-9 } else { 1e-8 };
                    match boolean(block(), tool(), op) {
                        Ok(Some(got)) => {
                            let report = got.check(CheckLevel::All).unwrap();
                            let (n, v) = (got.solid_count().unwrap(), volume(&got));
                            if !report.is_valid() || n != 1 || (v - want).abs() > bound * want {
                                wrong.push(format!(
                                    "k {k} at {at:?} g {g} {what}: {n} solids of {v}, closed \
                                     form {want}: {}",
                                    report.text
                                ));
                            }
                        }
                        other => wrong.push(format!("k {k} at {at:?} g {g} {what}: {other:?}")),
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The tool of `a_drafted_block_less_a_box_whose_walls_its_top_stops_a_hair_inside` with a
/// notch k wide (in x) over y in [13k, 18k] taken out of the top of its wall x = 3k, down to
/// zp = z* + f h, h = 25k - z* the strip's height: the block's side strip inside the wall and
/// the wall's strip are U-shaped, and the mean of the block strip's vertices, at about
/// y = 17.75k and z* + (0.5 + f / 4) h, lies over the notch, where the tool has no material
/// (#32502 review). The strip takes the class of a point it contains, its foot on the wall
/// (docs/booleans.md §6): at the vertices' mean the side strip was taken for outside the tool,
/// and for every g from 1e-5 the cut was no solid, the union refused and the intersection
/// empty. The notch's part of the block, Q = 5k ((4k)(25k - zp) - s (25k² - zp²) / 2), is cut
/// off with it: the cut is two solids, F(0, 25k) - I + Q, the union
/// F(0, 25k) + T - I + Q with T the notched tool's volume, the intersection I - Q. Open: a floor
/// at 0.45 h for g 5e-6, 2.25e-6 off the wall, is refused, at the review's head too.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_drafted_block_less_a_notched_box_whose_strip_is_u_shaped() {
    all_fixes();
    let mut wrong = Vec::new();
    for k in [0.01, 1.0, 1000.0] {
        let (a, b, c, t) = (60.0 * k, 40.0 * k, 25.0 * k, 3.0 * k);
        let (y1, y2, w) = (13.0 * k, 18.0 * k, k);
        for at in [[0.0; 3], [100_000.0, -200_000.0, 50_000.0]] {
            for g in [5e-6, 1e-5, 1.5e-5, 1.9e-5] {
                for f in [0.3, 0.45] {
                    if g == 5e-6 && f == 0.45 {
                        continue;
                    }
                    let s = (t + g) / c;
                    let z = t / s;
                    let zp = z + f * (c - z);
                    let block = || {
                        let body = make_box(at, [a, b, c]).unwrap();
                        let (r, order) = body.to_record().unwrap();
                        let sides = [
                            flat_record_face(&r, 0, at[0]),
                            flat_record_face(&r, 0, at[0] + a),
                            flat_record_face(&r, 1, at[1]),
                            flat_record_face(&r, 1, at[1] + b),
                        ];
                        let up = [0.0, 0.0, 1.0];
                        solidcore_ops::draft(&body, &order, &sides, at, up, up, det::atan(s))
                            .unwrap();
                        body
                    };
                    let tool = || {
                        let corner = [at[0] + t, at[1] + t, at[2] + t];
                        let tool = make_box(corner, [a - 2.0 * t, b - 2.0 * t, c]).unwrap();
                        let notch = make_box(
                            [at[0] + t - w, at[1] + y1, at[2] + zp],
                            [2.0 * w, y2 - y1, c + 2.0 * t - zp],
                        )
                        .unwrap();
                        boolean(tool, notch, BooleanOp::Subtract).unwrap().unwrap()
                    };
                    let section = |p: f64, q: f64| {
                        a * b * (q - p) - (a + b) * s * (q * q - p * p)
                            + 4.0 / 3.0 * s * s * (q * q * q - p * p * p)
                    };
                    let inside = (a - 2.0 * t) * (b - 2.0 * t) * (z - t) + section(z, c);
                    let whole = section(0.0, c);
                    let notched = (a - 2.0 * t) * (b - 2.0 * t) * c - w * (y2 - y1) * (t + c - zp);
                    let q = (y2 - y1) * ((t + w) * (c - zp) - s * (c * c - zp * zp) / 2.0);
                    for (what, op, solids, want) in [
                        ("cut", BooleanOp::Subtract, 2, whole - inside + q),
                        ("union", BooleanOp::Union, 1, whole + notched - inside + q),
                        ("intersection", BooleanOp::Intersect, 1, inside - q),
                    ] {
                        let bound = if at[0] == 0.0 { 1e-9 } else { 1e-8 };
                        match boolean(block(), tool(), op) {
                            Ok(Some(got)) => {
                                let report = got.check(CheckLevel::All).unwrap();
                                let (n, v) = (got.solid_count().unwrap(), volume(&got));
                                if !report.is_valid()
                                    || n != solids
                                    || (v - want).abs() > bound * want
                                {
                                    wrong.push(format!(
                                        "k {k} at {at:?} g {g} f {f} {what}: {n} solids of \
                                         {v}, closed form {want}: {}",
                                        report.text
                                    ));
                                }
                            }
                            other => {
                                wrong
                                    .push(format!("k {k} at {at:?} g {g} f {f} {what}: {other:?}"));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The half-torus pair of tangency-labs/solidcraft#18235 (the 0.46.1 regression) in the band
/// past `two_pins_overlapping_by_the_tolerance_join_under_a_half_torus`: two pins of radius 0.95
/// and height 1.9 under the flat face of a half torus (radii 30 and 8) at x = 36.4, their axes
/// 1.9 − ε apart, overlapping past touching by ε, joined one after the other, in either order.
/// Each join is one valid solid of the volumes added less the pins' lens,
/// π²·30·8² + 2·π·0.95²·1.9 − 1.9·L(0.95, 1.9 − ε), L the
/// two circles' common area (`lens_area`).
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands, not ops computing geometry
fn two_pins_overlapping_a_hair_past_the_tolerance_join_under_a_half_torus() {
    all_fixes();
    for eps in [1.01e-5, 1.2e-5, 1.5e-5, 1.8e-5, 1.99e-5] {
        let want =
            PI * PI * 30.0 * 64.0 + 2.0 * PI * 0.95 * 0.95 * 1.9 - 1.9 * lens_area(0.95, 1.9 - eps);
        let pin =
            |side: f64| round_tripped(&rod([36.4, side * (0.95 - eps / 2.0), -1.9], 0.95, 1.9));
        for (first, second) in [(-1.0, 1.0), (1.0, -1.0)] {
            let torus = round_tripped(&torus_above(30.0, 8.0, 0.0));
            let one = boolean(torus, pin(first), BooleanOp::Union)
                .unwrap()
                .unwrap();
            let two = boolean(round_tripped(&one), pin(second), BooleanOp::Union)
                .unwrap_or_else(|e| panic!("{eps}, the pin at y {first} first: {e:?}"))
                .unwrap();
            let report = two.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{eps}, {first}: {}", report.text);
            assert_eq!(two.solid_count().unwrap(), 1, "{eps}, {first}");
            assert!(
                (volume(&two) - want).abs() <= 1e-10 * want,
                "{eps}, {first}: {}, closed form {want}",
                volume(&two)
            );
        }
    }
}

/// Stress corpus S2170: a boss of radius 0.12 and height 0.24 joined on the top face (z = 3,
/// a rim of radius 1) of a frustum of radii 2 and 1, at x = 0.88001, so that it overhangs the
/// rim by exactly the contact tolerance (1e-5); the operands through their records, as
/// SolidCraft hands them on, the boss's seam where SolidCraft puts a cylinder's (`rod`).
/// The boolean met the rim and the boss's bottom circle as the edges' own circles and as
/// the faces' intersection curves, a few roundings apart, and read the overlap below the
/// tolerance at some sites (a touch) and above it at others (two crossings 0.0033 apart),
/// and the join failed (status 1001; relating the operands, in the corpus item). The
/// contact is now read once, at the tolerance within it, and the boss touches the rim at
/// one point. The join is one
/// valid solid (Level 2) of the volumes added: the frustum π·3·(2² + 2·1 + 1²)/3 and the
/// boss π·0.12²·0.24, which stands on the top face, overhanging it only in the air.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_boss_overhanging_a_frustums_rim_by_exactly_the_tolerance_joins() {
    all_fixes();
    let frustum = round_tripped(&make_cone([0.0; 3], 2.0, 1.0, 3.0).unwrap());
    let boss = round_tripped(&rod([0.88001, 0.0, 3.0], 0.12, 0.24));
    let joined = boolean(frustum, boss, BooleanOp::Union)
        .unwrap_or_else(|e| panic!("{e:?}"))
        .unwrap();
    let report = joined.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(joined.solid_count().unwrap(), 1);
    let want = PI * 3.0 * (4.0 + 2.0 + 1.0) / 3.0 + PI * 0.12 * 0.12 * 0.24;
    assert!(
        near(volume(&joined), want),
        "{}, closed form {want}",
        volume(&joined)
    );
}

/// #22816 (stress corpus S7573): a frustum of the same radii with its top rim rounded by a variable
/// radius, 0.14 at (1, 0, 3) rising linearly to 0.28 half way round and back (SolidCraft's
/// `type: variable` with `mid: [[0.5, 0.28]]`), less a Ø0.2 hole 0.8 deep from the top whose
/// rim runs across the round. The hole at (0, -0.85) failed ("the traced UV control polygon
/// is not proved inside the surface domain"): the drop of the round's tangent edge on the top
/// face onto the round clamped its ends onto the round's boundary, and the UV tangent kept
/// across that boundary put a control point of the span outside the domain, by 2e-16 here
/// and by 7e-7 for the hole at (-0.8, 0.3). The mirror holes at (0, 0.85) and (-0.8, -0.3)
/// built. Each cut is one valid solid (Level 2), and by the part's mirror symmetry in y (the
/// law takes the same radius at angles θ and -θ) each hole's volume is its mirror's. Both
/// lie between the closed forms that bound them: the frustum 7π, less the rim's constant
/// round of 0.28 (0.14), the corner's area r²(cot(α/2) - (π - α)/2) (α the rim's angle,
/// cos α = -1/√10) turned about z at its centroid (Pappus), and less the hole's column
/// through z 2.2..3 (through z 2.2..2.72, below every round).
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_hole_through_a_variable_round_on_a_frustums_rim_cuts_on_either_side() {
    all_fixes();
    // the frustum as SolidCraft's cone makes it: its half section turned about -z, which
    // runs the rim's parameter, and the round's, clockwise from the seam at +x
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let section = [
        line([0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        line([2.0, 0.0, 0.0], [1.0, 0.0, 3.0]),
        line([1.0, 0.0, 3.0], [0.0, 0.0, 3.0]),
        line([0.0, 0.0, 3.0], [0.0, 0.0, 0.0]),
    ];
    let rounded = || {
        let b = round_tripped(&revolve(&section, [0.0; 3], [0.0, 0.0, -1.0], TAU, true).unwrap());
        let rim = solidcore_ops::pick::edges(&b, &[[0.0, -1.0, 3.0]], 1e-6)
            .unwrap()
            .unwrap();
        solidcore_ops::fillet_variable_from(
            &b,
            rim[0],
            [1.0, 0.0, 3.0],
            1,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
            &[0.14, 0.28, 0.14],
        )
        .unwrap();
        round_tripped(&b)
    };
    // the round removed from the rim (1, 3) at radius r, turned about z at its centroid
    let alpha = (-1.0 / 10.0_f64.sqrt()).acos();
    let removed = |r: f64| {
        let t = r / (alpha / 2.0).tan();
        let (u1, u2) = ([-1.0, 0.0], [1.0 / 10.0_f64.sqrt(), -3.0 / 10.0_f64.sqrt()]);
        let bis = [u1[0] + u2[0], u1[1] + u2[1]];
        let n = bis[0].hypot(bis[1]);
        let d = r / (alpha / 2.0).sin();
        let c = [1.0 + bis[0] / n * d, 3.0 + bis[1] / n * d];
        // the corner, the two tangent points and the arc between them, as a polygon fine
        // enough that its centroid is the region's to far below the bounds' slack
        let a1 = (3.0 - c[1]).atan2(1.0 - t - c[0]);
        let a2 = (3.0 + u2[1] * t - c[1]).atan2(1.0 + u2[0] * t - c[0]);
        let da = (a2 - a1 + PI).rem_euclid(TAU) - PI;
        let mut pts = vec![[1.0, 3.0], [1.0 - t, 3.0]];
        pts.extend((1..4000).map(|k| {
            let a = a1 + da * f64::from(k) / 4000.0;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        }));
        pts.push([1.0 + u2[0] * t, 3.0 + u2[1] * t]);
        let (mut area, mut moment) = (0.0, 0.0);
        for (p, q) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            let cross = p[0] * q[1] - q[0] * p[1];
            area += cross / 2.0;
            moment += (p[0] + q[0]) * cross / 6.0;
        }
        let closed = r * r * (1.0 / (alpha / 2.0).tan() - (PI - alpha) / 2.0);
        assert!(
            (area.abs() - closed).abs() <= 1e-6 * closed,
            "{area} {closed}"
        );
        TAU * moment.abs()
    };
    let column = |h: f64| PI * 0.1 * 0.1 * h;
    let frustum = 7.0 * PI;
    let (low, high) = (
        frustum - removed(0.28) - column(0.8),
        frustum - removed(0.14) - column(0.52),
    );
    for [x, y] in [[0.0, 0.85], [-0.8, 0.3]] {
        let mut volumes = Vec::new();
        for side in [-1.0, 1.0] {
            let hole = round_tripped(&rod([x, side * y, 2.2], 0.1, 0.8));
            let cut = boolean(rounded(), hole, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("({x}, {}): {e:?}", side * y))
                .unwrap();
            let report = cut.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "({x}, {}): {}", side * y, report.text);
            assert_eq!(cut.solid_count().unwrap(), 1, "({x}, {})", side * y);
            let v = volume(&cut);
            assert!(
                low < v && v < high,
                "({x}, {}): {v} not in {low}..{high}",
                side * y
            );
            volumes.push(v);
        }
        assert!(
            near(volumes[0], volumes[1]),
            "({x}, ±{y}): {volumes:?} differ by more than the mirror allows"
        );
    }
}

/// #18274: the r 2 ball cut flat at z 1.2 (a cap edge of radius 1.6), less a notch of radius
/// 0.19 from z -0.4 up to the cap, centred on the cap's edge just off the ball's seam meridian
/// so that its side passes `d` outside the corner (1.6, 0, 1.2) where the seam meets the cap's
/// edge, the operands through their records. The corner lies on the notch's top circle within
/// tolerance, and the vertex definition there moved it halfway to the circle, 5e-6 off the
/// seam: the seam edge's trim left the seam and the check refused the cut (face test 36). The
/// seam's corner now stays. The cut is one valid solid: the ball less its cap, less the
/// notch's share of it, which is the same wherever the notch's centre lies on the cap's edge:
/// over each radius ρ about z, the notch's arc at ρ times the ball's height there between the
/// bottom and the cap.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_notch_passing_within_a_tolerance_outside_a_balls_seam_corner_cuts_it() {
    all_fixes();
    let (big, cap, edge, r, bottom) = (2.0_f64, 1.2_f64, 1.6_f64, 0.19_f64, -0.4_f64);
    let h = big - cap;
    let capped = 4.0 / 3.0 * PI * det::powi(big, 3) - PI * h * h * (3.0 * big - h) / 3.0;
    let height = |rho: f64| (big * big - rho * rho).max(0.0).sqrt().min(cap) - bottom;
    let arc = |rho: f64| {
        2.0 * rho
            * det::acos(((rho * rho + edge * edge - r * r) / (2.0 * rho * edge)).clamp(-1.0, 1.0))
    };
    // (split at ρ = 1.6, where the height turns from the cap's to the ball's)
    let share = |step: f64| {
        tanh_sinh(|rho| height(rho) * arc(rho), edge - r, edge, step)
            + tanh_sinh(|rho| height(rho) * arc(rho), edge, edge + r, step)
    };
    let (coarse, fine) = (share(1.0 / 32.0), share(1.0 / 64.0));
    assert!((coarse - fine).abs() <= 1e-13 * fine, "{coarse} {fine}");
    let want = capped - fine;
    for d in [5e-6, 1e-5, 2e-5] {
        // the centre on the cap's edge at the angle that puts the corner r + d from it
        let angle = 2.0 * det::asin((r + d) / (2.0 * edge));
        let notch = rod(
            [edge * det::cos(angle), edge * det::sin(angle), bottom],
            r,
            cap - bottom,
        );
        let ball = make_sphere([0.0; 3], big).unwrap();
        let top = make_box([-3.0, -3.0, cap], [6.0, 6.0, 2.0]).unwrap();
        let capped_ball = boolean(ball, top, BooleanOp::Subtract).unwrap().unwrap();
        let res = boolean(
            round_tripped(&capped_ball),
            round_tripped(&notch),
            BooleanOp::Subtract,
        )
        .unwrap_or_else(|e| panic!("d {d}: {e:?}"))
        .unwrap_or_else(|| panic!("d {d}: the cut removed everything"));
        let report = res.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d {d}: {}", report.text);
        assert_eq!(res.solid_count().unwrap(), 1, "d {d}");
        // the ball, the cap, the notch's side and bottom. At d = 2e-5 the notch's top circle
        // crosses the cap's edge d / cos 3.40 deg = 2.0035e-5 from the seam's corner C (the
        // chord from C to the notch's centre, of length r + d on the cap's circle of radius
        // R = 1.6, meets the circle's tangent at C at an angle of cosine
        // sqrt(1 - ((r + d) / 2R)^2) = 0.99824; MEASURED 2.0035e-5 between the two
        // vertices), past the body's 2e-5 tolerance: the crossing and the corner are two
        // vertices, with the cap edge's 2.0035e-5 piece between them, an edge and a vertex
        // more. (The kernel merged them before, raising the corner's tolerance to 8e-5 and
        // moving it 1.8e-7 off the corner. A crossing 1.0018 tolerances away is on the
        // tolerance's edge, where rounding decides; det's maths now keeps both points where
        // they are.)
        let counts: [usize; 3] = if d < 2e-5 { [4, 8, 6] } else { [4, 9, 7] };
        assert_eq!(res.counts().unwrap(), counts, "d {d}");
        // the seam meridian: radius 2 about the origin in the xz plane, on +x
        let (gap, tol) = seam_vertex_gap(&res, [edge, 0.0, cap], |[x, y, z]| {
            det::hypot(y, det::hypot(x, z) - big)
        });
        assert!(gap <= tol, "d {d}: the seam's corner is {gap} off the seam");
        let v = volume(&res);
        assert!((v - want).abs() <= 1e-8 * want, "d {d}: {v} vs {want}");
    }
}

/// #18689: a ring revolved a whole turn about z from a profile in the yz plane (the r 6
/// ball's own arc from its equator down to z -2, the line out to r 6 and up to the equator),
/// joined to that ball, both through their records as SolidCraft hands them on. The revolve
/// axis is `off` along y from the ball's centre: the arc's centre is that far from the axis,
/// so the revolve turns the arc into a sphere centred on the axis, the ball's own sphere
/// moved by `off`. With the axis 3e-9 to 1e-7 off, within tolerance, the join was refused
/// ("Face Near missing Seam", face test 36); at 0 and 1e-6 it joined. Every offset is one
/// valid solid with the faces, edges and vertices of the join about the centre. Its volume is
/// the ball's plus the ring's outside it: the ring's wall has radius 6 + `off` about the axis
/// and holds every section of the ball between z -2 and 0, so the join adds
/// ∫₋₂⁰ π((6 + off)² - (36 - z²)) dz to 4/3·π·6³: 288π + 8π/3 + 2π·off·(12 + off).
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops geometry
fn a_ring_turned_about_an_axis_within_tolerance_of_a_balls_centre_joins_it() {
    all_fixes();
    let end = det::asin(1.0_f64 / 3.0);
    let (rim, corner) = ([0.0, -6.0 * det::cos(end), -2.0], [0.0, -6.0, -2.0]);
    let profile = [
        // from (0, -6, 0) down the ball to the rim at z -2
        Curve::Arc {
            center: [0.0; 3],
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, -1.0, 0.0],
            radius: 6.0,
            start: 0.0,
            end,
        },
        Curve::Line {
            start: rim,
            end: corner,
        },
        Curve::Line {
            start: corner,
            end: [0.0, -6.0, 0.0],
        },
    ];
    let mut about_the_centre = None;
    for off in [0.0, 3e-9, 1e-8, 1e-7, 1e-6] {
        let ball = make_sphere([0.0; 3], 6.0).unwrap();
        let ring = revolve(&profile, [0.0, off, 0.0], [0.0, 0.0, 1.0], TAU, true)
            .unwrap_or_else(|e| panic!("off {off}: {e:?}"));
        let r = boolean(round_tripped(&ball), round_tripped(&ring), BooleanOp::Union)
            .unwrap_or_else(|e| panic!("off {off}: {e:?}"))
            .unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "off {off}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "off {off}");
        let counts = r.counts().unwrap();
        assert_eq!(counts, *about_the_centre.get_or_insert(counts), "off {off}");
        let want = 288.0 * PI + 8.0 * PI / 3.0 + 2.0 * PI * off * (12.0 + off);
        let v = volume(&r);
        assert!((v - want).abs() <= 1e-9 * want, "off {off}: {v} vs {want}");
    }
}

/// `b` as a record whose tolerances (the body's, every edge's and vertex's) are all
/// `tolerance`, as a file read at that tolerance gives it.
fn read_at(b: &Body, tolerance: f64) -> Body {
    fn set(v: &mut Value, t: f64) {
        match v {
            Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    if k == "tolerance" {
                        *x = serde_json::json!(t);
                    } else {
                        set(x, t);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| set(x, t)),
            _ => {}
        }
    }
    let (r, _) = b.to_record().unwrap();
    let mut v = serde_json::to_value(&r).unwrap();
    set(&mut v, tolerance);
    let r: Record = serde_json::from_value(v).unwrap();
    Body::from_record(&r, true).unwrap().0
}

/// solidcore#3292: a body read at a file's round tolerance (0.01 mm) joined by one with an
/// edge of 3 um, as a nameplate's plate and a letter read finer for its own short edges. The
/// result took the plate's tolerance, the short edge's ends merged and its side face's edges
/// ran together (`SmFace` test #34, partially coincident edges). The plate's geometry meets
/// the letter's tolerance, so the boolean reads it at that one: the result is valid and keeps
/// the short edge.
///
/// The plate 20 x 20 x 5; on it, from z = 5 to 10, the prism over (5, 5), (15, 5), (15, 12),
/// (10.0015, 15), (9.9985, 15), (5, 12): a 10 x 7 rectangle and, above it, a trapezoid 3 high
/// between widths 10 and 0.003, 70 + 3 (10 + 0.003) / 2 = 85.0045 in area. Volume
/// 2000 + 5 * 85.0045 = 2425.0225.
#[test]
fn a_short_edge_joined_onto_a_body_read_coarser_is_kept() {
    let v = |x: f64, y: f64| Vec2 { x, y };
    let corners = [
        v(5.0, 5.0),
        v(15.0, 5.0),
        v(15.0, 12.0),
        v(10.0015, 15.0),
        v(9.9985, 15.0),
        v(5.0, 12.0),
    ];
    let region = Region2 {
        outer: Loop2::polygon(&corners),
        holes: vec![],
    };
    let letter = read_at(
        &extrude_planar_regions(&Plane::XY, &[region], 5.0, 10.0).unwrap(),
        0.25 * 0.003,
    );
    for plate_tolerance in [0.01, 0.0001] {
        let plate = read_at(
            &make_box([0.0, 0.0, 0.0], [20.0, 20.0, 5.0]).unwrap(),
            plate_tolerance,
        );
        for (a, b) in [
            (letter.copy().unwrap(), plate.copy().unwrap()),
            (plate.copy().unwrap(), letter.copy().unwrap()),
        ] {
            let r = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
            let report = r.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{plate_tolerance}: {}", report.text);
            // the short edge, at the top and at the foot: from (9.9985, 15) to (10.0015, 15)
            let (rec, _) = r.to_record().unwrap();
            let at = |p: [f64; 3], x: f64| (p[0] - x).abs() < 1e-9 && (p[1] - 15.0).abs() < 1e-9;
            let short = rec
                .edges
                .iter()
                .filter(|e| {
                    let [p, q] = e.vertices;
                    let (p, q) = (
                        rec.vertices[p as usize].point,
                        rec.vertices[q as usize].point,
                    );
                    (at(p, 9.9985) && at(q, 10.0015)) || (at(p, 10.0015) && at(q, 9.9985))
                })
                .count();
            assert_eq!(short, 2, "{plate_tolerance}");
            let want = 2000.0 + 5.0 * 85.0045;
            let got = volume(&r);
            assert!(near(got, want), "{plate_tolerance}: {got} vs {want}");
        }
    }
}

/// A closed polyhedron record from its corners and its faces, each a cycle of corner indices
/// counter-clockwise seen from outside: planar faces (each on the plane through its first
/// corner, its second and its last), straight edges and pcurves. An edge's line runs between
/// its two corners, but where `curve_ends` has `(corner, other, point)` the line of the edge
/// from `corner` to `other` ends at `point` at `corner`'s end. Every tolerance is `tolerance`,
/// but a corner's in `corner_tolerances`.
fn polyhedron(
    corners: &[[f64; 3]],
    cycles: &[&[usize]],
    tolerance: f64,
    corner_tolerances: &[(usize, f64)],
    curve_ends: &[(usize, usize, [f64; 3])],
) -> Record {
    use solidcore_record::brep::{
        Curve as Curve3, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace, Region,
        Shell, Vertex, VERSION,
    };
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |a: [f64; 3]| {
        let n = det::sqrt(dot(a, a));
        [a[0] / n, a[1] / n, a[2] / n]
    };
    let end_at = |c: usize, other: usize| {
        curve_ends
            .iter()
            .find(|&&(a, b, _)| (a, b) == (c, other))
            .map_or(corners[c], |&(_, _, p)| p)
    };
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<EdgeUseRef>> = Vec::new();
    let mut faces = Vec::new();
    for (fi, cycle) in cycles.iter().enumerate() {
        let o = corners[cycle[0]];
        let x = unit(sub(corners[cycle[1]], o));
        let z = unit(cross(x, sub(corners[cycle[cycle.len() - 1]], o)));
        let y = cross(z, x);
        let uv = |p: [f64; 3]| [dot(sub(p, o), x), dot(sub(p, o), y)];
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut edges = Vec::new();
        for (k, &a) in cycle.iter().enumerate() {
            let b = cycle[(k + 1) % cycle.len()];
            let (e, forward) = if let Some(e) = ends.iter().position(|&end| end == (b, a)) {
                (e, false)
            } else {
                ends.push((a, b));
                uses.push(Vec::new());
                (ends.len() - 1, true)
            };
            uses[e].push(EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: k as u32,
                upper: !forward,
            });
            let (s, t) = ends[e];
            let (ps, pt) = (uv(end_at(s, t)), uv(end_at(t, s)));
            for p in [ps, pt] {
                for i in 0..2 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
            edges.push(OrientedEdge {
                edge: e as u32,
                forward,
                pcurve: Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![ps, pt],
                },
            });
        }
        faces.push(Face {
            nurbs: None,
            surface: Surface::Plane {
                origin: o,
                u_axis: x,
                v_axis: y,
            },
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    // the vertices in the order the edges first reach them (the record's canonical order)
    let corner_tolerance = |c: usize| {
        corner_tolerances
            .iter()
            .find(|&&(i, _)| i == c)
            .map(|&(_, t)| t)
    };
    let mut order: Vec<usize> = Vec::new();
    let mut number = |c: usize| {
        if let Some(i) = order.iter().position(|&o| o == c) {
            i as u32
        } else {
            order.push(c);
            order.len() as u32 - 1
        }
    };
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(s, t), uses)| Edge {
            nurbs: None,
            curve: Curve3::Line {
                start: end_at(s, t),
                end: end_at(t, s),
            },
            interval: [0.0, 1.0],
            vertices: [number(s), number(t)],
            tolerance,
            uses,
        })
        .collect();
    let vertices = order
        .iter()
        .map(|&c| Vertex {
            point: corners[c],
            tolerance: corner_tolerance(c).unwrap_or(tolerance),
        })
        .collect();
    Record {
        version: VERSION,
        tolerance,
        regions: vec![
            Region {
                shells: vec![0],
                void: false,
            },
            Region {
                shells: vec![0],
                void: false,
            },
        ],
        shells: vec![Shell::Faces {
            faces: (0..cycles.len() as u32)
                .map(|face| OrientedFace {
                    face,
                    forward: true,
                })
                .collect(),
            wires: vec![],
        }],
        faces,
        edges,
        vertices,
    }
}

/// tangency-labs/solidcraft#4102: a part whose corner is one vertex with a tolerance wider than
/// the body's (an imported corner off its edges' ends, its gap covered, as Repair leaves one),
/// cut against the same part built with an edge shorter than that tolerance at the corner. The
/// tolerance says the corner's exact point lies anywhere in its ball, and the short edge lies
/// wholly in it: one point in the result. The boolean paired the corner with both of the
/// edge's ends and refused the merged vertex for reaching the edge's other end ("a merged
/// vertex needs tolerance ... which reaches a vertex it does not bound"); the short edge is now
/// squeezed into one vertex before the boolean.
///
/// The part is the 10 mm cube with its top front edge (y = 10, z = 10) and its right front edge
/// (x = 10, y = 10) chamfered 1 mm: the planes y + z = 19 and x + y = 19. Its right face leans
/// in by `t` = 1.06e-5 (x = 10 - t z), so the right face, the top chamfer and the side chamfer
/// meet at q = (10 - t z2, 19 - z2, z2), z2 = 10 / (1 + t), 1.5e-4 from p = (10 - 10 t, 9, 10),
/// where the right face, the top and the top chamfer meet: built, the right face has the edge
/// p q, 1.5e-4 long, as a chamfer leaves one. The other part has one vertex at the middle of
/// p and q, of record tolerance 4e-4 (a zone of 2e-4, twice its 7.5e-5 gaps and more), where
/// its four edges' lines still end at p or q and its faces lie on the same planes. The two are
/// one part within their tolerances, so each takes the other away whole.
#[test]
fn a_part_less_itself_with_a_short_edge_inside_its_corners_tolerance_is_empty() {
    all_fixes();
    let t = 1.06e-5;
    let z2 = 10.0 / (1.0 + t);
    let (p, q) = ([10.0 - 10.0 * t, 9.0, 10.0], [10.0 - t * z2, 19.0 - z2, z2]);
    let mid = [
        0.5 * (p[0] + q[0]),
        0.5 * (p[1] + q[1]),
        0.5 * (p[2] + q[2]),
    ];
    let corners = |p: [f64; 3], q: [f64; 3]| {
        [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 9.0, 0.0],
            [9.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0 - 10.0 * t, 0.0, 10.0],
            p,
            [0.0, 9.0, 10.0],
            [9.0, 10.0, 9.0],
            [0.0, 10.0, 9.0],
            q,
        ]
    };
    let built = polyhedron(
        &corners(p, q),
        &[
            &[0, 4, 3, 2, 1],   // bottom
            &[5, 6, 7, 8],      // top
            &[0, 1, 6, 5],      // back
            &[0, 5, 8, 10, 4],  // left
            &[4, 10, 9, 3],     // front
            &[8, 7, 11, 9, 10], // top chamfer
            &[3, 9, 11, 2],     // side chamfer
            &[1, 2, 11, 7, 6],  // right
        ],
        2e-5,
        &[],
        &[],
    );
    // the same faces with p and q one corner (7), each face's plane through corners left as built
    let one_corner = polyhedron(
        &corners(mid, mid),
        &[
            &[0, 4, 3, 2, 1],
            &[5, 6, 7, 8],
            &[0, 1, 6, 5],
            &[0, 5, 8, 10, 4],
            &[4, 10, 9, 3],
            &[10, 8, 7, 9],
            &[3, 9, 7, 2],
            &[1, 2, 7, 6],
        ],
        2e-5,
        &[(7, 4e-4)],
        &[(7, 6, p), (7, 8, p), (7, 9, q), (7, 2, q)],
    );
    let built = Body::from_record(&built, true).unwrap().0;
    let one_corner = Body::from_record(&one_corner, true).unwrap().0;
    assert_eq!(built.counts().unwrap(), [8, 18, 12]);
    assert_eq!(one_corner.counts().unwrap(), [8, 17, 11]);
    for (name, body) in [("built", &built), ("one corner", &one_corner)] {
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{name}: {}", report.text);
    }
    for (a, b) in [(&one_corner, &built), (&built, &one_corner)] {
        let r = boolean(a.copy().unwrap(), b.copy().unwrap(), BooleanOp::Subtract).unwrap();
        assert!(r.is_none(), "{:?}", r.map(|r| volume(&r)));
    }
}

/// The lower rim of the clipped sphere has radius sqrt(10² − 6²) = 8. A bore starting
/// in that face opens to the exterior even when its rim is only one tolerance inside.
/// The volume alone cannot distinguish the opening from a sealed cylindrical void.
/// Once the rims are farther apart than their coincidence tolerance, an inner bore
/// leaves an annulus and an outer bore meets the sphere at z = −sqrt(10² − radius²).
#[test]
fn a_bore_starting_at_a_clipped_spheres_rim_opens_the_bottom() {
    use std::f64::consts::FRAC_1_SQRT_2;

    let sphere = make_sphere([0.0; 3], 10.0).unwrap();
    let above = make_box([-11.0, -11.0, 7.0], [22.0, 22.0, 11.0]).unwrap();
    let upper = boolean(sphere, above, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    check_clipped_sphere_bores(
        &upper,
        -6.0,
        &[
            -1e-5, -1e-4, -2e-5, -1.5e-5, -1.25e-5, -5e-6, 0.0, 1.01e-5, 1.1e-5, 1.25e-5, 1.5e-5,
            2e-5,
        ],
        [1.0, 0.0, 0.0],
    );
    // Rotating the seam rotates the rational tangent hull outside the face box.
    // The bottom face still has the analytic annular area checked below.
    check_clipped_sphere_bores(&upper, -6.0, &[-2e-5], [FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0]);
    // At z = −8 the true section is within a tolerance of the cutter's cap,
    // while the old rim is more than a tolerance from the cutter's wall.
    check_clipped_sphere_bores(&upper, -8.0, &[1.25e-5], [1.0, 0.0, 0.0]);
}

#[allow(clippy::disallowed_methods)] // the test's closed forms
fn check_clipped_sphere_bores(upper: &Body, base_z: f64, offsets: &[f64], reference: [f64; 3]) {
    let z = [0.0, 0.0, 1.0];
    let below = make_box([-11.0, -11.0, base_z - 11.0], [22.0, 22.0, 11.0]).unwrap();
    let target = boolean(upper.copy().unwrap(), below, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let target_volume = volume(&target);
    let rim = (100.0 - base_z * base_z).sqrt();
    for &offset in offsets {
        let radius = rim + offset;
        let circle = Curve::Arc {
            center: [0.0, 0.0, base_z],
            axis: z,
            reference,
            radius,
            start: 0.0,
            end: TAU,
        };
        let bore = extrude(&[circle], z, -base_z, 0.0, DraftCorner::default(), true).unwrap();
        let cut = boolean(target.copy().unwrap(), bore, BooleanOp::Subtract)
            .map_err(|error| (base_z, offset, error))
            .unwrap()
            .unwrap();
        let (record, order) = cut
            .to_record()
            .map_err(|error| (base_z, offset, error))
            .unwrap();
        if offset.abs() > 1e-5 {
            let bottom: Vec<_> = record
                .faces
                .iter()
                .enumerate()
                .filter(|(_, face)| match &face.surface {
                    Surface::Plane { origin, .. } | Surface::PlaneThrough { origin, .. } => {
                        (origin[2] - base_z).abs() < 1e-8
                    }
                    _ => false,
                })
                .map(|(i, _)| i)
                .collect();
            if offset < 0.0 {
                let area: f64 = bottom
                    .iter()
                    .map(|&face| cut.face_area(&order, face, 1e-10).unwrap())
                    .sum();
                let want = PI * (rim * rim - radius * radius);
                assert!(
                    (area - want).abs() < 1e-8,
                    "z={base_z}, offset {offset}: bottom area {area}, expected {want}"
                );
            } else {
                assert!(
                    bottom.is_empty(),
                    "z={base_z}, offset {offset}: bottom faces {bottom:?}"
                );
                let lowest = record
                    .vertices
                    .iter()
                    .map(|v| v.point[2])
                    .fold(f64::INFINITY, f64::min);
                let height = -(100.0 - radius * radius).sqrt();
                assert!(
                    (lowest - height).abs() < 1e-8,
                    "z={base_z}, offset {offset}: lowest vertex {lowest}, expected {height}"
                );
            }
        }
        // Both rays see the ceiling except where the wider inset leaves material at the rim.
        let near_rim = rim - 5e-5;
        let rim_hit_z = if near_rim > radius { base_z } else { 0.0 };
        for (x, height) in [(0.0, 0.0), (near_rim, rim_hit_z)] {
            let hit = cut
                .face_hit_by_ray(&order, [x, 0.0, base_z - 1.0], z)
                .unwrap()
                .unwrap();
            assert!(
                (hit.point[2] - height).abs() < 1e-8,
                "z={base_z}, offset {offset}, x {x}: {:?}",
                hit.point
            );
        }
        assert_eq!(record.shells.len(), 1, "z={base_z}, offset {offset}");
        // Beyond the rim the tool includes a thin slice outside the sphere.
        let z0 = (100.0 - radius * radius).sqrt().min(-base_z);
        let h = -base_z - z0;
        let want = target_volume + PI * radius * radius * base_z + PI * h * h * (z0 + h / 3.0);
        assert!(near(volume(&cut), want), "z={base_z}, offset {offset}");
        let check = cut.check(CheckLevel::All).unwrap();
        assert!(
            check.is_valid(),
            "z={base_z}, offset {offset}: {}",
            check.text
        );
    }
}

/// The area two circles of radii `a` and `b` whose centres are `d` apart have in common.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn circles_common_area(a: f64, b: f64, d: f64) -> f64 {
    if d >= a + b {
        return 0.0;
    }
    if d <= (a - b).abs() {
        return PI * det::powi(a.min(b), 2);
    }
    let ta = det::acos((d * d + a * a - b * b) / (2.0 * d * a));
    let tb = det::acos((d * d + b * b - a * a) / (2.0 * d * b));
    a * a * ta + b * b * tb - 0.5 * ((-d + a + b) * (d + a - b) * (d - a + b) * (d + a + b)).sqrt()
}

/// A ball of radius 2 cut flat at z = 1.2, then drilled by a cylinder of radius 0.19 from
/// z = -0.4 up to the flat, whose wall passes `d` outside the flat rim's vertex (1.6, 0, 1.2)
/// on the sphere's seam: the vertex is `d` inside the tool (tangency-labs/solidcore#3339, the
/// Dutchman stress item S0314). For d within the tolerance the wall/sphere curve runs from the
/// rim, within d of the seam, down to where it crosses the seam (2.8e-4 below the vertex at
/// d = 1e-5): that run was taken for a curve mislabelled as on the seam and removed, and
/// nothing else meets the sphere there, since the seam has the sphere on both sides. The
/// wall was left open there and the cut came back empty or not closed for d = 5e-6 to
/// 1.5e-5. Each cut is one valid solid of the volume of the ball, less its cap of height 0.8
/// (π h² (3R − h) / 3), less the part of the cylinder inside the ball, the integral over z of
/// the area the drill's circle has in common with the ball's section of radius √(4 − z²): the
/// cylinder's whole area below z0, where √(4 − z0²) = ρ + 0.19 for its axis ρ from the ball's,
/// and a lens above, integrated by Simpson's rule on each side of z0 (20000 steps each: its
/// error is far inside the check's 1e-7). d = 1e-6 and 2e-5 are not covered: the run is then
/// within a tolerance of the vertex, or starts just past it, and those still fail `SmFace`
/// tests 29 and 31.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_drill_grazing_the_seam_vertex_of_a_cut_balls_rim_cuts_it() {
    all_fixes();
    let (big, r, flat, bottom): (f64, f64, f64, f64) = (2.0, 0.19, 1.2, -0.4);
    let vertex = [(big * big - flat * flat).sqrt(), 0.0];
    // the direction from the vertex to the drill's axis (the issue's placement)
    let (ux, uy): (f64, f64) = (-0.011_280_0, 0.189_655_0);
    let n = (ux * ux + uy * uy).sqrt();
    let (ux, uy) = (ux / n, uy / n);
    let simpson = |f: &dyn Fn(f64) -> f64, a: f64, b: f64| {
        let n = 20_000;
        let h = (b - a) / f64::from(n);
        let mut s = f(a) + f(b);
        for i in 1..n {
            s += f(a + h * f64::from(i)) * if i % 2 == 1 { 4.0 } else { 2.0 };
        }
        s * h / 3.0
    };
    let cap = PI * det::powi(big - flat, 2) * (3.0 * big - (big - flat)) / 3.0;
    for d in [-1e-5, 0.0, 5e-6, 1e-5, 1.5e-5, 4e-5, 1e-4] {
        let axis = [vertex[0] + (r - d) * ux, vertex[1] + (r - d) * uy];
        let rho = det::hypot(axis[0], axis[1]);
        let section = |z: f64| circles_common_area(r, (big * big - z * z).sqrt(), rho);
        let z0 = (big * big - det::powi(rho + r, 2)).sqrt();
        let drilled = PI * r * r * (z0 - bottom) + simpson(&section, z0, flat);
        let want = 4.0 / 3.0 * PI * det::powi(big, 3) - cap - drilled;
        let ball = make_sphere([0.0; 3], big).unwrap();
        let block = make_box([-3.0, -3.0, flat], [6.0, 6.0, 2.0]).unwrap();
        let cut = boolean(ball, block, BooleanOp::Subtract).unwrap().unwrap();
        let drill =
            solidcore_ops::make_cylinder([axis[0], axis[1], bottom], r, flat - bottom).unwrap();
        let got = boolean(cut, drill, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("d {d}: {e:?}"))
            .unwrap_or_else(|| panic!("d {d}: empty"));
        let report = got.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d {d}: {}", report.text);
        assert_eq!(got.solid_count().unwrap(), 1, "d {d}");
        assert!(got.is_manifold_solid().unwrap(), "d {d}");
        let v = volume(&got);
        assert!((v - want).abs() <= 1e-7 * want, "d {d}: {v} vs {want}");
    }
}

/// #17527's cut as SolidCraft passed it: a part with a 2.1 mm hole, less a revolved counterbore
/// (a 4.25 mm bore, a 45° cone down to the hole's radius, a disc closing it). The sketch's revolve
/// axis is 1.19e-5 off the hole's axis, so the tool's rim (radius 2.1000073) lies 4.6e-6 to
/// 1.9e-5 from the hole's wall: in it, within the rim's tolerance, but nowhere within the proto
/// topology's. The cone and the disc each meet the wall along the rim in a curve of their own.
/// Their overlapping proto edges were replaced by the rim classified within half the zone
/// tolerance, which found it nowhere in the wall, so the cut failed in `make_faceuse`; with the
/// rim classified within its own tolerance, a piece of the disc's circle outside the overlap
/// stayed beside its replacement and was related twice ("another entity is already related").
/// The cut is one valid solid, the same as the cut by the tool moved onto the hole's axis.
#[test]
fn a_traced_revolved_counterbore_a_hair_off_the_holes_axis_cuts_the_part() {
    all_fixes();
    let body = traced_operands("issue_17527_revolve_cut_round_edge");
    let cut = |dy: f64| {
        let tool = body("tool");
        tool.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, dy, 0.0, 1.0],
        ])
        .unwrap();
        boolean(body("target"), tool, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    // the tool moved by the offset of its axis from the hole's: no rim off the wall
    let want = cut(1.1866e-5).volume(1e-9).unwrap();
    let r = cut(0.0);
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    // the part's 41 faces (the hole's wall now ends at the rim), the bore and the cone
    assert_eq!(r.counts().unwrap(), [43, 104, 65]);
    let v = r.volume(1e-9).unwrap();
    assert!(
        (v - want).abs() < 1e-3,
        "volume {v}, on the hole's axis {want}"
    );
}

/// #23204: the part and the tool a 360° revolve cut is handed, after the profile's corner
/// arc ends were rounded to 9 decimals (2.5e-10 mm off the arcs). The cut itself builds one
/// body; SMLib's check used to refuse it at Face->Vertex, because the vertex's UV drop named
/// the seam's far side, outside a face that stops short of it. The check must read that drop
/// on the face's own chart, and the cut must stay one valid solid of the unrounded profile's
/// volume, 15724.04351 mm3, with 18 faces, 43 edges and 27 vertices.
#[test]
fn a_revolve_cut_with_its_profiles_arc_ends_rounded_is_valid() {
    all_fixes();
    let body = traced_operands("issue_23204_rounded_revolve_cut");
    let cut = boolean(body("part"), body("tool"), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(cut.solid_count().unwrap(), 1);
    assert_eq!(cut.counts().unwrap(), [18, 43, 27]);
    let v = cut.volume(1e-9).unwrap();
    assert!((v - 15724.04351).abs() < 1e-3, "volume {v}");
}

/// #20422: two curved spline pockets meeting diagonally at the crossing (4, 5) leave a vertical
/// self-touching pinch edge along (4, 5, 3)..(4, 5, 4) whose curve is a degree-1 `Record::Spline`.
/// Through a record round trip, `split_touching` writes two copies of that edge; before the fix,
/// `curve::from_parameters` marked clamped polynomial splines rational (`w = 1.0` instead of
/// `NOW`), so `glue_self_touching_edges` and `edges_coincide` both refused them (`certified_hausdorff`
/// rejects rational curves) and cutting the third adjacent pocket N failed in `relate`.
///
/// Closed-form areas (depth 1 on the [0, 10] × [0, 10] × [0, 4] box of volume 400):
/// - L (x ∈ [3, 4], between y = 2 + 4u - u² and y = 8 - 4u + u²): ∫₀¹ (6 - 8u + 2u²) du = 8/3
/// - M (x ∈ [4, 6], between y = 5 - 4t(1-t) and y = 5 + 4t(1-t), dx/dt = 2): 16/6 = 8/3
/// - N (x ∈ [3, 5], up to y = 8 above L's top and M's left half-top): 5/3 + 7/3 = 4
///
/// Remaining volume: 400 - 28/3 = 1172/3.
#[test]
fn curved_pockets_touching_along_a_vertical_spline_edge_cut_after_round_trip() {
    all_fixes();
    let z = 3.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], z],
        end: [b[0], b[1], z],
    };
    let quad = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| Curve::Nurbs {
        degree: 2,
        points: vec![
            [a[0], a[1], z, 1.0],
            [b[0], b[1], z, 1.0],
            [c[0], c[1], z, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    let tool = |curves: &[Curve]| {
        extrude(
            curves,
            [0.0, 0.0, 1.0],
            1.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let region_l = tool(&[
        line([3.0, 8.0], [3.0, 2.0]),
        quad([3.0, 2.0], [3.5, 4.0], [4.0, 5.0]),
        quad([4.0, 5.0], [3.5, 6.0], [3.0, 8.0]),
    ]);
    let region_m = tool(&[
        quad([4.0, 5.0], [5.0, 3.0], [6.0, 5.0]),
        quad([6.0, 5.0], [5.0, 7.0], [4.0, 5.0]),
    ]);
    let region_n = tool(&[
        quad([3.0, 8.0], [3.5, 6.0], [4.0, 5.0]),
        quad([4.0, 5.0], [4.5, 6.0], [5.0, 6.0]),
        line([5.0, 6.0], [5.0, 8.0]),
        line([5.0, 8.0], [3.0, 8.0]),
    ]);

    let block = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 4.0]).unwrap();
    let after_l = round_tripped(
        &boolean(block, region_l, BooleanOp::Subtract)
            .unwrap()
            .unwrap(),
    );
    let after_m_raw = boolean(after_l, region_m, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // Verify the exported record actually has the two duplicate vertical `Spline` edges at (4, 5).
    let (rec, _) = after_m_raw.to_record().unwrap();
    let at_pinch = |p: [f64; 3]| (p[0] - 4.0).abs() < 1e-9 && (p[1] - 5.0).abs() < 1e-9;
    let pinch_splines = rec
        .edges
        .iter()
        .filter(|e| {
            let [a, b] = e.vertices;
            at_pinch(rec.vertices[a as usize].point)
                && at_pinch(rec.vertices[b as usize].point)
                && matches!(e.curve, solidcore_record::brep::Curve::Spline { .. })
        })
        .count();
    assert_eq!(
        pinch_splines, 2,
        "expected 2 duplicate vertical Spline pinch edges at (4, 5)"
    );

    let after_m = Body::from_record(&rec, true).unwrap().0;
    let r = boolean(after_m, region_n, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    assert!(r.is_manifold_solid().unwrap());
    let want = 400.0 - 28.0 / 3.0;
    let got = volume(&r);
    assert!(near(got, want), "volume {got} vs closed form {want}");
}

/// #10564's bracket, an L section extruded 69 along y (floor x in [0, 86], z in [0, 10]; wall
/// x in [0, 10], z in [0, 45]; volume 1210 * 69), and a rib, the section through `corners`
/// (x, z) extruded 10 from y = 45, with the section's area by the shoelace formula.
fn bracket_and_rib(corners: &[[f64; 2]]) -> (Body, Body, f64) {
    let section = |y: f64, corners: &[[f64; 2]]| -> Vec<Curve> {
        (0..corners.len())
            .map(|i| {
                let [a, b] = [corners[i], corners[(i + 1) % corners.len()]];
                Curve::Line {
                    start: [a[0], y, a[1]],
                    end: [b[0], y, b[1]],
                }
            })
            .collect()
    };
    let solid = |curves: &[Curve], length: f64| {
        extrude(
            curves,
            [0.0, 1.0, 0.0],
            length,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let bracket = solid(
        &section(
            0.0,
            &[
                [0.0, 0.0],
                [86.0, 0.0],
                [86.0, 10.0],
                [10.0, 10.0],
                [10.0, 45.0],
                [0.0, 45.0],
            ],
        ),
        69.0,
    );
    let rib = solid(&section(45.0, corners), 10.0);
    let area = (0..corners.len())
        .map(|i| {
            let [a, b] = [corners[i], corners[(i + 1) % corners.len()]];
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0;
    assert!(
        near(volume(&bracket), 1210.0 * 69.0),
        "{}",
        volume(&bracket)
    );
    assert!(near(volume(&rib), 10.0 * area.abs()), "{}", volume(&rib));
    (bracket, rib, 10.0 * area.abs())
}

/// The sliver notch of #10564's rib sketches: how far apart its two edges are at their far ends.
const NOTCH: f64 = 0.0007;

/// `boolean` of #10564's bracket and a rib, checked: one valid solid of volume `want`.
fn bracket_rib_boolean(corners: &[[f64; 2]], op: BooleanOp, want: impl Fn(f64) -> f64) -> Body {
    let (bracket, rib, rib_volume) = bracket_and_rib(corners);
    let r = boolean(bracket, rib, op).unwrap().unwrap();
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    let want = want(rib_volume);
    assert!(near(volume(&r), want), "volume {} vs {want}", volume(&r));
    r
}

/// #10564: a rib joined to a bracket, lying on its floor, filling x in [7.5, 10] inside its
/// wall, with a sketch's sliver notch: the slab's top z = 20 - d and the gusset's underside from
/// (10, 20 - d) to (35, 20), d = 0.0007, meet at a tip on the wall face x = 10. The line where
/// the rib's sides y = 45 and y = 55 cross the wall face runs through the tip. There the two
/// edges leave a hair apart, and the vertex sector, whose "too small to be inside" rule took the
/// unsigned angle between them, read the turn round the tip, all of it the rib's, as the sliver:
/// outside from both directions. The line was dropped, the wall face was not split, and the union
/// deleted the bracket ("the union deleted face .. and the solid it bounded merged into the
/// outside"). It is one valid solid of 1210 * 69 + 10 * (1160 - 63.5 d) - 875: the rib's section
/// 87.5 + 76 (10 - d) + 12.5 (25 + d), less its part inside the wall, 2.5 * 35 * 10.
#[test]
fn a_rib_whose_sketch_notch_ends_on_the_bracket_wall_joins_it() {
    all_fixes();
    let d = NOTCH;
    let rib = [
        [7.5, 10.0],
        [86.0, 10.0],
        [86.0, 20.0 - d],
        [10.0, 20.0 - d],
        [35.0, 20.0],
        [10.0, 45.0],
        [7.5, 45.0],
    ];
    let r = bracket_rib_boolean(&rib, BooleanOp::Union, |v| {
        assert!(near(v, 10.0 * (1160.0 - 63.5 * d)), "{v}");
        1210.0 * 69.0 + v - 875.0
    });
    // faces: the two ends, x = 0, z = 0, x = 86 (the plate's and the rib's ends one face), the
    // floor and the wall's inner face each side of the rib (4), the wall's top, the rib's slab
    // top, notch underside and gusset, and each rib side as two faces (slab and gusset), which
    // meet only at the notch's tip: 17; V - E + F = 2
    assert_eq!(r.counts().unwrap(), [17, 39, 24]);
}

/// #10564's rib with its gusset reaching z = 60, above the wall: the wall's top edge crosses the
/// rib's sides above the notch's tip, so the line through the tip ends on that edge, not at a
/// vertex of the rib. One valid solid of 1210 * 69 + 10 * (1385 - 63.5 d) - 875.
#[test]
fn a_tall_rib_whose_sketch_notch_ends_on_the_bracket_wall_joins_it() {
    all_fixes();
    let d = NOTCH;
    let rib = [
        [7.5, 10.0],
        [86.0, 10.0],
        [86.0, 20.0 - d],
        [10.0, 20.0 - d],
        [35.0, 20.0],
        [10.0, 60.0],
        [7.5, 60.0],
    ];
    let r = bracket_rib_boolean(&rib, BooleanOp::Union, |v| {
        assert!(near(v, 10.0 * (1385.0 - 63.5 * d)), "{v}");
        1210.0 * 69.0 + v - 875.0
    });
    // V - E + F = 2
    assert_eq!(r.counts().unwrap(), [19, 47, 30]);
}

/// #10564's rib with two sliver notches whose tips lie on the wall face, at z = 20 - d and
/// 30 - d, so a stretch of the line through them runs between two tips. Its union, difference
/// and intersection with the bracket are the solids they are: the rib's part inside the wall is
/// 2.5 * 35 * 10 = 875 whatever the notches, so union 1210 * 69 + rib - 875, difference
/// 1210 * 69 - 875 and intersection 875.
#[test]
fn a_rib_with_two_sketch_notches_on_the_bracket_wall_combines_with_it() {
    all_fixes();
    let d = NOTCH;
    let rib = [
        [7.5, 10.0],
        [86.0, 10.0],
        [86.0, 20.0 - d],
        [10.0, 20.0 - d],
        [35.0, 20.0],
        [35.0, 30.0 - d],
        [10.0, 30.0 - d],
        [35.0, 30.0],
        [10.0, 45.0],
        [7.5, 45.0],
    ];
    // each V - E + F = 2; the difference and the intersection hold no edge of the notches' tips
    // on the wall: the intersection is the box [7.5, 10] x [45, 55] x [10, 45]
    let union = bracket_rib_boolean(&rib, BooleanOp::Union, |v| 1210.0 * 69.0 + v - 875.0);
    assert_eq!(union.counts().unwrap(), [22, 50, 30]);
    let difference = bracket_rib_boolean(&rib, BooleanOp::Subtract, |_| 1210.0 * 69.0 - 875.0);
    assert_eq!(difference.counts().unwrap(), [12, 30, 20]);
    let intersection = bracket_rib_boolean(&rib, BooleanOp::Intersect, |_| 875.0);
    assert_eq!(intersection.counts().unwrap(), [6, 12, 8]);
}

/// #15449: a wall [0, 1] x [0, 10] x [0, 10] and a floor plate [1, 11] x [0, 10] x [-1, 0],
/// joined into one body that touches itself along the line x = 1, z = 0 only, in two shells. A
/// record round trip (SolidCraft's body between features) gives each shell vertices of its own,
/// so the line comes back as two copies with two vertices at each end, the form the reporter's
/// imported housing had. A block [0, 1] x [0, 10] x [-5, 0] joined under the wall fills the notch
/// between the wall and the plate, coinciding with the wall's underside and the plate's side. The
/// union related the block's edge along the line to one copy only, its faces flooded across the
/// other copy, and it was refused: "the union deleted face .. and the solid it bounded merged
/// into the outside". With the copies' end vertices glued first and then the copies (WR-754), it
/// is one valid closed solid of 100 + 100 + 50 = 250: a prism along y over an 8-sided section, 10
/// faces, 24 edges and 16 vertices.
#[test]
fn a_join_filling_a_notch_beside_a_self_touch_line_with_split_ends_is_one_solid() {
    all_fixes();
    let wall = make_box([0.0, 0.0, 0.0], [1.0, 10.0, 10.0]).unwrap();
    let floor = make_box([1.0, 0.0, -1.0], [10.0, 10.0, 1.0]).unwrap();
    let housing = boolean(wall, floor, BooleanOp::Union).unwrap().unwrap();
    let (rec, _) = housing.to_record().unwrap();
    // the round trip's form: two copies of the line, and two vertices at each of its ends
    let at = |q: [f64; 3]| rec.vertices.iter().filter(|v| v.point == q).count();
    assert_eq!(at([1.0, 0.0, 0.0]), 2);
    assert_eq!(at([1.0, 10.0, 0.0]), 2);
    let on_line = |p: [f64; 3]| p[0] == 1.0 && p[2] == 0.0;
    let copies = rec
        .edges
        .iter()
        .filter(|e| {
            let [a, b] = e.vertices;
            a != b
                && on_line(rec.vertices[a as usize].point)
                && on_line(rec.vertices[b as usize].point)
        })
        .count();
    assert_eq!(copies, 2);
    let housing = Body::from_record(&rec, true).unwrap().0;
    assert!(near(volume(&housing), 200.0), "{}", volume(&housing));
    let block = make_box([0.0, 0.0, -5.0], [1.0, 10.0, 5.0]).unwrap();
    let r = boolean(housing, block, BooleanOp::Union).unwrap().unwrap();
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(r.solid_count().unwrap(), 1);
    assert!(near(volume(&r), 250.0), "{}", volume(&r));
    // the section along y, (0, -5) (1, -5) (1, -1) (11, -1) (11, 0) (1, 0) (1, 10) (0, 10): 8 sides
    // and 2 ends; the wall's and the block's faces x = 0 one face
    assert_eq!(r.counts().unwrap(), [10, 24, 16]);
}

/// #15449's vertex glue only joins the ends of two copies of a line: two unit cubes touching at
/// the corner (1, 1, 1) come back from a record round trip with a vertex each at that point, and
/// no copy of a line joins them, so a union with a box [0, 1] x [0, 1] x [-1, 0] under the first
/// cube keeps both. The result is the 1 x 1 x 2 block of the first cube and the box (6 faces,
/// 12 edges, 8 vertices) and the second cube (6, 12, 8), still touching at the one point
/// through two vertices: 12 faces, 24 edges, 16 vertices (15 had the corner been glued),
/// volume 3.
#[test]
fn coincident_vertices_of_bodies_touching_at_a_point_are_not_glued() {
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let b = make_box([1.0, 1.0, 1.0], [1.0, 1.0, 1.0]).unwrap();
    let pair = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    let (rec, _) = pair.to_record().unwrap();
    let corner = rec
        .vertices
        .iter()
        .filter(|v| v.point == [1.0, 1.0, 1.0])
        .count();
    assert_eq!(corner, 2, "the round trip writes the touching corner twice");
    let pair = Body::from_record(&rec, true).unwrap().0;
    let under = make_box([0.0, 0.0, -1.0], [1.0, 1.0, 1.0]).unwrap();
    let r = boolean(pair, under, BooleanOp::Union).unwrap().unwrap();
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(near(volume(&r), 3.0), "{}", volume(&r));
    assert_eq!(r.counts().unwrap(), [12, 24, 16]);
}

#[test]
fn union_all_mixed_touching_and_apart_preserves_volume_solids_and_validity() {
    let mut bodies = vec![
        make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap(),
        make_box([5.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap(),
    ];
    for i in 0..20_u32 {
        let x = 50.0 + f64::from(i) * 20.0;
        bodies.push(make_box([x, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap());
    }
    let u = union_all_with(bodies, Contract::Proved).unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 21);
    assert_eq!(u.counts().unwrap(), [126, 252, 168]);
    let want = 1500.0 + 20.0 * 1000.0;
    let got = volume(&u);
    assert!(near(got, want), "volume {got} vs {want}");
}

#[test]
fn union_all_shuffled_chain_and_hub_spokes_preserve_volume_and_validity() {
    // Shuffled overlapping box chain
    let n = 16_u32;
    let order: [u32; 16] = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];
    let chain: Vec<Body> = order
        .iter()
        .map(|&i| make_box([f64::from(i) * 5.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap())
        .collect();
    let u = union_all_with(chain, Contract::Proved).unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 1);
    assert_eq!(u.counts().unwrap(), [6, 12, 8]);
    let want = (10.0 + f64::from(n - 1) * 5.0) * 100.0;
    assert!(near(volume(&u), want), "chain {} vs {want}", volume(&u));

    // Hub (plate) + 16 mutually disjoint spokes (bosses)
    let mut hub_spokes = vec![make_box([0.0, 0.0, 0.0], [100.0, 100.0, 5.0]).unwrap()];
    for r in 0..4_u32 {
        for c in 0..4_u32 {
            hub_spokes.push(
                make_box(
                    [10.0 + f64::from(c) * 20.0, 10.0 + f64::from(r) * 20.0, 5.0],
                    [6.0, 6.0, 8.0],
                )
                .unwrap(),
            );
        }
    }
    let u = union_all_with(hub_spokes, Contract::Proved).unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 1);
    assert_eq!(u.counts().unwrap(), [86, 204, 136]);
    let want = 100.0 * 100.0 * 5.0 + 16.0 * (6.0 * 6.0 * 8.0);
    assert!(near(volume(&u), want), "hub {} vs {want}", volume(&u));

    // Nested cube inside a hollow box's cavity: overlapping AABBs must NOT take disjoint path.
    let outer = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
    let cavity = make_box([5.0, 5.0, 5.0], [10.0, 10.0, 10.0]).unwrap();
    let hollow = boolean(outer, cavity, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let inner = make_box([7.0, 7.0, 7.0], [6.0, 6.0, 6.0]).unwrap();
    let nested = union_all_with(vec![hollow, inner], Contract::Proved).unwrap();
    let report = nested.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(nested.counts().unwrap(), [18, 36, 24]);
    let want = (8000.0 - 1000.0) + 216.0;
    assert!(
        near(volume(&nested), want),
        "nested {} vs {want}",
        volume(&nested)
    );
}

/// acid-10's near miss: a 50 mm block, joined (or not) by a Ø20 cylinder along x lying 2e-5
/// deep in its top face, then joined by an r 15 ball centred 14.99998 from its +x face, so
/// that the ball dips 2e-5 into it, twice the zone tolerance. They meet in a circle of radius
/// √(2 · 15 · 2e-5 − 4e-10) = 0.0245, at 0.094° to each other. At that angle the radial sector
/// steps off the circle until the ball's face and the block's are more than the tolerance
/// apart; upstream's secant step aimed at the tolerance itself, settled 0.009 from the
/// circle with the faces exactly that far apart, and read the unchanging distance as a
/// coincidence. Taken for a copy of the block face, the ball's face was put in the block's
/// material, and the union deleting the disc the ball covers merged the block into the
/// outside: refused. The step now aims at twice the tolerance, the faces part, and the ball's
/// face is outside the block.
///
/// The volume is the closed form: block, cylinder and ball, less the cap the ball dips in,
/// π d² (3R − d) / 3 with d = 2e-5, and the cylinder's segment under the top face over its
/// 50 mm, (r² acos((r − d) / r) − (r − d) √(2 r d − d²)) · 50; the ball and cylinder are
/// apart (the ball's top is at z = 40, the cylinder's bottom at 49.99998).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_ball_dipped_twice_the_tolerance_into_a_block_face_joins_it() {
    all_fixes();
    let (d, rb, rc): (f64, f64, f64) = (2e-5, 15.0, 10.0);
    let cap = PI * d * d * (3.0 * rb - d) / 3.0;
    let segment =
        (rc * rc * det::acos((rc - d) / rc) - (rc - d) * (2.0 * rc * d - d * d).sqrt()) * 50.0;
    for with_cylinder in [false, true] {
        let mut part = make_box([0.0; 3], [50.0; 3]).unwrap();
        let mut want = 125_000.0 + 4.0 / 3.0 * PI * det::powi(rb, 3) - cap;
        if with_cylinder {
            let v = solidcore_record::Vec3::new;
            let plane = Plane {
                origin: v(0.0, 25.0, 60.0 - d),
                x: v(0.0, 1.0, 0.0),
                y: v(0.0, 0.0, 1.0),
            };
            let region = Region2 {
                outer: Loop2::circle_from(Vec2::new(0.0, 0.0), rc, 0.6131),
                holes: vec![],
            };
            let cylinder = extrude_planar_regions(&plane, &[region], 0.0, 50.0).unwrap();
            part = boolean(part, cylinder, BooleanOp::Union).unwrap().unwrap();
            want += PI * rc * rc * 50.0 - segment;
        }
        let ball = make_sphere([65.0 - d, 25.0, 25.0], rb).unwrap();
        let u = boolean(part, ball, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("cylinder {with_cylinder}: {e:?}"))
            .unwrap();
        assert_eq!(u.solid_count().unwrap(), 1, "cylinder {with_cylinder}");
        assert!(u.is_manifold_solid().unwrap(), "cylinder {with_cylinder}");
        assert!(
            near(volume(&u), want),
            "cylinder {with_cylinder}: {} vs {want}",
            volume(&u)
        );
        // In the ball beyond the block face, at its middle and where the ball dips in.
        for p in [
            [79.0, 25.0, 25.0],
            [50.000_005, 25.0, 25.0],
            [49.999_99, 25.0, 25.0],
        ] {
            assert_eq!(
                u.classify_point(p).unwrap(),
                PointClass::Inside,
                "cylinder {with_cylinder}: {p:?}"
            );
        }
    }
}

/// The same ball on the block SolidCraft's Box builds: a 50 mm square swept 50 along +z, its
/// four sides lines, rather than `make_box`'s block (solidcraft#20878, a 0.50 nightly built
/// before the parting step above). The ball, r 15 centred at x = 64.99998, dips d = 2e-5 into
/// the +x face, twice the zone tolerance, so the union is one solid: the block and the ball
/// less the cap the ball dips in, 125000 + 4500 π − π d² (3R − d) / 3 = 139137.166941.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_ball_dipped_twice_the_tolerance_into_a_swept_block_face_joins_it() {
    all_fixes();
    let (d, rb): (f64, f64) = (2e-5, 15.0);
    let corners = [
        [0.0, 0.0, 0.0],
        [50.0, 0.0, 0.0],
        [50.0, 50.0, 0.0],
        [0.0, 50.0, 0.0],
    ];
    let square: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect();
    let block = extrude(
        &square,
        [0.0, 0.0, 1.0],
        50.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let ball = make_sphere([64.999_98, 25.0, 25.0], rb).unwrap();
    let u = boolean(block, ball, BooleanOp::Union).unwrap().unwrap();
    let report = u.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(u.solid_count().unwrap(), 1);
    assert!(u.is_manifold_solid().unwrap());
    let want = 125_000.0 + 4.0 / 3.0 * PI * det::powi(rb, 3) - PI * d * d * (3.0 * rb - d) / 3.0;
    assert!(near(volume(&u), want), "{} vs {want}", volume(&u));
    // In the ball beyond the block face, at its middle and where the ball dips in.
    for p in [
        [79.0, 25.0, 25.0],
        [50.000_005, 25.0, 25.0],
        [49.999_99, 25.0, 25.0],
    ] {
        assert_eq!(u.classify_point(p).unwrap(), PointClass::Inside, "{p:?}");
    }
}

/// A 40 × 30 × 10 box and an r 5 cylinder lying along its top face, 50 long so that it runs
/// past both ends, sunk d into it just past the zone tolerance (1e-5 per edge, so t = 2e-5 for
/// two edges), its seam at five angles from its lowest line (solidcraft#21194's sweep). The
/// cylinder meets the top face in two lines h = √(2 r d − d²) either side of y = 15 (0.0297
/// apart at d = 2.2e-5), leaving it at asin(h / r) = 0.17°. Between them the plane and the
/// cylinder's lowest strip part to d at the middle and close again, and the sector search,
/// stepping off a line until the two are more than t apart, must stop before the middle: past
/// it the cylinder turns back up and is read on the other side of the plane. Aimed at 2t the
/// steps went past it (union refused, the difference left the box whole), and upstream's step,
/// aimed at t through 0, refused d = 2e-5 to 2.05e-5.
///
/// The top face keeps the two strips outside the lines in both operations, of area
/// 40 (30 − 2h). The difference takes out the groove, the circular segment of depth d,
/// r² · 2 asin(√(d / 2r)) − (r − d) h, over the box's 40, and its floor is the cylinder's arc
/// between the lines, 2 r asin(h / r) wide; the union adds the cylinder less that groove.
/// The faces cross at the small angle θ = asin(h / r), so each line is fixed along them only
/// to the edge tolerance over sin θ (`booleans.md`, near-coincident strips): the areas are
/// checked within 40 · 2 · 1e-5 / sin θ = 0.28 of the closed form, a quarter of the strip
/// (1.15 to 1.19) a refused cut would leave.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_cylinder_sunk_just_past_the_tolerance_into_a_box_face_joins_and_cuts_it() {
    all_fixes();
    let r: f64 = 5.0;
    for d in [2.05e-5, 2.1e-5, 2.2e-5] {
        let h = (2.0 * r * d - d * d).sqrt();
        let groove = (r * r * 2.0 * det::asin((d / (2.0 * r)).sqrt()) - (r - d) * h) * 40.0;
        let top = 40.0 * (30.0 - 2.0 * h);
        let floor = 40.0 * 2.0 * r * det::asin(h / r);
        let slack = 40.0 * 2.0 * 1e-5 / (h / r);
        for seam in [0.0, 0.01, 0.6131, PI / 2.0, PI] {
            let (sin, cos) = det::sin_cos(seam);
            for op in [BooleanOp::Union, BooleanOp::Subtract] {
                let case = format!("d {d}, seam {seam}, {op:?}");
                let block = make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap();
                // Its seam (the local x axis) at `seam` from straight down, its axis along x.
                let cylinder = solidcore_ops::make_cylinder([0.0; 3], r, 50.0).unwrap();
                cylinder
                    .transform(&[
                        [0.0, sin, -cos, 0.0],
                        [0.0, cos, sin, 0.0],
                        [1.0, 0.0, 0.0, 0.0],
                        [-5.0, 15.0, 15.0 - d, 1.0],
                    ])
                    .unwrap();
                let got = boolean(block, cylinder, op)
                    .unwrap_or_else(|e| panic!("{case}: {e:?}"))
                    .unwrap();
                assert_eq!(got.solid_count().unwrap(), 1, "{case}");
                assert!(got.is_manifold_solid().unwrap(), "{case}");
                assert!(got.check(CheckLevel::All).unwrap().is_valid(), "{case}");
                let want = match op {
                    BooleanOp::Union => 12_000.0 + PI * r * r * 50.0 - groove,
                    _ => 12_000.0 - groove,
                };
                assert!(
                    near(volume(&got), want),
                    "{case}: {} vs {want}",
                    volume(&got)
                );
                let (record, order) = got.to_record().unwrap();
                let area_on = |on: &dyn Fn(&Surface) -> bool| -> f64 {
                    (0..record.faces.len())
                        .filter(|&f| on(&record.faces[f].surface))
                        .map(|f| got.face_area(&order, f, 1e-10).unwrap())
                        .sum()
                };
                let on_top = area_on(&|s| match s {
                    Surface::Plane {
                        origin,
                        u_axis,
                        v_axis,
                    } => (origin[2] - 10.0).abs() < 1e-12 && u_axis[2] == 0.0 && v_axis[2] == 0.0,
                    Surface::PlaneThrough {
                        origin,
                        u_point,
                        v_point,
                    } => [origin, u_point, v_point]
                        .iter()
                        .all(|p| (p[2] - 10.0).abs() < 1e-12),
                    _ => false,
                });
                assert!(
                    (on_top - top).abs() <= slack,
                    "{case}: top {on_top} vs {top}"
                );
                if op == BooleanOp::Subtract {
                    let on_cylinder = area_on(&|s| matches!(s, Surface::Cylinder { .. }));
                    assert!(
                        (on_cylinder - floor).abs() <= slack,
                        "{case}: floor {on_cylinder} vs {floor}"
                    );
                }
            }
        }
    }
}

/// The length of the line through (x, z) parallel to y that lies in the cube −20..20 less a
/// Ø18 hole along each axis through its centre and Ø8 holes along x at y = −10 and y = 10
/// (z = 0): 40 less the union of the y intervals the holes take. A hole along y (x² + z² < 81)
/// takes the whole line.
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn drilled_cube_chord(x: f64, z: f64) -> f64 {
    if x * x + z * z < 81.0 {
        return 0.0;
    }
    let mut taken = [
        (0.0, 81.0 - z * z),
        (0.0, 81.0 - x * x),
        (-10.0, 16.0 - z * z),
        (10.0, 16.0 - z * z),
    ]
    .map(|(centre, r2): (f64, f64)| {
        let h = r2.max(0.0).sqrt();
        ((centre - h).max(-20.0), (centre + h).min(20.0))
    });
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut length, mut lo, mut hi) = (0.0, taken[0].0, taken[0].1);
    for &(a, b) in &taken[1..] {
        if a <= hi {
            hi = hi.max(b);
        } else {
            length += hi - lo;
            (lo, hi) = (a, b);
        }
    }
    40.0 - (length + hi - lo)
}

/// acid-4's crossfire: a 40 mm cube about the origin drilled by Ø18 holes along x, y and z
/// and by Ø8 holes along x at y = ±10, then cut by a Ø8 hole along y at x = −10 whose axis
/// passes 1e-5 above the two Ø8 x holes' axes. Equal holes whose axes cross a hair apart meet
/// in curves that nearly pinch: each hole's lens in the other's wall ends in a tip 0.009 mm
/// across, and the two lenses' tips are 0.018 mm apart, the walls within 1e-5 of each other
/// between them. A face of the new hole runs through that neck, and the midpoint of its edge
/// round a lens tip, where the radial sector classified it first, lies in the neck: the walls
/// leave the edge there 0.13 degrees apart, the steps off the edge ran across the neck and on
/// past the other lens's tip, where the walls have crossed back, and read the face as lying
/// in the holes' space. Copied into the outside, the face's edges found no face use in the
/// solid, and the cut was refused. A point of the edge nearer its ends, where the walls cross
/// at a clear angle (36 degrees at the ends), now decides at the edge, before any point is
/// stepped off.
///
/// The cubes and holes are built as SolidCraft builds them: each hole an extrusion of a circle
/// starting 0.6131 rad round from its plane's x axis (its seam). The volume the cut removes is
/// the integral over the hole's section of [`drilled_cube_chord`], by the midpoint rule on a
/// polar grid (2000 rings of 8000 cells); the rule gives 471.3501 on half that grid each way
/// and 471.3519 on this one, so 0.01 bounds its error with room.
#[test]
#[allow(clippy::disallowed_methods)] // the test's reference integral, not ops computing geometry
fn a_hole_crossing_equal_holes_a_hair_off_their_axes_cuts_a_drilled_cube() {
    all_fixes();
    let seam = 0.6131;
    let hole = |origin: [f64; 3], x: [f64; 3], y: [f64; 3], r: f64| {
        let v = |p: [f64; 3]| solidcore_record::Vec3::new(p[0], p[1], p[2]);
        let plane = Plane {
            origin: v(origin),
            x: v(x),
            y: v(y),
        };
        let region = Region2 {
            outer: Loop2::circle_from(Vec2::new(0.0, 0.0), r, seam),
            holes: vec![],
        };
        extrude_planar_regions(&plane, &[region], 0.0, 42.0).unwrap()
    };
    let (ex, ey, ez, mx) = (
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [-1.0, 0.0, 0.0],
    );
    let mut part = make_box([-20.0; 3], [40.0; 3]).unwrap();
    for tool in [
        hole([-21.0, 0.0, 0.0], ey, ez, 9.0),
        hole([0.0, -21.0, 0.0], mx, ez, 9.0),
        hole([0.0, 0.0, -21.0], ex, ey, 9.0),
        hole([-21.0, -10.0, 0.0], ey, ez, 4.0),
        hole([-21.0, 10.0, 0.0], ey, ez, 4.0),
    ] {
        part = boolean(part, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    let before = volume(&part);
    let cut = boolean(
        part,
        hole([-10.0, -21.0, 1e-5], mx, ez, 4.0),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    assert!(cut.is_manifold_solid().unwrap());
    assert_eq!(cut.solid_count().unwrap(), 1);
    let (rings, cells) = (2000_u32, 8000_u32);
    let mut want = 0.0;
    for i in 0..rings {
        let rho = 4.0 * (f64::from(i) + 0.5) / f64::from(rings);
        for j in 0..cells {
            let t = TAU * (f64::from(j) + 0.5) / f64::from(cells);
            want += drilled_cube_chord(-10.0 + rho * det::cos(t), 1e-5 + rho * det::sin(t)) * rho;
        }
    }
    want *= (4.0 / f64::from(rings)) * (TAU / f64::from(cells));
    let removed = before - volume(&cut);
    assert!(
        (removed - want).abs() <= 0.01,
        "removed {removed}, the integral gives {want}"
    );
    // Inside the new hole, where it crosses the x hole at y = 10 and where it runs through
    // material on its own; material beside it.
    assert_eq!(
        cut.classify_point([-10.0, 10.0, 3.0]).unwrap(),
        PointClass::Outside
    );
    assert_eq!(
        cut.classify_point([-10.0, 16.0, 0.0]).unwrap(),
        PointClass::Outside
    );
    assert_eq!(
        cut.classify_point([-15.0, 16.0, 0.0]).unwrap(),
        PointClass::Inside
    );
}

/// #21801's insert: a prism over the quadrilateral (2.85, 7), (26.868841, 7), (9.247749, 28),
/// (2.85, 28) in x-z from y = 2.85 to 249.15, less a loft through three sections at x = -5,
/// 95, 195 whose quadratic runs from (y, z) = (2.85, 28) to (249.15, 7) with its middle
/// control point at y = ym, ym - 50, ym and z = 7. The loft meets z = 7 tangentially at
/// y = 249.15, so the insert ends in a knife along the bin's floor there.
fn fitted_loft_insert(ym: f64) -> Body {
    let (f, top) = (7.0, 28.0);
    let q = [[2.85, f], [26.868841, f], [9.247749, top], [2.85, top]];
    let section: Vec<Curve> = (0..4)
        .map(|i| {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            Curve::Line {
                start: [a[0], 2.85, a[1]],
                end: [b[0], 2.85, b[1]],
            }
        })
        .collect();
    let prism = extrude(
        &section,
        [0.0, 1.0, 0.0],
        246.3,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let above = |x: f64, ym: f64| {
        vec![
            Curve::Nurbs {
                degree: 2,
                points: vec![[x, 2.85, top, 1.0], [x, ym, f, 1.0], [x, 249.15, f, 1.0]],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            },
            Curve::Line {
                start: [x, 249.15, f],
                end: [x, 249.15, top],
            },
            Curve::Line {
                start: [x, 249.15, top],
                end: [x, 2.85, top],
            },
        ]
    };
    let cut = solidcore_ops::sweep::loft(
        &[above(-5.0, ym), above(95.0, ym - 50.0), above(195.0, ym)],
        2,
        true,
    )
    .unwrap();
    boolean(prism, cut, BooleanOp::Subtract).unwrap().unwrap()
}

/// #21801: the union of #18064's bin with the fitted-loft insert failed with `NotSolid`:
/// imprinting the vertex where the loft's section curve leaves the bin's floor arc at
/// (4, 248) split the arc, and the vertex definition that split added to the same proto vertex
/// was never imprinted, so the insert's bottom face was not split along the arc. With that
/// imprinted, it failed with `RelateConflict`: the insert's bottom-face arc edge and its
/// top-face section edge along the same arc had no certified coincidence bound (an ellipse
/// against a B-spline).
///
/// #21822: classifying the bin's wall against only the insert's bottom edge marks the wall
/// as inside the insert. The union must keep the wall and produce one closed solid, with
/// either body first. Its volume lies in a geometric enclosure: the bin and the insert
/// share no volume except in the two pocket corners the insert covers, outside the rounds
/// about (4, 4) and (4, 248), each of area 1.15^2 (1 - pi / 4), between z = 7 and the
/// insert's top, at most z = 28; their sum is at most `share`.
#[test]
fn a_fitted_loft_insert_with_a_knife_on_the_floor_joins_the_bin() {
    all_fixes();
    let (vb, vi) = (volume(&pocketed_bin()), volume(&fitted_loft_insert(200.0)));
    let share = 2.0 * 1.15 * 1.15 * (1.0 - PI / 4.0) * 21.0;
    for bin_first in [true, false] {
        let (bin, insert) = (pocketed_bin(), fitted_loft_insert(200.0));
        let (a, b) = if bin_first {
            (bin, insert)
        } else {
            (insert, bin)
        };
        let joined = boolean(a, b, BooleanOp::Union)
            .unwrap_or_else(|error| {
                panic!(
                    "bin first {bin_first}: {error:?}: {:?}",
                    session::take_failure_detail()
                )
            })
            .expect("the bin and insert meet along the pocket floor");
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "bin first {bin_first}: {}", report.text);
        assert!(joined.is_manifold_solid().unwrap(), "bin first {bin_first}");
        assert_eq!(joined.solid_count().unwrap(), 1, "bin first {bin_first}");

        // Both points are above the loft and within the unrounded pocket rectangle.
        // Their squared distances from (4, 248) are 2 and 1.2325, on opposite sides of 1.15².
        assert_eq!(
            joined.classify_point([3.0, 249.0, 8.0]).unwrap(),
            PointClass::Inside,
            "bin first {bin_first}"
        );
        assert_eq!(
            joined.classify_point([3.85, 249.1, 8.0]).unwrap(),
            PointClass::Outside,
            "bin first {bin_first}"
        );
        let got = volume(&joined);
        // `volume` requests 1e-8 relative accuracy on each operand and the result.
        let slack = 1e-8 * (vb + vi + got);
        assert!(
            got >= vb + vi - share - slack && got <= vb + vi + slack,
            "bin first {bin_first}: volume {got} outside [{}, {}]",
            vb + vi - share,
            vb + vi
        );
    }
}

/// Cutting a pocket whose top face is coplanar with the target and whose boundary has two
/// parallel edges separated by `d in (1e-5, 2e-5]` must not split the pocket's own edge at
/// unrelated vertices across the gap during coincident face-pair classification, regardless of
/// whether either operand was round-tripped through `to_record`/`from_record` (which puts the
/// coplanar cap face first in canonical order).
#[test]
fn coplanar_pocket_with_narrow_gap_cuts_cleanly_across_record_roundtrip() {
    all_fixes();
    let d = 1.3169768e-5;
    let b1 = make_box([-16.5, -47.5, -102.25], [33.0, 95.0, 102.25]).unwrap();
    // Build a C-shaped pocket at 10x scale so the narrow wall (10*d > 2e-5) is cleanly
    // preserved by the setup cut, then scale by 0.1 so the two parallel edges on z = 0 are
    // separated by d = 1.3169768e-5 (in (1e-5, 2e-5]).
    let s = 10.0;
    let b2_outer = make_box(
        [-14.625 * s, -45.375 * s, -100.5 * s],
        [29.25 * s, 90.75 * s, 100.5 * s],
    )
    .unwrap();
    let notch = make_box(
        [-20.0 * s, 37.875 * s, -101.0 * s],
        [(34.625 - d) * s, 2.0 * s, 102.0 * s],
    )
    .unwrap();
    let b2 = boolean(b2_outer, notch, BooleanOp::Subtract)
        .unwrap()
        .expect("non-empty pocket");
    let inv = 1.0 / s;
    b2.transform(&[
        [inv, 0.0, 0.0, 0.0],
        [0.0, inv, 0.0, 0.0],
        [0.0, 0.0, inv, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    assert_eq!(
        b2.counts().unwrap(),
        [10, 24, 16],
        "pocket must keep its narrow wall"
    );
    // Closed-form volume: b1 (33 * 95 * 102.25) - (b2_outer (29.25 * 90.75 * 100.5) - notch
    // ((29.25 - d) * 2 * 100.5)) = 59662.03125 - 201 * d. The narrow wall's volume is
    // 201 * d ~= 2.65e-3, so a 1e-4 bound catches wall loss.
    let expected_vol = 59662.03125 - 201.0 * d;
    let (rec1, _) = b1.to_record().unwrap();
    let (rec2, _) = b2.to_record().unwrap();
    let (b1_rt, _) = Body::from_record(&rec1, true).unwrap();
    let (b2_rt, _) = Body::from_record(&rec2, true).unwrap();
    for (name, a, b) in [
        ("native_native", &b1, &b2),
        ("rt_native", &b1_rt, &b2),
        ("native_rt", &b1, &b2_rt),
        ("rt_rt", &b1_rt, &b2_rt),
    ] {
        let (a, b) = (a.copy().unwrap(), b.copy().unwrap());
        let r = boolean(a, b, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
            .expect("non-empty cut");
        let rep = r.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{name}: {}", rep.text);
        assert!(r.is_manifold_solid().unwrap(), "{name}: not manifold solid");
        let vol = volume(&r);
        assert!(
            (vol - expected_vol).abs() < 1e-4,
            "{name}: got {vol}, want {expected_vol} (b2_counts={:?}, r_counts={:?})",
            b2.counts(),
            r.counts()
        );
        // 6 outer faces + 1 pocket floor + 8 C-shaped pocket walls = 15 faces, 36 edges, 24 verts.
        assert_eq!(
            r.counts().unwrap(),
            [15, 36, 24],
            "{name}: unexpected counts (b2_counts={:?})",
            b2.counts()
        );
    }
}

#[test]
fn make_other_faces_handles_many_disjoint_touching_and_nested_solids() {
    all_fixes();
    // Primary: 12 apart unit cubes plus one small cube inside what will become a cavity of `other`.
    let mut primary_parts = Vec::new();
    for i in 0..12 {
        primary_parts.push(make_box([f64::from(i) * 3.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap());
    }
    // Small primary cube centered at (100, 5, 5) — will lie strictly inside `other`'s outer hollow box.
    primary_parts.push(make_box([99.5, 4.5, 4.5], [1.0, 1.0, 1.0]).unwrap());
    let primary = union_all(primary_parts).unwrap();

    // Other: 12 apart unit cubes (disjoint from primary), 4 boxes overlapping primary cubes 0..4,
    // and a hollow box [95..105, 0..10, 0..10] with cavity [97..103, 2..8, 2..8] enclosing primary's
    // small cube at (100, 5, 5).
    let mut other_parts = Vec::new();
    for i in 0..12 {
        other_parts.push(make_box([f64::from(i) * 3.0, 5.0, 0.0], [1.0, 1.0, 1.0]).unwrap());
    }
    for i in 0..4 {
        other_parts.push(make_box([f64::from(i) * 3.0 + 0.5, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap());
    }
    let outer = make_box([95.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    let inner = make_box([97.0, 2.0, 2.0], [6.0, 6.0, 6.0]).unwrap();
    let hollow = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
    other_parts.push(hollow);
    let other = union_all(other_parts).unwrap();

    let joined = boolean(primary, other, BooleanOp::Union).unwrap().unwrap();
    let report = joined.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // Expected volume:
    // - 8 untouched primary cubes: 8.0
    // - 4 overlapped pairs (each 1.5 x 1 x 1): 6.0
    // - 12 disjoint other cubes: 12.0
    // - hollow shell (10^3 - 6^3 = 784) + enclosed small primary cube (1.0): 785.0
    let expected = 8.0 + 6.0 + 12.0 + 784.0 + 1.0;
    let got = volume(&joined);
    assert!(near(got, expected), "got {got}, expected {expected}");
    assert_eq!(joined.solid_count().unwrap(), 8 + 4 + 12 + 2);
}

/// Build a closed faceted UV sphere (`nlat` bands × `2*nlat` longitudes, so `2*nlat^2` planar
/// faces: triangles at poles and planar trapezoids in between) matching #18211's reproducer.
#[allow(clippy::disallowed_methods)] // test fixture construction, not ops computing geometry
fn faceted_uv_sphere(nlat: usize, radius: f64) -> Body {
    use solidcore_record::brep::{
        Brep, Curve, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace, Region,
        Shell, Surface, Vertex, VERSION,
    };
    let nlon = 2 * nlat;
    let off = PI / nlon as f64;
    let mut pts: Vec<[f64; 3]> = Vec::new();
    let north = 0u32;
    pts.push([0.0, 0.0, radius]);
    for i in 1..nlat {
        let theta = PI * i as f64 / nlat as f64;
        let st = det::sin(theta);
        let ct = det::cos(theta);
        for j in 0..nlon {
            let phi = 2.0 * PI * j as f64 / nlon as f64 + off;
            pts.push([
                radius * st * det::cos(phi),
                radius * st * det::sin(phi),
                radius * ct,
            ]);
        }
    }
    let south = pts.len() as u32;
    pts.push([0.0, 0.0, -radius]);

    let ring = |i: usize, j: usize| -> u32 { 1 + ((i - 1) * nlon + (j % nlon)) as u32 };
    let mut polys: Vec<Vec<u32>> = Vec::with_capacity(nlat * nlon);
    for j in 0..nlon {
        // Outward CCW viewed from outside (+normal): (north, ring(1, j), ring(1, j+1))
        polys.push(vec![north, ring(1, j), ring(1, j + 1)]);
    }
    for i in 1..nlat - 1 {
        for j in 0..nlon {
            polys.push(vec![
                ring(i, j),
                ring(i + 1, j),
                ring(i + 1, j + 1),
                ring(i, j + 1),
            ]);
        }
    }
    for j in 0..nlon {
        polys.push(vec![ring(nlat - 1, j), south, ring(nlat - 1, j + 1)]);
    }

    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let norm = |a: [f64; 3]| {
        let l = dot(a, a).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };

    let tol = 1e-6;
    let mut edge_map: std::collections::BTreeMap<(u32, u32), u32> =
        std::collections::BTreeMap::new();
    let mut edges: Vec<Edge> = Vec::new();
    let mut faces: Vec<Face> = Vec::with_capacity(polys.len());

    for (fi, poly) in polys.iter().enumerate() {
        let p0 = pts[poly[0] as usize];
        let p1 = pts[poly[1] as usize];
        let p2 = pts[poly[2] as usize];
        let u_axis = norm(sub(p1, p0));
        let n = norm(cross(sub(p1, p0), sub(p2, p0)));
        let v_axis = norm(cross(n, u_axis));
        let uv = |p: [f64; 3]| {
            let d = sub(p, p0);
            [dot(d, u_axis), dot(d, v_axis)]
        };
        let (mut umin, mut umax, mut vmin, mut vmax) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for &vi in poly {
            let [u, v] = uv(pts[vi as usize]);
            umin = umin.min(u);
            umax = umax.max(u);
            vmin = vmin.min(v);
            vmax = vmax.max(v);
        }
        let pad = 1e-3;
        let mut oedges = Vec::with_capacity(poly.len());
        for (pos, &a) in poly.iter().enumerate() {
            let b = poly[(pos + 1) % poly.len()];
            let (lo, hi, forward) = if a < b { (a, b, true) } else { (b, a, false) };
            let ei = *edge_map.entry((lo, hi)).or_insert_with(|| {
                let idx = edges.len() as u32;
                edges.push(Edge {
                    curve: Curve::Line {
                        start: pts[lo as usize],
                        end: pts[hi as usize],
                    },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [lo, hi],
                    tolerance: tol,
                    uses: Vec::new(),
                });
                idx
            });
            edges[ei as usize].uses.push(EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: pos as u32,
                upper: !forward,
            });
            oedges.push(OrientedEdge {
                edge: ei,
                forward,
                pcurve: Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![uv(pts[lo as usize]), uv(pts[hi as usize])],
                },
            });
        }
        faces.push(Face {
            surface: Surface::Plane {
                origin: p0,
                u_axis,
                v_axis,
            },
            nurbs: None,
            domain: [[umin - pad, umax + pad], [vmin - pad, vmax + pad]],
            loops: vec![Loop::Edges { edges: oedges }],
        });
    }

    let oriented_faces = (0..faces.len() as u32)
        .map(|face| OrientedFace {
            face,
            forward: true,
        })
        .collect();
    let vertices = pts
        .into_iter()
        .map(|point| Vertex {
            point,
            tolerance: tol,
        })
        .collect();
    let record = Brep {
        version: VERSION,
        tolerance: tol,
        regions: vec![
            Region {
                shells: vec![0],
                void: false,
            },
            Region {
                shells: vec![0],
                void: false,
            },
        ],
        shells: vec![Shell::Faces {
            faces: oriented_faces,
            wires: Vec::new(),
        }],
        faces,
        edges,
        vertices,
    };
    Body::from_record(&record, true).unwrap().0
}

/// Issue #18211: splitting a closed planar-faceted UV sphere at the XZ plane produces
/// both closed hemispheres with exact face/edge/vertex counts and volume summing to the
/// original sphere.
#[test]
fn faceted_sphere_plane_split_produces_both_halves() {
    all_fixes();
    let nlat = 16usize;
    let sphere_a = faceted_uv_sphere(nlat, 10.0);
    let sphere_b = faceted_uv_sphere(nlat, 10.0);
    let full_vol = volume(&sphere_a);
    let pos_box = make_box([-60.0, 0.0, -60.0], [120.0, 60.0, 120.0]).unwrap();
    let neg_box = make_box([-60.0, -60.0, -60.0], [120.0, 60.0, 120.0]).unwrap();

    let pos_half = boolean(sphere_a, pos_box, BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let neg_half = boolean(sphere_b, neg_box, BooleanOp::Intersect)
        .unwrap()
        .unwrap();

    assert_eq!(pos_half.counts().unwrap(), [273, 543, 272]);
    assert_eq!(neg_half.counts().unwrap(), [273, 543, 272]);
    let pos_vol = volume(&pos_half);
    let neg_vol = volume(&neg_half);
    assert!(
        (pos_vol - neg_vol).abs() < 1e-6,
        "halves differ: {pos_vol} vs {neg_vol}"
    );
    assert!(
        (pos_vol + neg_vol - full_vol).abs() < 1e-6,
        "sum {} != full {full_vol}",
        pos_vol + neg_vol
    );
}

/// Two 9 mm-diameter circular tubes meeting end-to-end across a shared planar cut at z = 0:
/// both coaxial (0 deg tilt) and with the first tube tilted 1 deg so its cut cap is a nearly
/// circular ellipse grazing the second tube's circular start cap. Joining them via `boolean`,
/// `union_copies`, and `union_all` produces a single valid solid whose volume is the sum.
#[test]
fn coincident_tubes_on_shared_cut_plane_join_cleanly() {
    all_fixes();
    let radius = 4.5;
    for (tilt_deg, s, c) in [
        (0.0_f64, 0.0_f64, 1.0_f64),
        (
            1.0_f64,
            0.017_452_406_437_283_51_f64,
            0.999_847_695_156_391_3_f64,
        ),
    ] {
        let make_pair = || {
            let tube_a = if tilt_deg == 0.0 {
                solidcore_ops::make_cylinder([0.0, 0.0, -20.0], radius, 20.0).unwrap()
            } else {
                let raw = solidcore_ops::make_cylinder([0.0, 0.0, -25.0], radius, 30.0).unwrap();
                raw.transform(&[
                    [c, 0.0, -s, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [s, 0.0, c, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
                .unwrap();
                let cut_halfspace = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap();
                boolean(raw, cut_halfspace, BooleanOp::Subtract)
                    .unwrap()
                    .unwrap()
            };
            let tube_b = solidcore_ops::make_cylinder([0.0, 0.0, 0.0], radius, 20.0).unwrap();
            (tube_a, tube_b)
        };

        let (a0, b0) = make_pair();
        let expected_vol = volume(&a0) + volume(&b0);

        let via_copies = union_copies(&a0, &b0)
            .unwrap_or_else(|e| panic!("tilt {tilt_deg} deg union_copies: {e:?}"))
            .unwrap();
        assert_eq!(via_copies.solid_count().unwrap(), 1, "tilt {tilt_deg} deg");
        assert!(
            via_copies.check(CheckLevel::All).unwrap().is_valid(),
            "tilt {tilt_deg} deg union_copies check"
        );
        assert!(
            (volume(&via_copies) - expected_vol).abs() <= 1e-5 * expected_vol,
            "tilt {tilt_deg} deg union_copies: {} vs {expected_vol}",
            volume(&via_copies)
        );

        let (a1, b1) = make_pair();
        let via_boolean = boolean(a1, b1, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("tilt {tilt_deg} deg boolean: {e:?}"))
            .unwrap();
        assert_eq!(via_boolean.solid_count().unwrap(), 1, "tilt {tilt_deg} deg");
        assert!(
            via_boolean.check(CheckLevel::All).unwrap().is_valid(),
            "tilt {tilt_deg} deg boolean check"
        );
        assert!(
            (volume(&via_boolean) - expected_vol).abs() <= 1e-5 * expected_vol,
            "tilt {tilt_deg} deg boolean: {} vs {expected_vol}",
            volume(&via_boolean)
        );

        let (a2, b2) = make_pair();
        let via_all = union_all(vec![a2, b2])
            .unwrap_or_else(|e| panic!("tilt {tilt_deg} deg union_all: {e:?}"));
        assert_eq!(via_all.solid_count().unwrap(), 1, "tilt {tilt_deg} deg");
        assert!(
            via_all.check(CheckLevel::All).unwrap().is_valid(),
            "tilt {tilt_deg} deg union_all check"
        );
        assert!(
            (volume(&via_all) - expected_vol).abs() <= 1e-5 * expected_vol,
            "tilt {tilt_deg} deg union_all: {} vs {expected_vol}",
            volume(&via_all)
        );
    }
}

/// Issue #21113: a symmetric hollow cylindrical enclosure with two curved-wall-flush tabs
/// already joined on the +X inner wall joins the YZ-mirrored copies of both tabs onto the
/// opposite (-X) curved inner wall cleanly via `boolean`, `union_copies`, and `union_all`.
#[test]
fn mirrored_tabs_join_opposite_curved_wall_of_hollow_cylinder() {
    all_fixes();
    let mirror_yz = [
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let make_tab = |y0: f64| {
        let outer = solidcore_ops::make_cylinder([0.0, 0.0, 4.0], 25.0, 12.0).unwrap();
        let inner = solidcore_ops::make_cylinder([0.0, 0.0, 3.0], 20.0, 14.0).unwrap();
        let ring = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
        let clip = make_box([15.0, y0, 4.0], [12.0, 8.0, 12.0]).unwrap();
        boolean(ring, clip, BooleanOp::Intersect).unwrap().unwrap()
    };
    let make_inputs = || {
        let outer = solidcore_ops::make_cylinder([0.0, 0.0, 0.0], 30.0, 20.0).unwrap();
        let inner = solidcore_ops::make_cylinder([0.0, 0.0, -1.0], 25.0, 22.0).unwrap();
        let housing = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
        let seed_upper = make_tab(4.0);
        let seed_lower = make_tab(-12.0);
        let with_seeds = union_all(vec![housing, seed_upper, seed_lower]).unwrap();
        let mirror_upper = make_tab(4.0);
        mirror_upper.transform(&mirror_yz).unwrap();
        let mirror_lower = make_tab(-12.0);
        mirror_lower.transform(&mirror_yz).unwrap();
        (with_seeds, mirror_upper, mirror_lower)
    };

    let (base0, m1_0, m2_0) = make_inputs();
    let expected_vol = volume(&base0) + volume(&m1_0) + volume(&m2_0);

    // 1. Sequential `union_copies`
    let step1 = union_copies(&base0, &m1_0).unwrap().unwrap();
    let via_copies = union_copies(&step1, &m2_0).unwrap().unwrap();
    assert_eq!(via_copies.solid_count().unwrap(), 1);
    assert!(via_copies.check(CheckLevel::All).unwrap().is_valid());
    assert!(
        (volume(&via_copies) - expected_vol).abs() <= 1e-5 * expected_vol,
        "union_copies: {} vs {expected_vol}",
        volume(&via_copies)
    );

    // 2. Sequential `boolean`
    let (base1, m1_1, m2_1) = make_inputs();
    let step1 = boolean(base1, m1_1, BooleanOp::Union).unwrap().unwrap();
    let via_boolean = boolean(step1, m2_1, BooleanOp::Union).unwrap().unwrap();
    assert_eq!(via_boolean.solid_count().unwrap(), 1);
    assert!(via_boolean.check(CheckLevel::All).unwrap().is_valid());
    assert!(
        (volume(&via_boolean) - expected_vol).abs() <= 1e-5 * expected_vol,
        "boolean: {} vs {expected_vol}",
        volume(&via_boolean)
    );

    // 3. Batched `union_all`
    let (base2, m1_2, m2_2) = make_inputs();
    let via_all = union_all(vec![base2, m1_2, m2_2]).unwrap();
    assert_eq!(via_all.solid_count().unwrap(), 1);
    assert!(via_all.check(CheckLevel::All).unwrap().is_valid());
    assert!(
        (volume(&via_all) - expected_vol).abs() <= 1e-5 * expected_vol,
        "union_all: {} vs {expected_vol}",
        volume(&via_all)
    );
}

/// tangency-labs/solidcore#3432: a box joined flush onto a bar that already carries a
/// separate cylinder keeps the cylinder a solid lump. Joining the box splits the space
/// around the bar; the cylinder's shell is then nested by a ray from one of its points, and
/// for the cylinder made by extruding a circle seamed at 0.6131 that ray crosses the bar and
/// meets the box's cap from inside it. The bar's region was taken as the cylinder's, which
/// made the cylinder a void in the bar (a bad inner shell, 2 x 180 pi missing from the
/// volume). The answer is exact: bar 180 x 24 x 7, cylinder pi 6^2 x 5, and the 12 x 24 x 2
/// of the box above the bar.
#[test]
fn flush_box_join_keeps_a_separate_extruded_cylinder_solid() {
    all_fixes();
    let bar = || make_box([-90.0, -12.0, 125.0], [180.0, 24.0, 7.0]).unwrap();
    let cap = || make_box([-76.0, -12.0, 126.0], [12.0, 24.0, 8.0]).unwrap();
    let extruded = || {
        let circle = [Curve::Arc {
            center: [-80.0, -25.0, 120.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 6.0,
            start: 0.6131,
            end: 0.6131 + TAU,
        }];
        extrude(
            &circle,
            [0.0, 0.0, 1.0],
            5.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let primitive = || solidcore_ops::make_cylinder([-80.0, -25.0, 120.0], 6.0, 5.0).unwrap();
    let expected = 180.0 * 24.0 * 7.0 + PI * 36.0 * 5.0 + 12.0 * 24.0 * 2.0;
    for (name, cylinder) in [("extruded", extruded()), ("primitive", primitive())] {
        let two = boolean(bar(), cylinder, BooleanOp::Union).unwrap().unwrap();
        assert_eq!(two.solid_count().unwrap(), 2, "{name}");
        let joined = boolean(two, cap(), BooleanOp::Union).unwrap().unwrap();
        assert_eq!(joined.solid_count().unwrap(), 2, "{name}");
        assert!(joined.check(CheckLevel::All).unwrap().is_valid(), "{name}");
        assert!(
            (volume(&joined) - expected).abs() <= 1e-6 * expected,
            "{name}: {} vs {expected}",
            volume(&joined)
        );
    }
}

/// solidcraft#19692 (stress corpus S7991): a ball r 1080 less a cylinder r 235, 960 high from
/// z = -360, whose axis stands at x = 844.9999 or 844.9998, so its far side is 1e-4 or 2e-4
/// inside the sphere where the sphere's seam meridian (+X) runs. The surfaces cross there at
/// about 4.3e-4 or 6.1e-4 rad, on the seam at z = +-sqrt(1080^2 - (c + 235)^2). Every
/// boundary of a surface crossed at under 6.1e-4 rad (upstream's "2 deg" read as degrees)
/// passed as tangent to the curve, so that crossing on the seam was taken for a touching
/// point, and the curve's two pieces either side of the seam stopped short of it, 2e-4 apart:
/// the difference was refused ("no radial edge use is left after culling"). Turned away from
/// the seam, or 3e-4 inside, it built.
///
/// V = (4/3) pi 1080^3 less the integral over z in [-360, 600] of the lens of the sphere's
/// section, a disc r sqrt(1080^2 - z^2), and the cylinder's disc r 235 at distance c (the
/// circles' two segment areas, exact per section, integrated by adaptive quadrature at 30
/// digits, split at the seam crossings): 154977876.0433787458 for c = 844.9999 and
/// 154977899.2258393060 for c = 844.9998.
#[test]
#[allow(clippy::disallowed_methods)] // the seam's turn places the test body, not ops geometry
fn a_cylinder_just_inside_a_ball_at_its_seam_is_cut_from_it() {
    all_fixes();
    let ball = 4.0 / 3.0 * PI * det::powi(1080.0_f64, 3);
    for (c, cut) in [
        (844.9999, 154_977_876.043_378_75),
        (844.9998, 154_977_899.225_839_3),
    ] {
        let sphere = make_sphere([0.0; 3], 1080.0).unwrap();
        let hole = solidcore_ops::make_cylinder([0.0; 3], 235.0, 960.0).unwrap();
        // the cylinder's seam turned 0.6131 rad about its axis, as SolidCraft's are
        let (s, k) = det::sin_cos(0.6131_f64);
        hole.transform(&[
            [k, s, 0.0, 0.0],
            [-s, k, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [c, 0.0, -360.0, 1.0],
        ])
        .unwrap();
        let d = boolean(sphere, hole, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{c}: {e}"))
            .unwrap();
        let want = ball - cut;
        assert!(
            (volume(&d) - want).abs() <= 1e-9 * want,
            "{c}: {} {want}",
            volume(&d)
        );
        assert!(d.is_manifold_solid().unwrap(), "{c}");
        assert_eq!(d.check(CheckLevel::All).unwrap().failures, 0, "{c}");
    }
}

/// solidcraft#29889: a torus about Z (R 20000, r 12000.00002) less a cylinder r 40000, 40000
/// high, standing on the origin along (0.6, 0, 0.8). Its base, the plane 0.6x + 0.8z = 0, passes
/// 0.6 * 20000 = 12000 from the centre of the torus's seam meridian (the circle about (20000,
/// 0, 0) in y = 0), 2e-5 inside the tube, so the seam crosses it twice: at (12800, 0, -9600) +-
/// 0.69282 (0.8, 0, -0.6) (half-chord sqrt(2 * 12000.00002 * 2e-5 - 4e-10)), 1.38564 apart and
/// at 5.8e-5 rad. The curve/surface solve found both crossings, then called them one solution
/// (they agree within 1e-4 of each parameter's interval: 1.75e-5 of the seam's [0, 1], 1.39 of
/// the plane's 1.7e5) and kept one. The intersection curve through the other was traced without
/// it and left open 0.005 beside it, and the difference was refused ("the merge put a face in
/// the wrong sector").
///
/// The cylinder holds all of the torus on the side 0.6x + 0.8z > 0 (no point of the torus is
/// farther than R + r = 32000.00002 from the origin), and the plane passes through the torus's
/// centre, where p -> -p maps the torus onto itself and each side of the plane onto the other:
/// what is left is half the torus, V = pi^2 R r^2 = 360000001200000001/125000 pi^2 =
/// 28424460769885.555.
#[test]
fn a_torus_cut_a_hair_inside_its_seams_tangency_keeps_its_half() {
    all_fixes();
    let torus = solidcore_ops::make_torus([0.0; 3], 20000.0, 12000.00002).unwrap();
    let tool = solidcore_ops::make_cylinder([0.0; 3], 40000.0, 40000.0).unwrap();
    // Z onto the axis (0.6, 0, 0.8): a turn about Y with sine 0.6 and cosine 0.8
    tool.transform(&[
        [0.8, 0.0, -0.6, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.6, 0.0, 0.8, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let d = boolean(torus, tool, BooleanOp::Subtract)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap();
    let want = 28_424_460_769_885.555;
    assert!(
        (volume(&d) - want).abs() <= 1e-9 * want,
        "{} {want}",
        volume(&d)
    );
    assert!(d.is_manifold_solid().unwrap());
    assert_eq!(d.check(CheckLevel::All).unwrap().failures, 0);
    // a vertex at each crossing of the seam: (12800, 0, -9600) -+ h (0.8, 0, -0.6), h =
    // sqrt(12000.00002^2 - 12000^2) = sqrt(0.4800000004) = 0.69282032331622605
    let (_, brep) = common::kernel_copy(&d);
    for p in [
        [12_799.445_743_741_347, 0.0, -9_599.584_307_806_01],
        [12_800.554_256_258_653, 0.0, -9_600.415_692_193_99],
    ] {
        let nearest_sq = brep
            .vertices()
            .ids()
            .map(|v| {
                let q = brep.vertex(v).unwrap().point;
                let (dx, dy, dz) = (q.x - p[0], q.y - p[1], q.z - p[2]);
                dx * dx + dy * dy + dz * dz
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            nearest_sq <= 1e-10,
            "{p:?}: nearest vertex, squared {nearest_sq}"
        );
    }
}

/// solidcraft#31834: a torus about Z (R 30000, r 8000) and a block whose base, square to the axis,
/// passes g = 1e-4 below the torus's top circle. The plane crosses the tube at rho = R -+ h, h =
/// sqrt(g (2 r - g)) = 1.26491, so it cuts the torus in two circles, and the block holds the thin
/// ring between them. The meridian's two crossings with the plane are 5.6e-5 of the meridian's
/// interval apart, and were called one (within 1e-4 of it): one circle was lost, and both the
/// intersection and the difference were refused. The same bodies turned, and turned far from the
/// origin, are cut alike.
///
/// The ring is the tube's circular segment turned about the axis (Pappus: the segment is
/// symmetric about rho = R), V = 2 pi R r^2 (x - sin x) / 2 with x = 2 asin(h / r) and g = 8000 -
/// 7999.9999 as the block's base has it: 31.790682487395287. What the cut takes off the torus,
/// 2 pi^2 R r^2 = 37899280900183.137, is read to the rounding of that volume (0.0078 a place).
/// The ring's own volume is the difference of two faces' of 1.5e9 each and reads only to about
/// 1e-3 of it, so the ring is proved by its two faces, the two circles and its middle instead.
///
/// The same plane 1.2e-5 below the top is within the intersection tolerance (2e-5) of the torus
/// all over the ring, which no boolean can place: the torus is left whole, as before, its one
/// face and all of its volume (the ring there would be 1.32151, by the same formula).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_plane_a_hair_below_a_large_toruss_top_cuts_its_ring() {
    all_fixes();
    let (major, r, base) = (30000.0, 8000.0, 7999.9999);
    let (ring, whole) = (31.790_682_487_395_287, 37_899_280_900_183.137);
    let depth: f64 = r - base;
    let h = (depth * (2.0 * r - depth)).sqrt();
    let turn = |angle| solidcore_ops::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], angle).unwrap();
    let cut = |at: [f64; 3], turned: bool, base: f64, op: BooleanOp| {
        let torus = solidcore_ops::make_torus(at, major, r).unwrap();
        let corner = [at[0] - 4e4, at[1] - 4e4, at[2] + base];
        let block = make_box(corner, [8e4, 8e4, 1e4]).unwrap();
        if turned {
            torus.transform(&turn(0.7)).unwrap();
            block.transform(&turn(0.7)).unwrap();
        }
        boolean(torus, block, op).unwrap_or_else(|e| panic!("{at:?} {turned} {base} {op:?}: {e}"))
    };
    let far = [1e5, -2e5, 5e4];
    for (at, turned) in [([0.0; 3], false), ([0.0; 3], true), (far, true)] {
        for op in [BooleanOp::Intersect, BooleanOp::Subtract] {
            let what = format!("{at:?} {turned} {op:?}");
            let d = cut(at, turned, base, op).unwrap_or_else(|| panic!("{what}: nothing left"));
            assert!(d.is_manifold_solid().unwrap(), "{what}");
            assert_eq!(d.check(CheckLevel::All).unwrap().failures, 0, "{what}");
            assert_eq!(d.solid_count().unwrap(), 1, "{what}");
            // the ring's two faces; the rest is the plane's ring and the tube either side of its
            // seam round the torus's outside
            let kept = op == BooleanOp::Intersect;
            assert_eq!(d.counts().unwrap()[0], if kept { 2 } else { 3 }, "{what}");
            if !kept {
                let taken = whole - volume(&d);
                assert!((taken - ring).abs() <= 0.1, "{what}: {taken} {ring}");
            }
            if turned {
                d.transform(&turn(-0.7)).unwrap();
            }
            // the middle of the ring at the top of the tube: in the ring, gone from the rest
            let middle = [at[0], at[1] - major, at[2] + 0.5 * (base + r)];
            let class = d.classify_point(middle).unwrap();
            assert_eq!(class == PointClass::Inside, kept, "{what}: {class:?}");
            // a circle at each crossing, h either side of R: a vertex on each
            let (_, brep) = common::kernel_copy(&d);
            let off: Vec<f64> = brep
                .vertices()
                .ids()
                .map(|v| brep.vertex(v).unwrap().point)
                .filter(|p| (p.z - at[2] - base).abs() < 1e-8)
                .map(|p| det::hypot(p.x - at[0], p.y - at[1]) - major)
                .collect();
            for side in [-h, h] {
                assert!(
                    off.iter().any(|x| (x - side).abs() < 1e-5),
                    "{what}: no vertex {side} off {major}: {off:?}"
                );
            }
        }
    }
    let thin = r - 1.2e-5;
    assert!(cut([0.0; 3], false, thin, BooleanOp::Intersect).is_none());
    let left = cut([0.0; 3], false, thin, BooleanOp::Subtract).unwrap();
    // (the ring there is 1.32, so losing it would show)
    assert!((volume(&left) - whole).abs() <= 0.1);
    assert_eq!(left.counts().unwrap()[0], 1);
}

/// The blind coaxial cut in issue #29913 leaves one connected solid. Its two cylinder walls,
/// two full discs and top annulus make five faces. Four circles and two cylinder seams make
/// six edges and put one vertex on each circle.
#[test]
fn a_coaxial_cut_keeps_its_thin_tube_attached() {
    all_fixes();
    let outer_radius = 10_000.0;
    let half_height = 15_000.0;
    let cylinder = |center, radius, height| {
        // `solid.cylinder` extrudes one circle with its seam away from the frame axes.
        let seam = 0.6131;
        let circle = Curve::Arc {
            center,
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: seam,
            end: seam + TAU,
        };
        extrude(
            &[circle],
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    for [x, y, z] in [[100_000.0, -200_000.0, 50_000.0], [0.0; 3]] {
        for wall in [0.0001, 0.00001, 0.000005, 0.000015] {
            let bore_radius = outer_radius - wall;
            let stock = cylinder([x, y, z], outer_radius, 2.0 * half_height);
            let tool = cylinder([x, y, z + half_height], bore_radius, half_height);
            let at = format!("wall {wall} at [{x}, {y}, {z}]");
            let cut = boolean(stock, tool, BooleanOp::Subtract)
                .unwrap_or_else(|error| panic!("{at}: {error}"))
                .unwrap_or_else(|| panic!("{at}: the cut left no solid"));
            assert_eq!(cut.solid_count().unwrap(), 1, "{at}");
            assert_eq!(cut.counts().unwrap(), [5, 6, 4], "{at}");
            assert!(cut.is_manifold_solid().unwrap(), "{at}");
            let (record, _) = cut
                .to_record()
                .unwrap_or_else(|error| panic!("{at}: {error}"));
            assert_eq!(record.shells.len(), 1, "{at}");
            let slack = solidcore::nurbs::math::gamma(128)
                * (x.abs().max(y.abs()).max(z.abs()) + outer_radius);
            let mut radii = Vec::new();
            let mut plane_loops = Vec::new();
            for face in record.faces {
                match face.surface {
                    Surface::Cylinder { frame, radius } => {
                        assert!((frame.origin[0] - x).abs() <= slack, "{at}");
                        assert!((frame.origin[1] - y).abs() <= slack, "{at}");
                        assert!(frame.x_axis[2].abs() * radius <= slack, "{at}");
                        assert!(frame.y_axis[2].abs() * radius <= slack, "{at}");
                        radii.push(radius);
                    }
                    Surface::Plane { .. } | Surface::PlaneThrough { .. } => {
                        plane_loops.push(face.loops.len());
                    }
                    other => panic!("{at}: unexpected surface {other:?}"),
                }
            }
            radii.sort_by(f64::total_cmp);
            plane_loops.sort_unstable();
            assert_eq!(plane_loops, [1, 1, 2], "{at}");
            let [inner, outer] = radii.as_slice() else {
                panic!("{at}: expected two cylindrical walls, got {radii:?}");
            };
            assert!((inner - bore_radius).abs() <= slack, "{at}");
            assert!((outer - outer_radius).abs() <= slack, "{at}");
            let want_area = TAU
                * (outer_radius * outer_radius + half_height * (2.0 * outer_radius + bore_radius));
            let want_volume = PI
                * half_height
                * (outer_radius * outer_radius + wall * (outer_radius + bore_radius));
            assert!(near(cut.area(1e-8).unwrap(), want_area), "{at}");
            assert!(
                (volume(&cut) - want_volume).abs() <= 1e-10 * want_volume,
                "{at}"
            );
        }
    }
}

/// #19680's outline: the closed cubic spline SolidCraft fits through the eight points (chord
/// lengths, C2 all round, closed at its first point (2, 0)), as one B-spline the way SolidCraft's
/// profiles pass it: the Bézier pieces joined end to end, each span as long as keeps the joint C1.
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn issue_19680_outline() -> (Vec<[Vec2; 4]>, Curve) {
    let p = [
        (2.0, 0.0),
        (1.51, 1.14),
        (0.0, 1.35),
        (-1.51, 1.14),
        (-2.0, 0.0),
        (-1.31, -0.986),
        (0.0, -1.65),
        (1.31, -0.986),
        (2.0, 0.0),
    ]
    .map(|(x, y)| Vec2 { x, y });
    let pieces = solidcore_ops::fit_projection::fit_beziers(&p, true).unwrap();
    let (mut points, mut knots) = (Vec::<[f64; 4]>::new(), vec![0.0; 4]);
    let (mut at, mut span) = (0.0, 1.0);
    for (i, b) in pieces.iter().enumerate() {
        let q = |v: Vec2| [v.x, v.y, 0.0, 1.0];
        if i == 0 {
            points.extend(b.iter().copied().map(q));
            continue;
        }
        let (last, before) = (points[points.len() - 1], points[points.len() - 2]);
        let ending = det::hypot(last[0] - before[0], last[1] - before[1]) / span;
        let starting = det::hypot(b[1].x - b[0].x, b[1].y - b[0].y);
        at += span;
        span = starting / ending;
        points.extend(b.iter().skip(1).copied().map(q));
        knots.extend([at; 3]);
    }
    knots.extend([at + span; 4]);
    let curve = Curve::Nurbs {
        degree: 3,
        points,
        knots,
    };
    (pieces, curve)
}

/// The area inside the closed cubic Bézier `pieces` (counter-clockwise), by Green's theorem:
/// the sum of (x y' - y x') / 2 over each piece, a quintic in its parameter, which the
/// three-point Gauss-Legendre rule integrates exactly.
fn bezier_loop_area(pieces: &[[Vec2; 4]]) -> f64 {
    pieces.iter().map(|b| bezier_green(b, 0.0, 1.0)).sum()
}

/// The point and the derivative of the cubic Bézier `b` at `t`.
fn bezier_at(b: &[Vec2; 4], t: f64) -> ([f64; 2], [f64; 2]) {
    let s = 1.0 - t;
    let w = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    let dw = [
        -3.0 * s * s,
        3.0 * s * (s - 2.0 * t),
        3.0 * t * (2.0 * s - t),
        3.0 * t * t,
    ];
    let mut p = [0.0; 2];
    let mut d = [0.0; 2];
    for i in 0..4 {
        p[0] += w[i] * b[i].x;
        p[1] += w[i] * b[i].y;
        d[0] += dw[i] * b[i].x;
        d[1] += dw[i] * b[i].y;
    }
    (p, d)
}

/// ∫ (x y' - y x') / 2 dt over the Bézier `b` from `t0` to `t1` (three-point Gauss-Legendre,
/// exact for the quintic integrand).
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn bezier_green(b: &[Vec2; 4], t0: f64, t1: f64) -> f64 {
    let g = 0.6_f64.sqrt();
    let (mid, half) = (0.5 * (t0 + t1), 0.5 * (t1 - t0));
    [(-g, 5.0 / 9.0), (0.0, 8.0 / 9.0), (g, 5.0 / 9.0)]
        .iter()
        .map(|&(x, w)| {
            let (p, d) = bezier_at(b, mid + half * x);
            w * half * 0.5 * (p[0] * d[1] - p[1] * d[0])
        })
        .sum()
}

/// The parameters in [0, 1] where the cubic Bézier `b` crosses the circle of radius `r`
/// about `c`: the sign changes of |B(t) - c|² - r² on a grid of 2^17 steps, each bisected
/// to the last bit.
fn bezier_circle_crossings(b: &[Vec2; 4], c: [f64; 2], r: f64) -> Vec<f64> {
    let f = |t: f64| {
        let (p, _) = bezier_at(b, t);
        let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
        dx * dx + dy * dy - r * r
    };
    let n = 1 << 17;
    let mut roots = Vec::new();
    for i in 0..n {
        let (mut lo, mut hi) = (f64::from(i) / f64::from(n), f64::from(i + 1) / f64::from(n));
        if f(lo).signum() == f(hi).signum() {
            continue;
        }
        for _ in 0..80 {
            let m = 0.5 * (lo + hi);
            if f(m).signum() == f(lo).signum() {
                lo = m;
            } else {
                hi = m;
            }
        }
        roots.push(0.5 * (lo + hi));
    }
    roots
}

/// #19680 (S8071): a 2 mm extrusion of the closed spline through (2, 0), (1.51, 1.14), ...
/// closed at (2, 0), less a blind hole of radius 0.145 from z = 1 up through the top, its
/// axis at x = 1.855 - d. The outline leans about 7° at (2, 0), so the hole's circle leaves
/// the outline between y ≈ -0.0376 and y ≈ -7.7e-5 (at d = 1e-5), and passes d from the
/// outline's seam: a wall at most d thick is left beside the seam. The line L1 where the
/// hole's wall meets the spline wall lies 7.8e-5 from the seam (1.2e-4 at d = 1.5e-5), and
/// the rims cross the seam at the same 7° as they cross the outline: the seam vertices
/// took L1's ends, "One edge or two" kept L1 and the seam piece as two edges between them
/// (the B-spline side has no proved reach, so the seam stands for L1 only within the band
/// of both tolerances, 2e-5), and the check refused coincident edges (`SmFace` 33, 34, loop
/// 2) from d = 5e-6 to 1.2e-5, and the merge an open loop at 1.5e-5 and 1.8e-5.
///
/// Closed form: the profile's area A by Green's theorem over its eight cubic pieces
/// (9.373966815733254 mm²), and the hole's cross-section, the disc less the lens of it
/// outside the outline, the lens bounded by the last piece between its two crossings of
/// the circle and the circle's arc back (Green's theorem again; on the arc,
/// (x dy - y dx) / 2 = (r² + r (cx cos φ + cy sin φ)) dφ / 2). The hole runs 1 mm deep:
/// V = 2 A - (π r² - lens), 18.681923069639971 mm³ at d = 1e-5. The wall left between L1
/// and the seam is under d thick and within both tolerances of the hole, so the body may
/// take it as the hole's wall: the volume is the closed form within that wall, d times
/// L1's distance from the seam over the 1 mm height.
///
/// The seam's crossings with the hole's rims are known only 2e-5 / sin 7° = 7.9e-5 along the
/// rims, which takes L1's end into the seam's corner vertex at the top and the bottom. L1 and
/// the seam piece are one edge only where they bound a proved strip (docs/booleans.md, the
/// strip beside a seam). At d = 1.5e-5 the cut is still refused, by name
/// (`Error::LoopLeftOpen`), rather than leave a sliver between two edges.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn a_hole_whose_wall_passes_a_hair_from_an_extruded_splines_seam_leaves_one_valid_body() {
    all_fixes();
    for d in [5e-6, 1e-5, 1.5e-5] {
        let (part, hole, want, wall) = issue_19680_first_hole(d);
        let cut = boolean(part, hole, BooleanOp::Subtract);
        // at 1.5e-5 the cut is still refused, by name (the intersection loop left open across
        // the cut), never a body with a sliver
        if d > 1.2e-5 {
            assert!(
                matches!(cut, Err(Error::LoopLeftOpen(_))),
                "{d}: {:?}",
                cut.map(|_| ())
            );
            continue;
        }
        let cut = cut.unwrap_or_else(|e| panic!("{d}: {e}")).unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{d}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1, "{d}");
        let v = cut.volume(1e-11).unwrap();
        assert!(
            (v - want).abs() <= wall,
            "{d}: volume {v}, closed form {want}, wall {wall}"
        );
    }
}

/// #19680's part and first hole at the offset `d` (see
/// `a_hole_whose_wall_passes_a_hair_from_an_extruded_splines_seam_leaves_one_valid_body`): the
/// 2 mm extrusion of the issue's outline, the hole (radius 0.145, axis at x = 1.855 - d, from
/// z = 1 up through the top), the closed form of the part less the hole,
/// V = 2 A - (π r² - lens), and the thin wall's bound on the volume, d times L1's distance from
/// the seam over the 1 mm height.
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn issue_19680_first_hole(d: f64) -> (Body, Body, f64, f64) {
    let (pieces, outline) = issue_19680_outline();
    let area = bezier_loop_area(&pieces);
    assert!((area - 9.373966815733254).abs() < 1e-12, "{area}");
    let r = 0.145;
    let c = [1.855 - d, 0.0];
    let last = pieces.last().unwrap();
    let roots = bezier_circle_crossings(last, c, r);
    assert_eq!(roots.len(), 2, "{d}: {roots:?}");
    let (t1, t2) = (roots[0], roots[1]);
    let angle = |t: f64| {
        let (p, _) = bezier_at(last, t);
        det::atan2(p[1] - c[1], p[0] - c[0])
    };
    let (phi1, phi2) = (angle(t1), angle(t2));
    // the curve from t1 to t2, then the arc from phi2 back to phi1
    let along_curve = bezier_green(last, t1, t2);
    let along_arc = 0.5
        * (r * r * (phi1 - phi2)
            + r * (c[0] * (det::sin(phi1) - det::sin(phi2))
                - c[1] * (det::cos(phi1) - det::cos(phi2))));
    let lens = (along_curve + along_arc).abs();
    let want = 2.0 * area - (PI * r * r - lens);
    let part = extrude(
        std::slice::from_ref(&outline),
        [0.0, 0.0, 1.0],
        2.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let hole = cylinder_with_seam([c[0], 0.0, 1.0], r, 1.0, 0.6131_f64.to_degrees());
    // the thin wall: d thick at most, from the seam (2, 0) to L1, 1 mm high
    let (l1, _) = bezier_at(last, t2);
    let wall = d * det::hypot(2.0 - l1[0], l1[1]);
    (part, hole, want, wall)
}

/// #19680's whole script, at the offsets the check refused with `SmFace` tests 33 and 34
/// ("Face has Coincident Edges", "partially Coincident Edges") and loop 2: d = 5e-6, and
/// 1e-5 as the issue drills it. After the first hole, a second one of radius 0.12 is cut
/// 0.8 deep at the outline's centre (0, 0), from z = 1.2 up through the top, 1.6 mm from the
/// first and well inside the outline (it reaches y = 1.35 and -1.65). Both cuts give one valid
/// solid. The second hole takes its whole cylinder, π 0.12² 0.8 = 0.0361911473: V = 2 A -
/// (π 0.145² - lens) - π 0.12² 0.8, 18.645731922 mm³ at d = 1e-5, within the first hole's thin
/// wall as before.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn issue_19680s_second_hole_is_cut_beside_the_first_holes_thin_wall() {
    all_fixes();
    for d in [5e-6, 1e-5] {
        let (part, hole, first, wall) = issue_19680_first_hole(d);
        let want = first - PI * 0.12 * 0.12 * 0.8;
        if (d - 1e-5).abs() < 1e-12 {
            assert!((want - 18.645731922).abs() < 1e-8, "{want}");
        }
        let cut = boolean(part, hole, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{d}: {e}"))
            .unwrap();
        let second = cylinder_with_seam([0.0, 0.0, 1.2], 0.12, 0.8, 0.0);
        let cut = boolean(cut, second, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{d}, the second hole: {e}"))
            .unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{d}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1, "{d}");
        let v = cut.volume(1e-11).unwrap();
        assert!(
            (v - want).abs() <= wall,
            "{d}: volume {v}, closed form {want}, wall {wall}"
        );
    }
}

/// The prism of `profile` 1 high along z, at B-rep tolerance `brep_tol` and its edges and
/// vertices at `tol`.
fn prism_at_tolerances(profile: &[Curve], brep_tol: f64, tol: f64) -> Body {
    let body = extrude(
        profile,
        [0.0, 0.0, 1.0],
        1.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let (mut record, _) = body.to_record().unwrap();
    record.tolerance = brep_tol;
    for edge in &mut record.edges {
        edge.tolerance = tol;
    }
    for vertex in &mut record.vertices {
        vertex.tolerance = tol;
    }
    let (body, _) = Body::from_record(&record, true).unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    body
}

/// solidcore#3670: two prisms stacked on the plane z = 1, both of the same outline except
/// over its top, which is a circular arc of radius 0.8 on the lower one and an elliptic arc
/// through the same ends on the upper one, `gap` inside the circle at the top. Both are at
/// B-rep tolerance 2e-5 with edges and vertices at `tol`, as fillets carry them. Their union
/// left a two-edge lens on z = 1 between the arcs, which `SmFace` test 33 calls coincident
/// because the arcs lie within the sum of the two edges' tolerances; the lens collapse proved
/// them together only within the larger one and kept the lens, and the check refused the
/// union ("Face has Coincident Edges"). The union is one valid solid of the two prisms'
/// volumes added, with no face left on z = 1. Arcs farther apart than the sum (the last
/// case, 2e-4 against 8e-5) keep their lens: one face on z = 1, which the check accepts.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn prisms_on_a_plane_whose_arcs_lie_within_their_tolerances_sum_unite() {
    all_fixes();
    let r = 0.8;
    let c = r / 2.0_f64.sqrt();
    let sides = |z: f64| {
        vec![
            Curve::Line {
                start: [-c, c, z],
                end: [-c, -1.0, z],
            },
            Curve::Line {
                start: [-c, -1.0, z],
                end: [c, -1.0, z],
            },
            Curve::Line {
                start: [c, -1.0, z],
                end: [c, c, z],
            },
        ]
    };
    // (edge tolerance, gap, faces left on z = 1)
    for (tol, gap, lenses) in [
        (4e-5, 5e-5, 0),
        (8e-5, 6e-5, 0),
        (8e-5, 8e-5, 0),
        (4e-5, 2e-4, 1),
    ] {
        // the ellipse x^2/a^2 + y^2/b^2 = 1 through (±c, c), its top b = r - gap
        let b = r - gap;
        let a = c / (1.0 - c * c / (b * b)).sqrt();
        let t0 = det::atan2(c / b, c / a);
        let mut lower = vec![Curve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: PI / 4.0,
            end: 3.0 * PI / 4.0,
        }];
        lower.extend(sides(0.0));
        // the unit circle's arc from t0 to pi - t0 as a rational quadratic, scaled by (a, b)
        let w = det::sin(t0);
        let mut upper = vec![Curve::Nurbs {
            degree: 2,
            points: vec![[c, c, 1.0, 1.0], [0.0, b / w, 1.0, w], [-c, c, 1.0, 1.0]],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        }];
        upper.extend(sides(1.0));
        let square = 2.0 * c * (c + 1.0);
        let circle_cap = r * r / 2.0 * (PI / 2.0 - 1.0);
        let span = PI - 2.0 * t0;
        let ellipse_cap = a * b / 2.0 * (span - det::sin(span));
        let want = 2.0 * square + circle_cap + ellipse_cap;

        let joined = boolean(
            prism_at_tolerances(&lower, 2e-5, tol),
            prism_at_tolerances(&upper, 2e-5, tol),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "tol {tol}, gap {gap}: {}", report.text);
        assert_eq!(joined.solid_count().unwrap(), 1, "tol {tol}, gap {gap}");
        let v = joined.volume(1e-11).unwrap();
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "tol {tol}, gap {gap}: volume {v}, closed form {want}"
        );
        // the upper prism covers the lower one's top but for the lens, which goes unless
        // its arcs lie farther apart than the sum of their tolerances
        let (record, _) = joined.to_record().unwrap();
        let on_z1 = |p: [f64; 3]| (p[2] - 1.0).abs() <= 1e-12;
        let at_z1 = record
            .faces
            .iter()
            .filter(|face| match &face.surface {
                Surface::Plane {
                    origin,
                    u_axis,
                    v_axis,
                } => on_z1(*origin) && u_axis[2].abs() <= 1e-12 && v_axis[2].abs() <= 1e-12,
                Surface::PlaneThrough {
                    origin,
                    u_point,
                    v_point,
                } => on_z1(*origin) && on_z1(*u_point) && on_z1(*v_point),
                _ => false,
            })
            .count();
        assert_eq!(at_z1, lenses, "tol {tol}, gap {gap}: faces on z = 1");
    }
}

/// #22596: countersinks cut one by one into a plate far from the origin. Each boolean there
/// moves both operands to the origin and back, and each move bounds every trim of the plate
/// again (`cover_moved_trims`): the rims of every earlier countersink's cone were bisected
/// again on both moves of every later boolean, so each hole cost more than the one before.
/// Each cut now bisects only the trims its own moves meet for the first time: as many for the
/// last hole's cuts as for the second's. The bounds kept for that change no result: with the
/// kernel's memos off, every edge keeps the same tolerance bit for bit. The plate is one closed
/// solid of the plate's volume less each countersink's: the bore, `pi 3.5^2 9`, and the cone's
/// flare past it, from radius 3.5 (`z = 7`) to 5.5 at the top (`z = 9`, slope 1):
/// `pi (5.5^3 - 3.5^3) / 3 - pi 3.5^2 2`, that is `50 pi / 3`.
#[test]
fn countersinks_far_from_the_origin_bisect_as_few_trims_for_each_later_hole() {
    all_fixes();
    let x0 = 3600.0;
    let holes = 4;
    // (the plate after the cuts, its edges' tolerances and the fitted trim bisections of each
    // hole's two cuts)
    let cut = |memoize: bool| {
        let mut k = solidcore::Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            memoize_curve_caches: memoize,
            ..solidcore::Kernel::default()
        };
        let mut held = |b: Body| {
            let record = b.to_record().unwrap().0;
            solidcore_convert::brep::to_kernel(&mut k, &record, true)
                .unwrap()
                .0
        };
        let mut tools = Vec::new();
        for i in 0..holes {
            let x = x0 + 20.0 + 22.0 * f64::from(i);
            let y = if i % 2 == 0 { 30.0 } else { 80.0 };
            let bore = solidcore_ops::make_cylinder([x, y, -1.0], 3.5, 11.0).unwrap();
            let cone = make_cone([x, y, 4.0], 0.5, 6.5, 6.0).unwrap();
            tools.push([held(bore), held(cone)]);
        }
        let mut plate = held(make_box([x0, 0.0, 0.0], [150.0, 110.0, 9.0]).unwrap());
        let mut bisections = Vec::new();
        for [bore, cone] in tools {
            let mut per_cut = [0; 2];
            for (n, tool) in per_cut.iter_mut().zip([bore, cone]) {
                k.work_counters.reset();
                plate =
                    solidcore::boolean::api_brep::boolean_difference(&mut k, plate, tool).unwrap();
                *n = k.work_counters.fitted_trim_bisections();
            }
            bisections.push(per_cut);
        }
        let tolerances: Vec<u64> = plate
            .edges()
            .iter()
            .map(|(_, e)| e.tolerance.to_bits())
            .collect();
        let (record, _) = solidcore_convert::brep::to_record(&mut k, &mut plate).unwrap();
        (record, tolerances, bisections)
    };
    let (record, tolerances, bisections) = cut(true);
    assert_eq!(
        bisections.last(),
        bisections.get(1),
        "fitted trim bisections per cut, hole by hole: {bisections:?}"
    );
    let (_, unkept, _) = cut(false);
    assert_eq!(
        tolerances, unkept,
        "edge tolerances with and without kept bounds"
    );

    let (plate, _) = Body::from_record(&record, false).unwrap();
    let hole = PI * 3.5 * 3.5 * 9.0 + 50.0 * PI / 3.0;
    let want = 150.0 * 110.0 * 9.0 - f64::from(holes) * hole;
    assert!(near(volume(&plate), want), "{} {want}", volume(&plate));
    assert_eq!(plate.solid_count().unwrap(), 1);
    assert_eq!(plate.check(CheckLevel::All).unwrap().failures, 0);
}

/// How [`far_cuts`] moves its operands far from the origin (#22596).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FarWay {
    /// As the boolean moves them itself: to the origin and back in its temporary scope.
    Boolean,
    /// As the boolean moved them before #22596: the operands to the origin and the result back
    /// by the public rigid move (`transform_with_notifications`), which proves every trim on
    /// both moves, around a boolean at the origin, which does not move them again.
    ProvedMoves,
}

/// One edge of [`Bits`]: its tolerance, interval, curve and its uses' UV trims.
type EdgeBits = (u64, [u64; 2], Option<u128>, Vec<Option<u128>>);

/// The geometry of a kernel B-rep bit for bit, by entity: each vertex's point and tolerance;
/// each edge's tolerance, interval, curve and its uses' UV trims; each face's surface (curves
/// and surfaces by their content digests; one without a digest, such as a blend's surface, by
/// [`sampled`] instead, so that it counts as kept only where it evaluates alike bit for bit).
#[derive(Default)]
struct Bits {
    vertices: std::collections::BTreeMap<String, ([u64; 3], u64)>,
    edges: std::collections::BTreeMap<String, EdgeBits>,
    faces: std::collections::BTreeMap<String, Option<u128>>,
    /// Each vertex's point and each edge's end points, for [`far_cuts`]'s untouched check.
    points: std::collections::BTreeMap<String, [f64; 3]>,
    edge_ends: std::collections::BTreeMap<String, [String; 2]>,
    /// The curves, trims and surfaces without a digest, given by [`sampled`].
    sampled: usize,
}

/// A stand-in digest for geometry without a content digest: the bits of `points`, each an
/// evaluation of it, hashed, with the top bit set (no content digest is compared with it, as
/// each kind of geometry takes one or the other alike in the runs compared).
fn sampled(points: &[[f64; 3]]) -> u128 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in points {
        for c in p {
            c.to_bits().hash(&mut h);
        }
    }
    u128::from(h.finish()) | (1 << 127)
}

/// `n + 1` even parameters of `[lo, hi]`.
fn even_params(lo: f64, hi: f64, n: u32) -> impl Iterator<Item = f64> {
    (0..=n).map(move |i| lo + (hi - lo) * f64::from(i) / f64::from(n))
}

fn bits_of(k: &solidcore::Kernel, b: &solidcore::topology::Brep) -> Bits {
    use solidcore::curve::curve::Curve as KCurve;
    let mut out = Bits::default();
    let xyz = |p: solidcore::Point3| [p.x, p.y, p.z];
    // (each face's UV points: its uses' trims evaluated at their edges' even parameters, for
    // [`sampled`] of a surface without a digest)
    let mut face_uv: std::collections::BTreeMap<String, Vec<solidcore::Point2>> =
        std::collections::BTreeMap::new();
    for (id, v) in b.vertices().iter() {
        let p = v.point;
        out.vertices.insert(
            format!("{id:?}"),
            (
                [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()],
                v.tolerance.to_bits(),
            ),
        );
        out.points.insert(format!("{id:?}"), [p.x, p.y, p.z]);
    }
    for (id, e) in b.edges().iter() {
        let (lo, hi) = (e.interval.min(), e.interval.max());
        let mut digest = |c: &KCurve| {
            c.content_id().or_else(|| {
                out.sampled += 1;
                let points: Vec<[f64; 3]> = even_params(lo, hi, 16)
                    .map(|t| xyz(c.evaluate_point(k, t).unwrap()))
                    .collect();
                Some(sampled(&points))
            })
        };
        let mut trims = Vec::new();
        for &eu in &e.edgeuses {
            let trim = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref();
            trims.push(trim.and_then(&mut digest));
            if let (Some(trim), Some(f)) =
                (trim, solidcore::topology::edgeuse::p1::face(b, eu).unwrap())
            {
                face_uv
                    .entry(format!("{f:?}"))
                    .or_default()
                    .extend(even_params(lo, hi, 16).map(|t| {
                        let uv = trim.evaluate_point(k, t).unwrap();
                        solidcore::Point2::new(uv.x, uv.y)
                    }));
            }
        }
        let curve = e.curve.as_ref().and_then(&mut digest);
        out.edges.insert(
            format!("{id:?}"),
            (
                e.tolerance.to_bits(),
                [lo.to_bits(), hi.to_bits()],
                curve,
                trims,
            ),
        );
        out.edge_ends.insert(
            format!("{id:?}"),
            [
                format!("{:?}", e.vertices[0]),
                format!("{:?}", e.vertices[1]),
            ],
        );
    }
    for (id, f) in b.faces().iter() {
        let id = format!("{id:?}");
        let digest = f.surface.as_ref().and_then(|s| {
            s.content_id().or_else(|| {
                out.sampled += 1;
                let points: Vec<[f64; 3]> = face_uv
                    .get(&id)
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|&uv| xyz(s.evaluate_point(k, uv).unwrap()))
                    .collect();
                Some(sampled(&points))
            })
        });
        out.faces.insert(id, digest);
    }
    out
}

/// Of the entities in both `a` and `b`, how many are bit for bit the same, per kind (vertices,
/// edges, faces).
fn bits_kept(a: &Bits, b: &Bits) -> [usize; 3] {
    fn kept<V: PartialEq>(
        a: &std::collections::BTreeMap<String, V>,
        b: &std::collections::BTreeMap<String, V>,
    ) -> usize {
        a.iter().filter(|(k, v)| b.get(*k) == Some(*v)).count()
    }
    [
        kept(&a.vertices, &b.vertices),
        kept(&a.edges, &b.edges),
        kept(&a.faces, &b.faces),
    ]
}

/// The run of [`far_cuts`]: the moved trims proved for each step's cuts, the B-rep's bits after
/// each step, and the body after the last.
struct FarRun {
    proved: Vec<u64>,
    bits: Vec<Bits>,
    plate: Body,
}

/// `steps` cut one by one from `plate` (each step's tools in order) by `way`, with the kernel's
/// memos off, so no bound is read back.
fn far_cuts(plate: &Body, steps: &[Vec<Body>], way: FarWay) -> FarRun {
    let mut k = solidcore::Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        memoize_curve_caches: false,
        ..solidcore::Kernel::default()
    };
    let held = |k: &mut solidcore::Kernel, b: &Body| {
        let record = b.to_record().unwrap().0;
        solidcore_convert::brep::to_kernel(k, &record, true)
            .unwrap()
            .0
    };
    let mut brep = held(&mut k, plate);
    let mut proved = Vec::new();
    let mut bits = vec![bits_of(&k, &brep)];
    for step in steps {
        k.work_counters.reset();
        for tool in step {
            let tool = held(&mut k, tool);
            brep = match way {
                FarWay::Boolean => {
                    solidcore::boolean::api_brep::boolean_difference(&mut k, brep, tool).unwrap()
                }
                FarWay::ProvedMoves => {
                    let mut tool = tool;
                    let shift = solidcore::boolean::merge::p1::temporary_brep_transform(
                        &k, &k, &brep, &tool,
                    )
                    .unwrap();
                    let scope = shift
                        .apply(&mut brep, &mut tool, |b, _, p, s, st| {
                            solidcore::topology::brep::p5::transform_with_notifications(
                                &mut k, b, p, s, st, None,
                            )
                        })
                        .unwrap();
                    let mut cut =
                        solidcore::boolean::api_brep::boolean_difference(&mut k, brep, tool)
                            .unwrap();
                    scope
                        .restore(Some(&mut cut), None, |b, _, p, s, st| {
                            solidcore::topology::brep::p5::transform_with_notifications(
                                &mut k, b, p, s, st, None,
                            )
                        })
                        .unwrap();
                    cut
                }
            };
        }
        proved.push(k.work_counters.moved_trims_proved());
        bits.push(bits_of(&k, &brep));
    }
    let (record, _) = solidcore_convert::brep::to_record(&mut k, &mut brep).unwrap();
    FarRun {
        proved,
        bits,
        plate: Body::from_record(&record, false).unwrap().0,
    }
}

/// The plate's edges' tolerances, sorted, bit for bit.
fn sorted_tolerances(run: &FarRun) -> Vec<f64> {
    let mut t: Vec<f64> = run
        .bits
        .last()
        .unwrap()
        .edges
        .values()
        .map(|e| f64::from_bits(e.0))
        .collect();
    t.sort_by(f64::total_cmp);
    t
}

/// The vertices and edges of `before` farther than `clear` (in x and y) from `at` that are still
/// in `after` and not bit for bit the same there, as `(vertices, edges)`.
fn untouched_changed(before: &Bits, after: &Bits, at: [f64; 2], clear: f64) -> (usize, usize) {
    let away = |v: &String| {
        before.points.get(v).is_some_and(|p| {
            let (dx, dy) = (p[0] - at[0], p[1] - at[1]);
            dx * dx + dy * dy > clear * clear
        })
    };
    let vertices = before
        .vertices
        .iter()
        .filter(|(v, bits)| away(v) && after.vertices.get(*v).is_some_and(|a| a != *bits))
        .count();
    let edges = before
        .edges
        .iter()
        .filter(|(e, bits)| {
            before.edge_ends[*e].iter().all(away) && after.edges.get(*e).is_some_and(|a| a != *bits)
        })
        .count();
    (vertices, edges)
}

/// What [`far_cuts`] checks of a run far from the origin by the boolean (`far`), against the
/// same cuts at the origin (`origin`, where nothing moves) and far from it as before #22596
/// (`proved`), with `holes` the axis of each step's cuts in x and y relative to the plate and
/// `clear` the radius past which each step's cuts change nothing:
///
/// - each step proves trims (`moved_trims_proved`), none at the origin; with `steady` (steps
///   that each cut the same), no later step more than the first;
/// - each step leaves the vertices and edges away from its cuts bit for bit as they were
///   (point, tolerance, interval, curve, trims), and keeps as many vertices, edges and faces
///   bit for bit as at the origin, where nothing moves;
/// - the plate has the topology of the origin's and of the proved moves' plate, the same
///   volume, checks valid, and its edges' tolerances are those the proved moves give, bit for
///   bit (the moves the boolean no longer proves change no tolerance decision).
fn far_from_the_origin_as_at_it(
    far: &FarRun,
    origin: &FarRun,
    proved: &FarRun,
    x0: f64,
    holes: &[[f64; 2]],
    clear: &[f64],
    steady: bool,
) {
    assert!(origin.proved.iter().all(|&n| n == 0), "{:?}", origin.proved);
    eprintln!(
        "moved trims proved per step at x = {x0}: {:?}, before #22596 {:?}",
        far.proved, proved.proved
    );
    assert!(far.proved.iter().all(|&n| n > 0), "{:?}", far.proved);
    assert!(
        !steady || far.proved.iter().all(|&n| n <= far.proved[0]),
        "moved trims proved per step: {:?}",
        far.proved
    );
    for (i, hole) in holes.iter().enumerate() {
        let at = [x0 + hole[0], hole[1]];
        let clear = clear[i];
        let changed = untouched_changed(&far.bits[i], &far.bits[i + 1], at, clear);
        let kept_far = bits_kept(&far.bits[i], &far.bits[i + 1]);
        let kept_origin = bits_kept(&origin.bits[i], &origin.bits[i + 1]);
        let kept_proved = bits_kept(&proved.bits[i], &proved.bits[i + 1]);
        let changed_proved = untouched_changed(&proved.bits[i], &proved.bits[i + 1], at, clear);
        eprintln!(
            "step {i}: kept (vertices, edges, faces) far {kept_far:?}, at the origin \
             {kept_origin:?}, before #22596 {kept_proved:?}; changed away from the cut far \
             {changed:?}, before #22596 {changed_proved:?}; without a digest {}",
            far.bits[i + 1].sampled
        );
        assert_eq!(changed, (0, 0), "step {i}: changed away from its cut");
        assert_eq!(kept_far, kept_origin, "step {i}: kept bit for bit");
    }
    let counts = |r: &FarRun| {
        let b = r.bits.last().unwrap();
        [b.vertices.len(), b.edges.len(), b.faces.len()]
    };
    assert_eq!(counts(far), counts(origin));
    assert_eq!(counts(far), counts(proved));
    assert!(
        near(volume(&far.plate), volume(&proved.plate)),
        "{} {}",
        volume(&far.plate),
        volume(&proved.plate)
    );
    assert!(
        near(volume(&far.plate), volume(&origin.plate)),
        "{} {}",
        volume(&far.plate),
        volume(&origin.plate)
    );
    for r in [far, origin, proved] {
        assert_eq!(r.plate.solid_count().unwrap(), 1);
        assert_eq!(r.plate.check(CheckLevel::All).unwrap().failures, 0);
    }
    let (t_far, t_proved) = (sorted_tolerances(far), sorted_tolerances(proved));
    eprintln!(
        "edge tolerances at x = {x0}: {t_far:?}, before #22596 {t_proved:?}, at the origin {:?}",
        sorted_tolerances(origin)
    );
    assert_eq!(
        t_far.iter().map(|t| t.to_bits()).collect::<Vec<_>>(),
        t_proved.iter().map(|t| t.to_bits()).collect::<Vec<_>>(),
        "edge tolerances far from the origin, and as the proved moves give them"
    );
}

/// #22596: countersinks cut one by one into a plate far from the origin, with the kernel's
/// memos off, so no bound is read back. Each boolean there moves both operands to the origin
/// and back (the temporary shift), and each of the two moves proved every trim of the plate
/// again (`cover_moved_trims`), the rims of every earlier hole too, and rounded them: each
/// hole cost more than the one before. The move back now sets what the cut did not change back
/// as it was, bit for bit, and proves only the trims of the edges the cut changed or made: a
/// later hole's cuts prove no more trims than the first hole's (`moved_trims_proved`), the
/// rims of the earlier holes stay bit for bit as they were, and the plate is the one the
/// proved moves of before give, to its edges' tolerances ([`far_from_the_origin_as_at_it`]).
/// At the origin no move runs, and none is proved. One countersink is the bore,
/// `pi 3.5^2 9`, and the cone's flare past it, `50 pi / 3`
/// (`countersinks_far_from_the_origin_bisect_as_few_trims_for_each_later_hole`).
#[test]
fn countersinks_far_from_the_origin_prove_only_the_trims_each_cut_makes() {
    all_fixes();
    let holes: Vec<[f64; 2]> = (0..6)
        .map(|i| {
            let x = 20.0 + 22.0 * f64::from(i);
            [x, if i % 2 == 0 { 30.0 } else { 80.0 }]
        })
        .collect();
    let run = |x0: f64, way: FarWay| {
        let steps: Vec<Vec<Body>> = holes
            .iter()
            .map(|&[x, y]| {
                vec![
                    solidcore_ops::make_cylinder([x0 + x, y, -1.0], 3.5, 11.0).unwrap(),
                    make_cone([x0 + x, y, 4.0], 0.5, 6.5, 6.0).unwrap(),
                ]
            })
            .collect();
        let plate = make_box([x0, 0.0, 0.0], [150.0, 110.0, 9.0]).unwrap();
        far_cuts(&plate, &steps, way)
    };
    let x0 = 3600.0;
    let far = run(x0, FarWay::Boolean);
    let origin = run(0.0, FarWay::Boolean);
    let proved = run(x0, FarWay::ProvedMoves);
    far_from_the_origin_as_at_it(&far, &origin, &proved, x0, &holes, &[10.0; 6], true);

    let hole = PI * 3.5 * 3.5 * 9.0 + 50.0 * PI / 3.0;
    let want = 150.0 * 110.0 * 9.0 - 6.0 * hole;
    assert!(
        near(volume(&far.plate), want),
        "{} {want}",
        volume(&far.plate)
    );
}

/// #22596: cuts far from the origin into a plate with a rounded corner, whose round's face
/// (a blend's, which keeps its definition) the move back cannot set back, so each move proves
/// its trims as before: the move away too. The cuts graze what is there. A pocket; a block
/// whose side stands `4e-6` past the pocket's wall (within the edge tolerance `1e-5`, so the
/// boolean takes the two as one); a bore through the round; a countersink away from all of
/// them. The run far from the origin keeps what each cut does not reach bit for bit, as at the
/// origin (the proved moves of before rounded edges of the round far from each cut), and gives
/// the plate the proved moves of before give, to the edges' tolerances bit for bit, and the
/// origin's topology and volume ([`far_from_the_origin_as_at_it`]).
#[test]
fn cuts_grazing_a_rounded_plate_far_from_the_origin_decide_as_the_proved_moves() {
    all_fixes();
    // (each step's cut, relative to the plate's corner, and where it lies in x and y)
    let cuts = |x0: f64| -> Vec<Vec<Body>> {
        vec![
            vec![make_box([x0 + 40.0, 30.0, 5.0], [40.0, 30.0, 10.0]).unwrap()],
            vec![make_box([x0 + 80.0 + 4e-6, 35.0, 6.0], [20.0, 20.0, 10.0]).unwrap()],
            vec![solidcore_ops::make_cylinder([x0 + 4.0, 4.0, -1.0], 2.5, 12.0).unwrap()],
            vec![
                solidcore_ops::make_cylinder([x0 + 120.0, 90.0, -1.0], 3.5, 11.0).unwrap(),
                make_cone([x0 + 120.0, 90.0, 4.0], 0.5, 6.5, 6.0).unwrap(),
            ],
        ]
    };
    let holes = [[60.0, 45.0], [90.0, 45.0], [4.0, 4.0], [120.0, 90.0]];
    let clear = [30.0, 25.0, 12.0, 10.0];
    let run = |x0: f64, way: FarWay| {
        let plate = make_box([x0, 0.0, 0.0], [150.0, 110.0, 9.0]).unwrap();
        let edge = common::edge_at(&plate, [x0, 0.0, 4.5]);
        blend(&plate, Blend::Round, &[edge], &[8.0], &[], Corners::Filled).unwrap();
        far_cuts(&plate, &cuts(x0), way)
    };
    let x0 = 3600.0;
    let far = run(x0, FarWay::Boolean);
    let origin = run(0.0, FarWay::Boolean);
    let proved = run(x0, FarWay::ProvedMoves);
    far_from_the_origin_as_at_it(&far, &origin, &proved, x0, &holes, &clear, false);
}

/// The volume a round notch of radius `r` takes out of a torus of ring radius `ring` and tube
/// radius `tube`: the notch's axis is parallel to the torus's and passes through its outer
/// equator, and the notch is cut from the equator's plane to one side, deeper than the tube. At
/// the distance rho from the torus's axis the notch covers the angle
/// 2 acos((rho² + b² − r²) / (2 rho b)), b = ring + tube the equator's radius, over the tube's
/// half height sqrt(tube² − (rho − ring)²). The integral over rho from b − r to b, by the
/// midpoint rule in t, rho = b − r (1 − cos t) / 2 (the integrand ends in a square root at
/// both ends).
#[allow(clippy::disallowed_methods)] // the test's own measure, not ops geometry
fn notch_in_a_torus_s_equator(ring: f64, tube: f64, r: f64) -> f64 {
    let b = ring + tube;
    let n = 20_000;
    let mut v = 0.0;
    for i in 0..n {
        let t = (f64::from(i) + 0.5) * PI / f64::from(n);
        let rho = b - r * (1.0 - det::cos(t)) / 2.0;
        let cover = 2.0 * det::acos(((rho * rho + b * b - r * r) / (2.0 * rho * b)).min(1.0));
        let height = (tube * tube - det::powi(rho - ring, 2)).max(0.0).sqrt();
        v += height * rho * cover * r * det::sin(t) / 2.0;
    }
    v * PI / f64::from(n)
}

/// tangency-labs/solidcraft#19261: a whole torus of radii 1.8 and 0.6 as SolidCraft revolves
/// it (about −z, from the profile circle's outer point: the seam meridian in the xz plane on
/// +x, the other seam the outer equator), and a round notch of radius 0.07 cut 0.3 deep under
/// the equator's plane, its axis through the outer equator at the arc length 0.07 + `d` from
/// the seam, on either side of it; both through their records, as SolidCraft hands them on.
/// The notch's wall lies 2.4 sin((0.07 + d) / 2.4) − 0.07 = d − 9.93e-6 from the seam
/// meridian's plane: it crosses the seam for d = 1e-6 and 5e-6, and passes it without meeting
/// it 7.14e-8 away for d = 1e-5, 1.01e-5 for 2e-5 and 4.0e-5 for 5e-5. At d = 1e-5 the
/// torus's intersection with the wall runs beside the seam, 7.14e-8 from it at its nearest
/// (0.035 under the equator), and reaches the equator 7.5e-6 from the seam's end there.
///
/// There the surface intersection took the seam's nearest point to the wall, within its
/// approximation tolerance of the wall, for a point of the curve: as a start point the trace
/// passed through (the wall on the side the torus's parameter ends at), or as the end of a
/// trace that stopped there as at a boundary (the other side). The cut's edge then lay on the
/// seam in the face's parameters where the intersection never is, and the check refused the
/// result ("Face crosses Seam", face test 29). A trace now has a point on a seam only where
/// the intersection does.
///
/// The notch is deeper than the tube under its whole footprint (the tube's half height there
/// is at most sqrt(0.6² − 0.53²) = 0.281), so it takes [`notch_in_a_torus_s_equator`] out of
/// the torus's 2 π² 1.8 0.6², wherever on the equator it is: V = 12.7896771. Three faces: the
/// torus, the notch's wall and its top in the equator's plane.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands, not ops computing geometry
fn a_notch_whose_wall_passes_a_torus_s_seam_within_the_tolerance_is_cut() {
    all_fixes();
    let (ring, tube, r, depth) = (1.8, 0.6, 0.07, 0.3);
    let rim = ring + tube;
    let want = 2.0 * PI * PI * ring * tube * tube - notch_in_a_torus_s_equator(ring, tube, r);
    assert!((want - 12.789_677_1).abs() < 5e-8, "{want}");
    let torus = || {
        let profile = [Curve::Arc {
            center: [ring, 0.0, 0.0],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: tube,
            start: 0.0,
            end: TAU,
        }];
        revolve(&profile, [0.0; 3], [0.0, 0.0, -1.0], TAU, true).unwrap()
    };
    // the notch as SolidCraft extrudes its sketch circle: the wall's seam on +x of its axis
    let notch = |x: f64, y: f64| {
        let circle = [Curve::Arc {
            center: [x, y, -depth],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        }];
        extrude(
            &circle,
            [0.0, 0.0, 1.0],
            depth,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    for d in [1e-6, 5e-6, 1e-5, 2e-5, 5e-5] {
        for side in [1.0, -1.0] {
            let (sin, cos) = det::sin_cos((r + d) / rim);
            let (x, y) = (rim * cos, rim * sin);
            let cut = boolean(
                round_tripped(&torus()),
                round_tripped(&notch(x, side * y)),
                BooleanOp::Subtract,
            )
            .unwrap_or_else(|e| panic!("d {d} side {side}: {e:?}"))
            .unwrap();
            let report = cut.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "d {d} side {side}: {}", report.text);
            assert_eq!(cut.solid_count().unwrap(), 1, "d {d} side {side}");
            assert_eq!(cut.counts().unwrap()[0], 3, "d {d} side {side}");
            let v = volume(&cut);
            assert!(
                (v - want).abs() <= 1e-8 * want,
                "d {d} side {side}: {v} vs {want}"
            );
        }
    }
}

/// SolidCraft #24635: a tilted sketch extrusion cuts the tube close to its seam.
/// In the cutter's circular cross section, each axial interval runs through the
/// radial wall from `sqrt(36 − z²)` to `sqrt(144 − z²)`, divided
/// by the y component of the cutter axis. Where the cutter starts inside the
/// wall, its start plane clips that interval. Integrating over the disk gives
/// a remaining volume of 2932.707733 mm³ throughout the tested offsets.
#[test]
#[allow(clippy::disallowed_methods)] // unit normalization of the issue's sketch frame
fn a_tilted_extrusion_cuts_the_tube_just_off_its_seam() {
    all_fixes();
    let mut failures = Vec::new();
    let x = [1.0, 0.0, 0.0];
    let stock_rim = |radius, axis| Curve::Arc {
        center: [-4.0, 0.0, 0.0],
        axis,
        reference: [0.0, 1.0, 0.0],
        radius,
        start: 0.0,
        end: TAU,
    };
    let stock = extrude(
        &[stock_rim(12.0, x), stock_rim(6.0, [-1.0, 0.0, 0.0])],
        x,
        9.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();

    let length = (0.984_808_f64 * 0.984_808 + 0.173_648_f64 * 0.173_648).sqrt();
    let (s, c) = (0.173_648 / length, 0.984_808 / length);
    let direction = [s, c, 0.0];
    for (offset, seam) in [
        (0.0, 0.0),
        (5e-6, 0.0),
        (10e-6, 0.0),
        (20e-6, 0.0),
        (30e-6, 0.0),
        (12e-6, 0.0),
        (15e-6, 0.0),
        (-12e-6, 0.0),
        (-15e-6, 0.0),
        (12e-6, 0.6131),
        (15e-6, 0.6131),
        (20e-6, 0.6131),
    ] {
        let hole = Curve::Arc {
            center: [0.910_402 - 1.939_873 * c, 5.163_145 + 1.939_873 * s, offset],
            axis: direction,
            reference: [c, -s, 0.0],
            radius: 2.5,
            start: seam,
            end: seam + TAU,
        };
        let cutter = extrude(&[hole], direction, 8.0, 0.0, DraftCorner::Curvature, true).unwrap();
        match boolean(stock.copy().unwrap(), cutter, BooleanOp::Subtract) {
            Ok(Some(result)) => {
                let record = result.to_record().unwrap().0;
                let decoded = Body::from_record(&record, true).unwrap().0;
                for (representation, body) in [("held", result), ("decoded", decoded)] {
                    let report = body.check(CheckLevel::All).unwrap();
                    let measured = volume(&body);
                    if !report.is_valid()
                        || body.solid_count().unwrap() != 1
                        || (measured - 2_932.707_732_997).abs() > 1e-6
                    {
                        failures.push(format!(
                            "{representation}, offset {offset}, seam {seam}: volume {measured}; {}",
                            report.text
                        ));
                    }
                }
            }
            outcome => failures.push(format!(
                "offset {offset}, seam {seam}: {}; {:?}",
                outcome
                    .err()
                    .map_or_else(|| "empty cut".into(), |e| format!("{e:?}")),
                session::take_failure_detail()
            )),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A bored and coned body revolved about z (bore r 5 from z 0 to -4, a cone out to r 6.5 at
/// z = -20, outer r 9), cut by a ball-ended hole of radius 4 revolved about the line
/// (x, y) = (0, -2.5): a cylinder from the bottom face up to its ball centre at
/// z = -(4 + sqrt 9.75) + d, and the half ball above it. At d = 0 the ball touches the circle
/// where the bore turns into the cone, at (0, -5, -4): the centre is 2.5 from that point in y
/// and sqrt 9.75 in z, and 2.5² + 9.75 = 4². The ball's seam (the profile's plane) passes
/// through that point, and a ball lifted by d > 0 cuts across the circle a cap of height about
/// d over a width of about 5e-5 at d = 2e-10.
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn ball_hole_cut(d: f64) -> Result<Body, String> {
    let line = |s: [f64; 3], e: [f64; 3]| Curve::Line { start: s, end: e };
    let body_profile = [
        line([0.0, 9.0, 0.0], [0.0, 5.0, 0.0]),
        line([0.0, 5.0, 0.0], [0.0, 5.0, -4.0]),
        line([0.0, 5.0, -4.0], [0.0, 6.5, -20.0]),
        line([0.0, 6.5, -20.0], [0.0, 9.0, -20.0]),
        line([0.0, 9.0, -20.0], [0.0, 9.0, 0.0]),
    ];
    let body = revolve(&body_profile, [0.0; 3], [0.0, 0.0, -1.0], TAU, true).unwrap();
    let zc = -(4.0 + 9.75f64.sqrt()) + d;
    let hole_profile = [
        Curve::Arc {
            center: [0.0, -2.5, zc],
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: 4.0,
            start: PI,
            end: 1.5 * PI,
        },
        line([0.0, -6.5, zc], [0.0, -6.5, -20.0]),
        line([0.0, -6.5, -20.0], [0.0, -2.5, -20.0]),
        line([0.0, -2.5, -20.0], [0.0, -2.5, zc + 4.0]),
    ];
    let hole = revolve(&hole_profile, [0.0, -2.5, 0.0], [0.0, 0.0, 1.0], TAU, true).unwrap();
    match boolean(body, hole, BooleanOp::Subtract) {
        Ok(Some(b)) => Ok(b),
        other => Err(format!(
            "{:?}; {:?}",
            other.err(),
            session::take_failure_detail()
        )),
    }
}

/// A ball-ended hole whose ball touches a circular edge of the body, or cuts across it by a
/// hair (1e-10 or 2e-10, where the crossing near the ball's seam is known only to far more than
/// its width), builds one valid solid at every lift d, with the volume the touch bounds.
/// Lifting the hole by d adds to the tool exactly a slab of its cylinder, radius 4 and height
/// d, so the cut's volume differs from the touch's by at most 16π|d|, and falls as d grows;
/// 1e-12 of the volume (3e-9) covers the volume integration's rounding.
#[test]
fn a_ball_ended_hole_cutting_a_hair_across_a_circular_edge_cuts_like_the_touch() {
    all_fixes();
    let mut failures = Vec::new();
    let mut volumes = Vec::new();
    for d in [-1e-9, 0.0, 1e-10, 2e-10, 1e-9] {
        match ball_hole_cut(d) {
            Ok(b) => {
                let report = b.check(CheckLevel::All).unwrap();
                if !report.is_valid() || b.solid_count().unwrap() != 1 {
                    failures.push(format!("d {d}: {}", report.text));
                }
                volumes.push((d, volume(&b)));
            }
            Err(e) => failures.push(format!("d {d}: {e}")),
        }
    }
    if let Some(&(_, touch)) = volumes.iter().find(|(d, _)| *d == 0.0) {
        let rounding = 1e-12 * touch;
        for &(d, v) in &volumes {
            if (v - touch).abs() > 16.0 * PI * d.abs() + rounding {
                failures.push(format!("d {d}: volume {v} against the touch's {touch}"));
            }
        }
        for pair in volumes.windows(2) {
            if let [(d0, v0), (d1, v1)] = pair {
                if *v1 > *v0 + rounding {
                    failures.push(format!("volume {v1} at d {d1} above {v0} at d {d0}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #19680, as the hole command drills it (`a_hole_a_hair_inside_a_spline_extrusions_edge_is_cut`
/// in SolidCraft's hole tests): the same outline and hole, the hole's wall `w` = 4e-5 down to 0
/// inside the outline's seam point (2, 0), its tool running on 0.1 above the top face. At
/// w = 1e-5 its wall meets the spline wall in a line L1 7.8e-5 from the seam, and the whole
/// seam line lies within the band of both tolerances (2e-5) of the hole's wall: the strip of
/// spline wall between L1 and the seam lies within that band of the hole's wall, the two
/// walls proved to cross at about 7° along L1 by their normal cones (the extrusion's from its
/// generator's tangent cones). The seam and L1 bound that proved strip, so the seam stands
/// for L1 within the strip's width (docs/booleans.md, "Seams and poles").
///
/// Closed form as in
/// `a_hole_whose_wall_passes_a_hair_from_an_extruded_splines_seam_leaves_one_valid_body`
/// (Green's theorem over the outline's cubic pieces and the lens): V = 2 A - (π r² - lens),
/// the hole 1 mm deep (the tool's run-on above the top takes nothing), within the wall
/// left between L1 and the seam (w times L1's distance from the seam over the 1 mm height)
/// and the integration's own 1e-9.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn a_hole_run_on_above_the_top_a_hair_inside_an_extruded_splines_seam_is_cut() {
    all_fixes();
    let (pieces, outline) = issue_19680_outline();
    let area = bezier_loop_area(&pieces);
    let r = 0.145;
    let mut last = f64::NEG_INFINITY;
    for w in [4e-5, 3e-5, 2e-5, 1e-5, 0.0] {
        let c = [2.0 - w - r, 0.0];
        let last_piece = pieces.last().unwrap();
        let roots = bezier_circle_crossings(last_piece, c, r);
        assert_eq!(roots.len(), 2, "{w}: {roots:?}");
        let (t1, t2) = (roots[0], roots[1]);
        let angle = |t: f64| {
            let (p, _) = bezier_at(last_piece, t);
            det::atan2(p[1] - c[1], p[0] - c[0])
        };
        let (phi1, phi2) = (angle(t1), angle(t2));
        let along_curve = bezier_green(last_piece, t1, t2);
        let along_arc = 0.5
            * (r * r * (phi1 - phi2)
                + r * (c[0] * (det::sin(phi1) - det::sin(phi2))
                    - c[1] * (det::cos(phi1) - det::cos(phi2))));
        let lens = (along_curve + along_arc).abs();
        let want = 2.0 * area - (PI * r * r - lens);
        let part = extrude(
            std::slice::from_ref(&outline),
            [0.0, 0.0, 1.0],
            2.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        // the hole command's tool: its circle (seam at 0.613 rad) extruded from the hole's
        // depth to 0.1 above the top
        let (s, co) = det::sin_cos(0.613);
        let circle = Curve::Arc {
            center: [c[0], 0.0, 1.0],
            axis: [0.0, 0.0, 1.0],
            reference: [co, s, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        };
        let hole = extrude(
            &[circle],
            [0.0, 0.0, 1.0],
            1.1,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        // as the design keeps them: each body read back from its record (the spline wall a
        // B-spline net, linear along the extrusion)
        let stored = |b: Body| {
            Body::from_record(&b.to_record().unwrap().0, true)
                .unwrap()
                .0
        };
        let (part, hole) = (stored(part), stored(hole));
        let cut = boolean(part, hole, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{w}: {e}"))
            .unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{w}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1, "{w}");
        let (l1, _) = bezier_at(last_piece, t2);
        let wall = w * det::hypot(2.0 - l1[0], l1[1]) + 1e-9;
        let v = cut.volume(1e-11).unwrap();
        assert!(
            (v - want).abs() <= wall,
            "{w}: volume {v}, closed form {want}, wall {wall}"
        );
        // moved out, more of the bore lies past the outline: the body keeps more
        assert!(v > last || last.is_infinite(), "{w}: {v} after {last}");
        last = v;
    }
}

/// Booleans of a part 0.0015 across whose faces are a hundredth of it apart
/// (tangency-labs/solidcore#3528, brep-bench tangent/small-*): the operands are read at the
/// zone tolerance of their size (1e-7), so the 1.5e-5 slab is kept. Closed forms: the cube
/// s = 0.0015 and its copy raised h = s / 100 leave the slab s^2 h, area 2 s^2 + 4 s h, cut;
/// s^2 (s - h) and 2 s^2 + 4 s (s - h) in common; s^2 (s + h) and 2 s^2 + 4 s (s + h) united.
/// The cylinder r = s / 2 raised h has the common pi r^2 (s - h), area 2 pi r^2 + 2 pi r (s - h).
#[test]
fn a_part_a_thousandth_across_keeps_features_a_hundredth_of_it_apart() {
    let s = 0.0015;
    let h = s / 100.0;
    let cube = || make_box([0.0; 3], [s; 3]).unwrap();
    let raised = || make_box([0.0, 0.0, h], [s; 3]).unwrap();
    let rel = |got: f64, want: f64| (got - want).abs() <= 1e-9 * want;
    let mut failures = Vec::new();
    let mut expect = |what: &str, b: Option<Body>, v: f64, a: f64| match b {
        Some(b) => {
            let (gv, ga) = (b.volume(1e-10).unwrap(), b.area(1e-10).unwrap());
            if !rel(gv, v) || !rel(ga, a) {
                failures.push(format!("{what}: V {gv:e} A {ga:e}, want {v:e} {a:e}"));
            }
            if !b.check(CheckLevel::All).unwrap().is_valid() {
                failures.push(format!("{what}: not valid"));
            }
        }
        None => failures.push(format!("{what}: empty, want V {v:e}")),
    };
    expect(
        "cut",
        boolean(cube(), raised(), BooleanOp::Subtract).unwrap(),
        s * s * h,
        2.0 * s * s + 4.0 * s * h,
    );
    expect(
        "common",
        boolean(cube(), raised(), BooleanOp::Intersect).unwrap(),
        s * s * (s - h),
        2.0 * s * s + 4.0 * s * (s - h),
    );
    expect(
        "union",
        boolean(cube(), raised(), BooleanOp::Union).unwrap(),
        s * s * (s + h),
        2.0 * s * s + 4.0 * s * (s + h),
    );
    let r = s / 2.0;
    let cylinder = |z: f64| solidcore_ops::make_cylinder([0.0, 0.0, z], r, s).unwrap();
    expect(
        "cylinder common",
        boolean(cylinder(0.0), cylinder(h), BooleanOp::Intersect).unwrap(),
        PI * r * r * (s - h),
        2.0 * PI * r * r + 2.0 * PI * r * (s - h),
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The same cut a thousand times larger is of normal size: its operands keep the default
/// tolerance (the size rule of #3528 leaves parts 0.5 across and larger as they were).
#[test]
fn the_size_rule_leaves_a_part_of_normal_size_at_the_default_tolerance() {
    let s = 1.5;
    let h = s / 100.0;
    let b = boolean(
        make_box([0.0; 3], [s; 3]).unwrap(),
        make_box([0.0, 0.0, h], [s; 3]).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let (record, _) = b.to_record().unwrap();
    assert_eq!(record.tolerance, 2e-5);
    assert!(((b.volume(1e-10).unwrap()) - s * s * h).abs() <= 1e-12);
}

/// #24636: a concave-neck rod and its coaxial washer share the bore and a cap.
/// The washer touches the rod only at z=-2.5, so volumes add. Green's theorem
/// gives the outline area: each line contributes cross(a,b)/2; each circular
/// arc contributes (cross(center,b-a) + radius²*sweep)/2.
#[test]
#[allow(clippy::disallowed_methods)] // analytic construction and area in a test
fn a_turned_concave_neck_rod_joins_its_bored_ring() {
    all_fixes();
    let v = |x, y| Vec2 { x, y };
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    let mut counts = Vec::new();
    for degrees in [5.0_f64, 30.0] {
        let t = (degrees - 5.0).to_radians();
        let at = |x: f64, y: f64| {
            v(
                (35.0 + (x - 35.0) * det::cos(t) - y * det::sin(t))
                    .mul_add(1e6, 0.0)
                    .round()
                    / 1e6,
                ((x - 35.0) * det::sin(t) + y * det::cos(t))
                    .mul_add(1e6, 0.0)
                    .round()
                    / 1e6,
            )
        };
        let a = at(30.954185, -4.430732);
        let b = at(30.246262, 3.660871);
        let c = at(26.015459, 1.344574);
        let d = at(-0.051804, -0.936016);
        let e = at(0.318175, -5.164886);
        let f = at(26.385437, -2.884296);
        // The arc through a, m and b, from the kernel's three-point circle.
        let arc = |a: Vec2, m: Vec2, b: Vec2| {
            let p = |q: Vec2| solidcore::geom::vector3d::Vec3::new(q.x, q.y, 0.0);
            let circle =
                solidcore::geom::geom_utility::p1::circle_from_3_points(p(a), p(m), p(b), 2, false)
                    .unwrap();
            let (x, y) = (circle.x_axis, circle.y_axis);
            let turn = if x.x * y.y - x.y * y.x > 0.0 {
                1.0
            } else {
                -1.0
            };
            let center = v(circle.center.x, circle.center.y);
            let radius = circle.radius;
            let start = det::atan2(x.y, x.x);
            let sweep = turn * (circle.domain.max() - circle.domain.min()).to_radians();
            let area = (cross(center, v(b.x - a.x, b.y - a.y)) + radius * radius * sweep) / 2.0;
            (
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                },
                area,
            )
        };
        let (ab, sab) = arc(a, at(40.977168, 0.522934), b);
        let (bc, sbc) = arc(b, at(28.373866, 2.058865), c);
        let (fa, sfa) = arc(f, at(28.83205, -3.178202), a);
        // The neck arcs' centers, where their faces' axes must be.
        let necks: Vec<Vec2> = [&bc, &fa]
            .iter()
            .filter_map(|seg| match seg {
                Seg2::Arc { center, .. } => Some(*center),
                _ => None,
            })
            .collect();
        let area = sab + sbc + sfa + (cross(c, d) + cross(d, e) + cross(e, f)) / 2.0;
        let center = v(35.0, 0.0);
        let rod = Region2 {
            outer: Loop2 {
                segs: vec![
                    ab,
                    bc,
                    Seg2::Line { a: c, b: d },
                    Seg2::Line { a: d, b: e },
                    Seg2::Line { a: e, b: f },
                    fa,
                ],
            },
            holes: vec![Loop2::circle(center, 4.0)],
        };
        let ring = Region2 {
            outer: Loop2::circle(center, 6.0),
            holes: vec![Loop2::circle(center, 4.0)],
        };
        let rod = extrude_planar_regions(&Plane::XY, &[rod], -2.5, 2.5).unwrap();
        let ring = extrude_planar_regions(&Plane::XY, &[ring], -3.175, -2.5).unwrap();
        let joined = boolean(round_tripped(&rod), round_tripped(&ring), BooleanOp::Union)
            .unwrap_or_else(|e| panic!("{degrees} degrees: {e:?}"))
            .unwrap();
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{degrees} degrees: {}", report.text);
        assert!(joined.is_manifold_solid().unwrap());
        assert_eq!(joined.solid_count().unwrap(), 1);
        let want = 5.0 * (area - 16.0 * PI) + 0.675 * 20.0 * PI;
        let got = volume(&joined);
        assert!(
            (got - want).abs() < 1e-7 * want,
            "{degrees} degrees: {got} vs {want}"
        );
        // Every vertex lies on the rod's top or bottom plane or the ring's bottom plane, and
        // outside the shared 4 mm bore.
        let (_, brep) = common::kernel_copy(&joined);
        for id in brep.vertices().ids() {
            let p = brep.vertex(id).unwrap().point;
            let plane = [2.5, -2.5, -3.175]
                .iter()
                .map(|z| (p.z - z).abs())
                .fold(f64::INFINITY, f64::min);
            assert!(
                plane < 1e-9,
                "{degrees} degrees: vertex {p:?} is off the planes"
            );
            let from_axis = det::hypot(p.x - 35.0, p.y);
            assert!(
                from_axis > 4.0 - 1e-9,
                "{degrees} degrees: vertex {p:?} is inside the bore"
            );
        }
        // Faces (13): planes for the rod's top and bottom, the ring's bottom and the three
        // straight sides; cylinders for the two R6 neck arcs, the R6 end round above the ring,
        // the ring's outside in two halves (split at x = 29 and x = 41), and the 4 mm bore,
        // through rod and ring, in two halves (split at x = 31 and x = 39). Nothing of the
        // ring's top is left: the ring is the end round's own circle, under the rod.
        // Loops (15): one per face, plus the bore's hole in the rod's top and the ring's bottom.
        // Vertices (20): the outline's six corners at z = 2.5 and at z = -2.5, the bore's two
        // split points at z = 2.5 and z = -3.175, and the ring's two split points at z = -2.5 and
        // z = -3.175. Edges (31): eight at the top (six outline, two bore halves); nine at
        // z = -2.5 (three lines, two neck arcs, the end round's arc split at x = 41, the ring's
        // circle under the neck split at x = 29); four at the bottom (two halves each of the
        // ring's outside and the bore); and ten upright (six at the corners, two bore seams, two
        // ring seams). One shell with one through hole (genus 1), so Euler-Poincare gives
        // V - E + F - (L - F) = 2 (shells - genus) = 0.
        let record = joined.to_record().unwrap().0;
        let loops: usize = record.faces.iter().map(|f| f.loops.len()).sum();
        let [faces, edges, vertices] = joined.counts().unwrap();
        assert_eq!(faces, 13, "{degrees} degrees: faces");
        assert_eq!(loops, 15, "{degrees} degrees: loops");
        assert_eq!(
            vertices + 2 * faces,
            edges + loops,
            "{degrees} degrees: V - E + 2F - L must be 0"
        );
        assert_eq!(
            [edges, vertices],
            [31, 20],
            "{degrees} degrees: edges and vertices"
        );
        // Where the curved faces are: every cylinder is upright; the bore's two halves (r = 4),
        // the end round and the ring's two halves (r = 6) are on the bore's axis; the two R6
        // neck arcs touch the end round from outside, so their axes are 12 mm from it (the
        // points are kept to 1e-6 mm, so the arcs are within 1e-5 of that).
        let mut cylinders = Vec::new();
        let mut planes = 0;
        for face in &record.faces {
            match &face.surface {
                Surface::Cylinder { frame, radius } => {
                    let [x, y] = [frame.x_axis, frame.y_axis];
                    let axis_z = x[0] * y[1] - x[1] * y[0];
                    assert!(
                        (axis_z.abs() - 1.0).abs() < 1e-9,
                        "{degrees} degrees: a cylinder is not vertical"
                    );
                    let from_bore = det::hypot(frame.origin[0] - 35.0, frame.origin[1]);
                    if from_bore > 1.0 {
                        let on_a_neck = necks.iter().any(|n| {
                            det::hypot(frame.origin[0] - n.x, frame.origin[1] - n.y) < 1e-4
                        });
                        assert!(
                            on_a_neck,
                            "{degrees} degrees: a cylinder's axis at {:?} is on neither neck arc's center",
                            frame.origin
                        );
                    }
                    cylinders.push([
                        (radius * 1e4).round() / 1e4,
                        (from_bore * 1e4).round() / 1e4,
                    ]);
                }
                Surface::Plane { .. } | Surface::PlaneThrough { .. } => planes += 1,
                other => panic!("{degrees} degrees: unexpected surface {other:?}"),
            }
        }
        cylinders.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(
            cylinders,
            [
                [4.0, 0.0],
                [4.0, 0.0],
                [6.0, 0.0],
                [6.0, 0.0],
                [6.0, 0.0],
                [6.0, 12.0],
                [6.0, 12.0],
            ],
            "{degrees} degrees: cylinders as [radius, distance of the axis from the bore's]"
        );
        assert_eq!(planes, 6, "{degrees} degrees: planes");
        counts.push([faces, edges, vertices]);
    }
    // Turning the outline about the bore's axis changes no face, edge or vertex.
    assert_eq!(
        counts[0], counts[1],
        "faces, edges and vertices at 5 and 30 degrees"
    );
}

/// The arc of a sketch through `p`, `m` and `q` (in that order) in the plane through `o`
/// with axes `ex`, `ey`: the circle through the three points, counter-clockwise about
/// `ex × ey` when the turn p, m, q is, else about its opposite.
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn arc3(o: [f64; 3], ex: [f64; 3], ey: [f64; 3], p: [f64; 2], m: [f64; 2], q: [f64; 2]) -> Curve {
    let ([ax, ay], [bx, by], [cx, cy]) = (p, m, q);
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    let (a2, b2, c2) = (ax * ax + ay * ay, bx * bx + by * by, cx * cx + cy * cy);
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    let n = [
        ex[1] * ey[2] - ex[2] * ey[1],
        ex[2] * ey[0] - ex[0] * ey[2],
        ex[0] * ey[1] - ex[1] * ey[0],
    ];
    // counter-clockwise in the sketch when d > 0: about n; else about -n, angles negated
    let s = d.signum();
    let angle = |x: f64, y: f64| s * det::atan2(y - uy, x - ux);
    let start = angle(ax, ay);
    let mut end = angle(cx, cy);
    while end <= start {
        end += TAU;
    }
    Curve::Arc {
        center: std::array::from_fn(|i| o[i] + ux * ex[i] + uy * ey[i]),
        axis: n.map(|c| s * c),
        reference: ex,
        radius: det::hypot(ax - ux, ay - uy),
        start,
        end,
    }
}

/// The corner `q` between the sides from `p` and to `r` of a sketch, rounded with radius
/// `rad`: the round's centre and its tangent points on the sides from `p` and to `r`.
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn round_corner(p: [f64; 2], q: [f64; 2], r: [f64; 2], rad: f64) -> [[f64; 2]; 3] {
    let unit = |a: [f64; 2]| {
        let l = det::hypot(a[0] - q[0], a[1] - q[1]);
        [(a[0] - q[0]) / l, (a[1] - q[1]) / l]
    };
    let (u, v) = (unit(p), unit(r));
    let half = 0.5 * det::acos(u[0] * v[0] + u[1] * v[1]);
    let t = rad / det::tan(half);
    let b = [u[0] + v[0], u[1] + v[1]];
    let lb = det::hypot(b[0], b[1]);
    let dc = rad / det::sin(half);
    [
        [q[0] + b[0] / lb * dc, q[1] + b[1] / lb * dc],
        [q[0] + u[0] * t, q[1] + u[1] * t],
        [q[0] + v[0] * t, q[1] + v[1] * t],
    ]
}

/// The paddle of #25966: the side profile (y, z) (0, 0), (0, 6.58), (1.6, 6.58), (3.2, 2)
/// with its three upper corners rounded 0.4, 0.4 and 0.6, extruded from x = -2.23 to 2.23.
/// The loop runs counter-clockwise about +x, so each round is an arc in its own sense.
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn crowned_paddle_blank() -> Body {
    let (top, pw) = (6.58, 2.23);
    let corners = [[0.0, 0.0], [3.2, 2.0], [1.6, top], [0.0, top]];
    let (o, ex, ey) = ([-pw, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let at = |p: [f64; 2]| [-pw, p[0], p[1]];
    let mut profile = Vec::new();
    let mut from = corners[0];
    for (i, rad) in [(1, 0.6), (2, 0.4), (3, 0.4)] {
        let [c, a, b] = round_corner(corners[i - 1], corners[i], corners[(i + 1) % 4], rad);
        profile.push(Curve::Line {
            start: at(from),
            end: at(a),
        });
        // the round's middle, on its bisector
        let (mx, my) = (corners[i][0] - c[0], corners[i][1] - c[1]);
        let l = det::hypot(mx, my);
        let mid = [c[0] + mx / l * rad, c[1] + my / l * rad];
        profile.push(arc3(o, ex, ey, a, mid, b));
        from = b;
    }
    profile.push(Curve::Line {
        start: at(from),
        end: at(corners[0]),
    });
    extrude(
        &profile,
        [1.0, 0.0, 0.0],
        2.0 * pw,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// The crown of #25966: a front profile (x, z) in the plane y = -0.5, a little wider than the
/// paddle up to z = 4.69, then a chain of six 3-point arcs, symmetric about x = 0, starting
/// on the paddle's sides x = ±2.23 and peaking at (0, 6.58 + `lift`); extruded 5 along +y,
/// past the whole paddle.
fn crown(lift: f64) -> Body {
    let (top, pw, w) = (6.58, 2.23, 2.24);
    let (o, ex, ey) = ([0.0, -0.5, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let at = |p: [f64; 2]| [p[0], -0.5, p[1]];
    let half = [
        [pw, 4.69],
        [1.81, 5.52],
        [1.8, 5.88],
        [1.39, 6.24],
        [0.78, 6.48],
    ];
    let mir = |p: [f64; 2]| [-p[0], p[1]];
    let pk = [0.0, top + lift];
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: at(a),
        end: at(b),
    };
    let profile = vec![
        line([-w, -1.0], [w, -1.0]),
        line([w, -1.0], [w, 4.69]),
        line([w, 4.69], half[0]),
        arc3(o, ex, ey, half[0], half[1], half[2]),
        arc3(o, ex, ey, half[2], half[3], half[4]),
        arc3(o, ex, ey, half[4], pk, mir(half[4])),
        arc3(o, ex, ey, mir(half[4]), mir(half[3]), mir(half[2])),
        arc3(o, ex, ey, mir(half[2]), mir(half[1]), mir(half[0])),
        line(mir(half[0]), [-w, 4.69]),
        line([-w, 4.69], [-w, -1.0]),
    ];
    extrude(
        &profile,
        [0.0, 1.0, 0.0],
        5.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// A paddle crowned by intersecting it with a chain of 3-point arcs whose peak lies exactly on
/// its flat top (#25966). The peak arc's cylinder (axis y) touches the top plane along x = 0,
/// and touches each of the two top rounds (cylinders along x, tangent to the top plane at
/// their seams with it) at one point on that seam, where their intersection curves cross as
/// an X. The intersect was refused (`SmBSplineCurve` tests 13 and 14, a curve cusp); lifted
/// 2 µm it passed. The common is one valid solid of V = ∫ w(z) · 2 min(2.23, c(z)) dz, w the
/// paddle profile's width and c the crown's half width at height z, both closed form, by
/// tanh-sinh quadrature over the pieces between their kinks (steps 1/32 and 1/64 agree to
/// 1e-13): 59.311912123921 touching and 59.313981075716 lifted 2 µm.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_crown_whose_peak_touches_a_paddles_flat_top_intersects_it() {
    all_fixes();
    let (top, pw) = (6.58_f64, 2.23_f64);
    let half = [
        [pw, 4.69],
        [1.81, 5.52],
        [1.8, 5.88],
        [1.39, 6.24],
        [0.78, 6.48],
    ];
    let expected = |lift: f64| {
        // the circle (centre, radius) through three points of the sketch
        let circle = |[ax, ay]: [f64; 2], [bx, by]: [f64; 2], [cx, cy]: [f64; 2]| {
            let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
            let (a2, b2, c2) = (ax * ax + ay * ay, bx * bx + by * by, cx * cx + cy * cy);
            let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
            let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
            (ux, uy, det::hypot(ax - ux, ay - uy))
        };
        let arcs = [
            circle(half[0], half[1], half[2]),
            circle(half[2], half[3], half[4]),
            circle(half[4], [0.0, top + lift], [-half[4][0], half[4][1]]),
        ];
        // the crown's half width at z: each arc's point of that height nearer the sketch's
        // previous point (the arcs are graphs over z between their ends)
        let crown_x = |z: f64| -> f64 {
            if z <= half[0][1] {
                return pw;
            }
            let ends = [half[0][1], half[2][1], half[4][1], top + lift];
            for (i, &(cx, cz, r)) in arcs.iter().enumerate() {
                if z <= ends[i + 1] {
                    let s = (r * r - (z - cz) * (z - cz)).max(0.0).sqrt();
                    let near = half[2 * i][0];
                    let (a, b) = (cx + s, cx - s);
                    return if (a - near).abs() < (b - near).abs() {
                        a
                    } else {
                        b
                    };
                }
            }
            0.0
        };
        let [f1, f2, f3] = [
            round_corner([0.0, 0.0], [0.0, top], [1.6, top], 0.4),
            round_corner([0.0, top], [1.6, top], [3.2, 2.0], 0.4),
            round_corner([1.6, top], [3.2, 2.0], [0.0, 0.0], 0.6),
        ];
        let arc_y = |c: [f64; 2], r: f64, z: f64, sign: f64| {
            c[0] + sign * (r * r - (z - c[1]) * (z - c[1])).max(0.0).sqrt()
        };
        let left = |z: f64| {
            if z <= f1[0][1] {
                0.0
            } else {
                arc_y(f1[0], 0.4, z, -1.0)
            }
        };
        let right = |z: f64| {
            if z >= f2[2][1] {
                arc_y(f2[0], 0.4, z, 1.0)
            } else if z >= f3[1][1] {
                1.6 + 1.6 * (top - z) / (top - 2.0)
            } else if z >= f3[2][1] {
                arc_y(f3[0], 0.6, z, 1.0)
            } else {
                1.6 * z
            }
        };
        let f = |z: f64| (right(z) - left(z)) * 2.0 * crown_x(z).min(pw);
        let mut breaks = vec![
            0.0, f3[2][1], f3[1][1], f2[2][1], f1[0][1], half[0][1], half[2][1], half[4][1], top,
        ];
        breaks.sort_by(f64::total_cmp);
        let v = |h: f64| -> f64 { breaks.windows(2).map(|w| tanh_sinh(f, w[0], w[1], h)).sum() };
        let (coarse, fine) = (v(1.0 / 32.0), v(1.0 / 64.0));
        assert!((coarse - fine).abs() <= 1e-13 * fine, "{coarse} {fine}");
        fine
    };
    let mut failures = Vec::new();
    for lift in [0.0, 0.002] {
        let want = expected(lift);
        match boolean(crowned_paddle_blank(), crown(lift), BooleanOp::Intersect) {
            Ok(Some(c)) => {
                let report = c.check(CheckLevel::All).unwrap();
                if !report.is_valid() {
                    failures.push(format!("lift {lift}: not valid: {}", report.text));
                }
                if c.solid_count().unwrap() != 1 {
                    failures.push(format!("lift {lift}: {} solids", c.solid_count().unwrap()));
                }
                let v = c.volume(1e-10).unwrap();
                if (v - want).abs() > 1e-9 * want {
                    failures.push(format!("lift {lift}: V {v}, closed form {want}"));
                }
            }
            other => failures.push(format!("lift {lift}: {other:?}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A cylinder (radius 7.5 about the line x = 27.5, y = 2.5, from z = 15 to 40) and a torus
/// (radii 7.5 and 2.5 about the line x = 27.5, y = 0, at z = 25) whose tube's circle starts
/// at its outer point, so the seam of the torus's face is its outer equator (#30928). The
/// cylinder touches the torus from inside at both equators, at (27.5, 10, 25) and
/// (27.5, -5, 25), where the intersection crosses itself as an X: each branch leaves at
/// atan √((1/7.5 - 1/10) / (1/2.5)) = 16.1° to the equator. The trace passed the outer
/// point as one smooth curve, 2.9° off the equator there and past the side of the torus's
/// domain. The piece leaving the point was not turned onto its branch (its control point
/// would have moved by 6.0e-6, past the tolerance 5e-6, though its curve by 2.7e-6 only),
/// so the split there was put back; the boolean took the arc leaving there for one on the
/// other side of the seam and left it out, and join, cut and intersect failed (a loop left
/// open, a radial sector search). With the tube starting at its top they passed. Turned,
/// the piece arriving there had a near kink in its curve on the torus, whose last span was
/// not the 3D curve's, and the results failed the model check.
///
/// Each slice z of the common is the annulus of the torus (radii 7.5 ∓ w,
/// w = √(2.5² - (z - 25)²)) inside the cylinder's disc, the difference of two lenses of
/// circles 2.5 apart; its volume is their integral over z, by Simpson's rule in
/// z = 25 + 2.5 sin θ over each half of θ ∈ [-π/2, π/2], where the lenses are smooth (the
/// circles touch at θ = 0). The torus is 2π² · 7.5 · 2.5², the cylinder π · 7.5² · 25; the
/// union and the torus less the cylinder follow. The trimming curves lie within twice the
/// trace's tolerance 5e-6 of the intersection, so each volume is within the torus's area,
/// 4π² · 7.5 · 2.5, times 1e-5 of its closed form.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and closed form, not ops computing geometry
fn a_cylinder_touching_both_equators_of_a_torus_seamed_at_one_meets_it() {
    all_fixes();
    let (big, small, radius, gap) = (7.5_f64, 2.5_f64, 7.5_f64, 2.5_f64);
    // the area of the lens of two circles of radii a and b, d apart
    let lens = |a: f64, b: f64, d: f64| -> f64 {
        if d >= a + b {
            return 0.0;
        }
        if d <= (a - b).abs() {
            return PI * a.min(b) * a.min(b);
        }
        let ca = ((d * d + a * a - b * b) / (2.0 * d * a)).clamp(-1.0, 1.0);
        let cb = ((d * d + b * b - a * a) / (2.0 * d * b)).clamp(-1.0, 1.0);
        let k = ((-d + a + b) * (d + a - b) * (d - a + b) * (d + a + b)).max(0.0);
        a * a * det::acos(ca) + b * b * det::acos(cb) - 0.5 * k.sqrt()
    };
    // the slice's area times dz/dθ at z = 25 + 2.5 sin θ (w = 2.5 cos θ)
    let slice = |t: f64| {
        let w = small * t.cos();
        (lens(big + w, radius, gap) - lens(big - w, radius, gap)) * small * t.cos()
    };
    let simpson = |a: f64, b: f64, n: usize| {
        let h = (b - a) / n as f64;
        let inner: f64 = (1..n)
            .map(|i| slice(a + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 })
            .sum();
        h / 3.0 * (slice(a) + inner + slice(b))
    };
    let common = simpson(-0.5 * PI, 0.0, 20_000) + simpson(0.0, 0.5 * PI, 20_000);
    let torus_volume = 2.0 * PI * PI * big * small * small;
    let cylinder_volume = PI * radius * radius * 25.0;
    let slack = 4.0 * PI * PI * big * small * 1e-5;
    let cylinder = || {
        let circle = [Curve::Arc {
            center: [27.5, gap, 15.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.6131,
            end: 0.6131 + TAU,
        }];
        extrude(
            &circle,
            [0.0, 0.0, 1.0],
            25.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let torus = || {
        let tube = [Curve::Arc {
            center: [27.5 + big, 0.0, 25.0],
            axis: [0.0, 1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: small,
            start: 0.0,
            end: TAU,
        }];
        revolve(&tube, [27.5, 0.0, 25.0], [0.0, 0.0, 1.0], TAU, true).unwrap()
    };
    for (op, want) in [
        (BooleanOp::Union, torus_volume + cylinder_volume - common),
        (BooleanOp::Subtract, torus_volume - common),
        (BooleanOp::Intersect, common),
    ] {
        let r = boolean(torus(), cylinder(), op).unwrap().unwrap();
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{op:?}: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 1, "{op:?}");
        let v = r.volume(1e-11).unwrap();
        assert!(
            (v - want).abs() <= slack,
            "{op:?}: volume {v}, closed form {want}"
        );
    }
}

/// #24628: a ring joined on a disc of its outside radius, overlapping the disc's top by a
/// hair, is one body. The two seams lie along each other over the overlap; at 0.001 to
/// 0.01 the ends of that shared piece of seam became one proto vertex, the rim circles were
/// taken for the piece, and the join was refused ("another entity is already related").
/// The union's volume is the disc's and the ring's less the overlap: π r² h + π (r² - ri²)
/// (h' - overlap). Its faces are the base, one outside wall, the ring's top, the bore's wall
/// and its floor (5); its edges the four circles and the two walls' seams (6); a vertex on
/// each circle (4).
#[test]
fn a_ring_joined_on_a_disc_overlapping_it_by_a_hair_is_one_body() {
    all_fixes();
    let circle = |r: f64, up: bool| Curve::Arc {
        center: [0.0; 3],
        axis: if up {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 0.0, -1.0]
        },
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: if up { 0.0 } else { -TAU },
        end: if up { TAU } else { 0.0 },
    };
    let mut failures = Vec::new();
    // (the issue's Ø20 disc 8 thick with a Ø20/Ø14 ring 9 tall, and its Ø152/Ø114 pair)
    for (r, ri, h, rh) in [(10.0, 7.0, 8.0, 9.0), (76.0, 57.0, 8.0, 9.0)] {
        for overlap in [0.0, 1e-4, 1e-3, 5e-3, 1e-2, 2e-2, 0.1, 1.0] {
            let disc = extrude(
                &[circle(r, true)],
                [0.0, 0.0, 1.0],
                h,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            let ring = extrude(
                &[circle(r, true), circle(ri, false)],
                [0.0, 0.0, 1.0],
                rh,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            ring.transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, h - overlap, 1.0],
            ])
            .unwrap();
            let want = PI * r * r * h + PI * (r * r - ri * ri) * (rh - overlap);
            match boolean(disc, ring, BooleanOp::Union) {
                Ok(Some(u)) => {
                    let report = u.check(CheckLevel::All).unwrap();
                    if !report.is_valid() {
                        failures.push(format!(
                            "r {r} overlap {overlap}: not valid: {}",
                            report.text
                        ));
                    }
                    if u.solid_count().unwrap() != 1 {
                        failures.push(format!(
                            "r {r} overlap {overlap}: {} solids",
                            u.solid_count().unwrap()
                        ));
                    }
                    let b = u.to_record().unwrap().0;
                    let counts = [b.faces.len(), b.edges.len(), b.vertices.len()];
                    if counts != [5, 6, 4] {
                        failures.push(format!(
                            "r {r} overlap {overlap}: faces, edges, vertices {counts:?}"
                        ));
                    }
                    let v = volume(&u);
                    if (v - want).abs() > 1e-6 * want {
                        failures.push(format!(
                            "r {r} overlap {overlap}: V {v}, closed form {want}"
                        ));
                    }
                }
                other => failures.push(format!("r {r} overlap {overlap}: {other:?}")),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A cone of revolution (base radius 100, top radius 50, height 100) cut flat at `y = 50`:
/// the flat touches the top rim at one point and meets the cone along a hyperbola, a spline
/// edge.
fn cone_cut_flat_through_its_rim() -> Body {
    let l = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let profile = [
        l([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]),
        l([100.0, 0.0, 0.0], [50.0, 0.0, 100.0]),
        l([50.0, 0.0, 100.0], [0.0, 0.0, 100.0]),
        l([0.0, 0.0, 100.0], [0.0, 0.0, 0.0]),
    ];
    let cone = revolve(&profile, [0.0; 3], [0.0, 0.0, -1.0], TAU, true).unwrap();
    let block = [
        l([-150.0, 50.0, -10.0], [150.0, 50.0, -10.0]),
        l([150.0, 50.0, -10.0], [150.0, 250.0, -10.0]),
        l([150.0, 250.0, -10.0], [-150.0, 250.0, -10.0]),
        l([-150.0, 250.0, -10.0], [-150.0, 50.0, -10.0]),
    ];
    let block = extrude(
        &block,
        [0.0, 0.0, 1.0],
        120.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    boolean(cone, block, BooleanOp::Subtract).unwrap().unwrap()
}

/// Exact rim contact must keep the plane/cone section analytic, not fit it.
#[test]
#[allow(clippy::disallowed_methods)] // the closed-form reference point
fn plane_touching_a_cone_rim_keeps_its_exact_hyperbola() {
    use solidcore::query::api_queries::edge_closest_point;
    use solidcore::Vec3;

    all_fixes();
    let cone = make_cone([0.0; 3], 100.0, 50.0, 100.0).unwrap();
    let tool = make_box([-150.0, 50.0, -10.0], [300.0, 200.0, 120.0]).unwrap();
    let body = boolean(cone, tool, BooleanOp::Subtract).unwrap().unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());

    // At z = 50 the cone radius is 75; on y = 50 the positive branch
    // is at x = sqrt(75^2 - 50^2). Do not require an exact pick to measure it.
    let (k, brep) = common::kernel_copy(&body);
    let q = Vec3::new(3125.0_f64.sqrt(), 50.0, 50.0);
    let mut distance = f64::INFINITY;
    for &edge in brep.edge_list() {
        let nearest = edge_closest_point(&k, &brep, edge, q).unwrap();
        distance = distance.min(nearest.closest.distance);
    }
    assert!(
        distance <= 1e-12,
        "exact plane/cone midpoint miss: {distance:e} mm"
    );
}

/// The material outside a round of radius `r` in the corner between the planes `y = 50` and
/// `z = 100`, as a bar along x: its cylinder is tangent to both planes.
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn corner_round_bar(r: f64) -> Body {
    let half = 7500.0_f64.sqrt() + r;
    let section = [
        Curve::Line {
            start: [-half, 50.0, 100.0],
            end: [-half, 50.0, 100.0 - r],
        },
        Curve::Arc {
            center: [-half, 50.0 - r, 100.0 - r],
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, 1.0, 0.0],
            radius: r,
            start: 0.0,
            end: PI / 2.0,
        },
        Curve::Line {
            start: [-half, 50.0 - r, 100.0],
            end: [-half, 50.0, 100.0],
        },
    ];
    extrude(
        &section,
        [1.0, 0.0, 0.0],
        2.0 * half,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// solidcraft#26813: the bar's cylinder is tangent to the body's flat along a line that
/// crosses the flat's hyperbola outline, so the curve the cylinder cuts in the cone arrives
/// at that crossing tangent to the hyperbola and ends there. The intersector put the touch
/// 3.9e-5 before the curve's end at radius 4 and 2.6e-4 before it at 3.75, the hyperbola
/// was split at both points, and the cut left a face of no area on the cylinder at radius
/// 4 and was refused at 3.75; at 5 the touch was found at the end. The removed volumes are
/// the integral over the bar's section of the cone's chord, in closed form along z and by
/// Simpson's rule across y.
#[test]
fn a_cut_tangent_to_a_flat_at_a_point_of_its_spline_outline_makes_one_vertex_there() {
    all_fixes();
    let mut wrong = Vec::new();
    for (r, removed) in [
        (3.75, 65.565_344_066_228),
        (4.0, 77.030_701_699_097),
        (5.0, 134.464_871_349_726),
    ] {
        let body = cone_cut_flat_through_its_rim();
        let before = volume(&body);
        let cut = match boolean(body, corner_round_bar(r), BooleanOp::Subtract) {
            Ok(Some(cut)) => cut,
            other => {
                wrong.push(format!(
                    "radius {r}: {:?} ({:?})",
                    other.err(),
                    session::take_failure_detail()
                ));
                continue;
            }
        };
        let check = cut.check(CheckLevel::All).unwrap();
        let counts = cut.counts().unwrap();
        let got = before - volume(&cut);
        // (written so that a NaN volume is wrong)
        let near = (got - removed).abs() < 1e-5;
        if !check.is_valid() || counts != [6, 12, 8] || !near {
            wrong.push(format!("radius {r}: {counts:?}, removed {got}, {check:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Track A1 / SolidCraft #4547 exact-contact regression: unioning 19-section wavy B-spline
/// lofted slabs and trimmed annular wavy collars meeting on an algebraically identical freeform
/// B-spline face (`0.0 mm` exact contact, opposite normals, `Delta == 0`) must match the
/// `+0.3 mm` overlap baseline in validity and volume without hanging.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operand geometry, not ops computing it
fn exact_contact_coincident_wavy_bspline_loft_vs_overlap() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    all_fixes();

    let z_bot = |x: f64, y: f64| -> f64 {
        48.0 + 3.0 * det::sin(x / 20.0) + 2.5 * det::cos(y / 18.0) + 1.2 * det::sin((x + y) / 25.0)
    };

    let make_spline = |x: f64, z_fn: &dyn Fn(f64, f64) -> f64, reverse: bool| -> Curve {
        let mut pts: Vec<[f64; 4]> = (0..7)
            .map(|j| {
                let y = -45.0 + 15.0 * f64::from(j);
                [x, y, z_fn(x, y), 1.0]
            })
            .collect();
        if reverse {
            pts.reverse();
        }
        Curve::Nurbs {
            degree: 3,
            points: pts,
            knots: vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0],
        }
    };

    let build_loft = |z_lo: &dyn Fn(f64, f64) -> f64, z_hi: &dyn Fn(f64, f64) -> f64| -> Body {
        let sections: Vec<Vec<Curve>> = (0..19)
            .map(|k| {
                let x = -45.0 + 90.0 * f64::from(k) / 18.0;
                vec![
                    make_spline(x, z_lo, false),
                    Curve::Line {
                        start: [x, 45.0, z_lo(x, 45.0)],
                        end: [x, 45.0, z_hi(x, 45.0)],
                    },
                    make_spline(x, z_hi, true),
                    Curve::Line {
                        start: [x, -45.0, z_hi(x, -45.0)],
                        end: [x, -45.0, z_lo(x, -45.0)],
                    },
                ]
            })
            .collect();
        solidcore_ops::sweep::loft(&sections, 3, true).unwrap()
    };

    let circle = |r: f64, up: bool| Curve::Arc {
        center: [0.0; 3],
        axis: if up {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 0.0, -1.0]
        },
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: if up { 0.0 } else { -TAU },
        end: if up { TAU } else { 0.0 },
    };

    let make_collar = |r_out: f64, r_in: f64, height: f64| -> Body {
        extrude(
            &[circle(r_out, true), circle(r_in, false)],
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };

    let run_checked = |label: &str, f: Box<dyn FnOnce() -> Result<Option<Body>, Error>>| -> f64 {
        let token = solidcore_ops::cancel::CancelToken::new();
        let done = Arc::new(AtomicBool::new(false));
        let t_bg = token.clone();
        let d_bg = Arc::clone(&done);
        let watchdog = std::thread::spawn(move || {
            let start = Instant::now();
            while !d_bg.load(Ordering::Relaxed) {
                if start.elapsed() >= Duration::from_secs(25) {
                    t_bg.cancel();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let res = solidcore_ops::cancel::within(&token, f);
        done.store(true, Ordering::Relaxed);
        let _ = watchdog.join();

        let body = res
            .unwrap_or_else(|e| panic!("exact wavy loft [{label}] failed: {e:?}"))
            .unwrap_or_else(|| panic!("exact wavy loft [{label}] returned empty body"));
        assert_eq!(
            body.solid_count().unwrap(),
            1,
            "exact wavy loft [{label}] solid count"
        );
        let check = body.check(CheckLevel::All).unwrap();
        assert!(
            check.is_valid(),
            "exact wavy loft [{label}] invalid body: {}",
            check.text
        );
        volume(&body)
    };

    let z_mid = |x: f64, y: f64| z_bot(x, y) + 2.0;
    let z_mid_overlap = |x: f64, y: f64| z_bot(x, y) + 2.3;
    let z_hi = |x: f64, y: f64| z_bot(x, y) + 4.0;

    // 1. Untrimmed exact-contact wavy slabs (`Delta == 0`) vs `+0.3 mm` overlap baseline.
    let lower_ov = build_loft(&z_bot, &z_mid_overlap);
    let upper_ov = build_loft(&z_mid, &z_hi);
    let slab_ref_vol = run_checked(
        "overlap_0_3mm/slab_join",
        Box::new(move || boolean(lower_ov, upper_ov, BooleanOp::Union)),
    );

    let lower = build_loft(&z_bot, &z_mid);
    let upper = build_loft(&z_mid, &z_hi);
    let want_slab_vol = volume(&lower) + volume(&upper);
    let slab_exact_vol = run_checked(
        "exact_contact_0mm/slab_join",
        Box::new(move || boolean(lower, upper, BooleanOp::Union)),
    );
    assert!(
        (slab_exact_vol - want_slab_vol).abs() <= 1e-5 * want_slab_vol
            && (slab_exact_vol - slab_ref_vol).abs() <= 1e-4 * slab_ref_vol,
        "slab volume {slab_exact_vol} vs exact sum {want_slab_vol} / overlap ref {slab_ref_vol}"
    );

    // 2. Trimmed annular wavy collars meeting on the exact wavy B-spline face (`Delta == 0`)
    //    vs `+0.3 mm` overlap baseline.
    let ring_lo_ov = boolean(
        build_loft(&z_bot, &z_mid_overlap),
        make_collar(40.0, 34.0, 80.0),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    let ring_hi_ov = boolean(
        build_loft(&z_mid, &z_hi),
        make_collar(40.0, 34.0, 80.0),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    let annular_ref_vol = run_checked(
        "overlap_0_3mm/annular_join",
        Box::new(move || boolean(ring_lo_ov, ring_hi_ov, BooleanOp::Union)),
    );

    let ring_lo = boolean(
        build_loft(&z_bot, &z_mid),
        make_collar(40.0, 34.0, 80.0),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    let ring_hi = boolean(
        build_loft(&z_mid, &z_hi),
        make_collar(40.0, 34.0, 80.0),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    let want_annular_vol = volume(&ring_lo) + volume(&ring_hi);
    let annular_exact_vol = run_checked(
        "exact_contact_0mm/annular_join",
        Box::new(move || boolean(ring_lo, ring_hi, BooleanOp::Union)),
    );
    assert!(
        (annular_exact_vol - want_annular_vol).abs() <= 1e-5 * want_annular_vol
            && (annular_exact_vol - annular_ref_vol).abs() <= 1e-4 * annular_ref_vol,
        "annular volume {annular_exact_vol} vs exact sum {want_annular_vol} / overlap ref {annular_ref_vol}"
    );
}

/// tangency-labs/solidcraft#27975: a blind cylinder cut whose flat end face lands at
/// `y = -8.0`, grazing a cavity's cylindrical arc face (`y_min ≈ -8.0000027`, within the
/// 1e-5 contact tolerance) must split the cavity face cleanly and return a valid solid
/// whose volume sits monotonically between `height = 28.99` and `height = 29.01`.
#[test]
fn cylinder_cut_end_face_tangent_to_cavity_cylinder() {
    all_fixes();
    let v = |x: f64, y: f64| Vec2::new(x, y);
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let deg = |d: f64| d * PI / 180.0;
    let make_target = || {
        let outer = Loop2 {
            segs: vec![
                line(v(-20.0, -20.0), v(20.0, -20.0)),
                line(v(20.0, -20.0), v(20.0, 20.0)),
                line(v(20.0, 20.0), v(-20.0, 20.0)),
                line(v(-20.0, 20.0), v(-20.0, -20.0)),
            ],
        };
        let hole = Loop2 {
            segs: vec![
                line(v(8.0, -4.93), v(4.93, -8.0)),
                line(v(4.93, -8.0), v(3.1460482294880463, -6.084933205607042)),
                Seg2::Arc {
                    center: v(5e-5, -0.0001),
                    radius: 6.85,
                    start: deg(297.34000000000003),
                    sweep: -deg(297.34000000000003 - 292.65999999999997),
                },
                line(
                    v(2.6390940664145384, -6.321330054451896),
                    v(2.070550139026354, -7.72741831861739),
                ),
                Seg2::Arc {
                    center: v(4.410682195484292e-5, -9.999244314007482e-5),
                    radius: 7.999902733372651,
                    start: -1.308999676577793,
                    sweep: -0.523603951535935,
                },
                line(v(-2.070544229719008, -7.727396265010318), v(-4.93, -8.0)),
                line(v(-4.93, -8.0), v(-8.0, -4.93)),
                line(v(-8.0, -4.93), v(8.0, -4.93)),
            ],
        };
        let region = Region2 {
            outer,
            holes: vec![hole],
        };
        extrude_planar_regions(&Plane::XY, &[region], -50.0, 50.0).unwrap()
    };
    let cut_at = |height: f64| {
        let cyl_plane = Plane {
            origin: solidcore_record::Vec3::new(0.0, 21.0, 25.0),
            x: solidcore_record::Vec3::new(1.0, 0.0, 0.0),
            y: solidcore_record::Vec3::new(0.0, 0.0, 1.0),
        };
        let cyl_region = Region2 {
            outer: Loop2 {
                segs: vec![Seg2::Arc {
                    center: Vec2::new(0.0, 0.0),
                    radius: 9.0,
                    start: 0.6131,
                    sweep: 2.0 * PI,
                }],
            },
            holes: vec![],
        };
        let cyl = extrude_planar_regions(&cyl_plane, &[cyl_region], 0.0, height).unwrap();
        let out = boolean(make_target(), cyl, BooleanOp::Subtract)
            .unwrap_or_else(|e| {
                panic!(
                    "height {height}: boolean failed: {e:?} detail={:?}",
                    session::take_failure_detail()
                )
            })
            .expect("non-empty cut");
        let check = out.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "height {height}: {}", check.text);
        assert_eq!(out.solid_count().unwrap(), 1, "height {height}");
        volume(&out)
    };
    let v_short = cut_at(28.99);
    let v_tangent = cut_at(29.0);
    let v_deep = cut_at(29.01);
    assert!(
        v_short > v_tangent && v_tangent > v_deep,
        "volumes must decrease monotonically across tangency: 28.99={v_short}, 29.0={v_tangent}, 29.01={v_deep}"
    );

    // Sweep the graze depth across the contact tolerance band (at least 4e-6, 5e-6 and 6e-6 plus
    // both sides): every depth must either produce a body that passes `CheckLevel::All` with
    // monotonic volume or refuse cleanly, never return an invalid body.
    let ymin = -9.999244314007482e-5 - 7.999902733372651;
    let try_cut_at = |height: f64| {
        let cyl_plane = Plane {
            origin: solidcore_record::Vec3::new(0.0, 21.0, 25.0),
            x: solidcore_record::Vec3::new(1.0, 0.0, 0.0),
            y: solidcore_record::Vec3::new(0.0, 0.0, 1.0),
        };
        let cyl_region = Region2 {
            outer: Loop2 {
                segs: vec![Seg2::Arc {
                    center: Vec2::new(0.0, 0.0),
                    radius: 9.0,
                    start: 0.6131,
                    sweep: 2.0 * PI,
                }],
            },
            holes: vec![],
        };
        let cyl = extrude_planar_regions(&cyl_plane, &[cyl_region], 0.0, height).unwrap();
        boolean(make_target(), cyl, BooleanOp::Subtract)
    };
    let mut prev_vol: Option<(f64, f64)> = None;
    for (d, must_succeed) in [
        (1e-6, true),
        (2.7258e-6, true),
        (4e-6, true),
        (5e-6, true),
        (6e-6, false),
        (8e-6, true),
        (2e-5, true),
    ] {
        let height = 21.0 - (ymin + d);
        match try_cut_at(height) {
            Ok(Some(out)) => {
                let check = out.check(CheckLevel::All).unwrap();
                assert!(
                    check.is_valid(),
                    "d={d:e} (height {height}): {}",
                    check.text
                );
                assert_eq!(out.solid_count().unwrap(), 1, "d={d:e}");
                let vol = volume(&out);
                if let Some((prev_d, prev_v)) = prev_vol {
                    // Increasing `d` shortens `height = 21.0 - (ymin + d)`, so less material is
                    // removed and the remaining volume increases monotonically.
                    assert!(
                        vol > prev_v,
                        "volume did not increase from d={prev_d:e} ({prev_v}) to d={d:e} ({vol})"
                    );
                }
                prev_vol = Some((d, vol));
            }
            Ok(None) => panic!("d={d:e}: unexpected empty cut"),
            Err(e) => {
                assert!(
                    !must_succeed,
                    "d={d:e} (height {height}): expected valid cut, got {e:?}"
                );
            }
        }
    }
}

/// solidcraft#28439: two large crossing cylinders whose radii differ by 4 parts in 10^9
/// (5000 mm along X and 4999.99998 mm along Y, both 30000 mm long) intersect and cut cleanly
/// without failing SMLib's `Test #36` ("Face Surface Seam has suspicious Edge near seam").
#[test]
fn large_near_equal_crossing_cylinders_intersect_and_cut() {
    all_fixes();
    let cyl = |base: [f64; 3], axis: [f64; 3], reference: [f64; 3], radius: f64| {
        let seam = 0.6131;
        let circle = Curve::Arc {
            center: base,
            axis,
            reference,
            radius,
            start: seam,
            end: seam + TAU,
        };
        extrude(&[circle], axis, 30_000.0, 0.0, DraftCorner::default(), true).unwrap()
    };
    let a = || {
        cyl(
            [-15_000.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            5_000.0,
        )
    };
    let b = || {
        cyl(
            [0.0, -15_000.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            4_999.999_98,
        )
    };

    let r_big = 5_000.0_f64;
    let r_small = 4_999.999_98_f64;
    let lo = 16.0 * (r_small * r_small * r_small) / 3.0;
    let hi = 16.0 * (r_big * r_big * r_big) / 3.0;

    let inter = boolean(a(), b(), BooleanOp::Intersect)
        .unwrap_or_else(|e| {
            panic!(
                "intersect failed: {e} ({:?})",
                session::take_failure_detail()
            )
        })
        .expect("non-empty intersection");
    let check_i = inter.check(CheckLevel::All).unwrap();
    assert!(check_i.is_valid(), "intersect invalid: {check_i:?}");
    let vol_i = volume(&inter);
    assert!(
        vol_i >= lo - 1.0 && vol_i <= hi + 1.0,
        "intersect vol {vol_i} outside [{lo}, {hi}]"
    );

    let cut = boolean(a(), b(), BooleanOp::Subtract)
        .unwrap_or_else(|e| panic!("cut failed: {e} ({:?})", session::take_failure_detail()))
        .expect("non-empty cut");
    let check_c = cut.check(CheckLevel::All).unwrap();
    assert!(check_c.is_valid(), "cut invalid: {check_c:?}");
    let vol_a = PI * r_big * r_big * 30_000.0;
    let vol_c = volume(&cut);
    let vol_tol = 1e-6 * vol_a;
    assert!(
        vol_c >= (vol_a - hi) - vol_tol && vol_c <= (vol_a - lo) + vol_tol,
        "cut vol {vol_c} outside [{}, {}]",
        vol_a - hi,
        vol_a - lo
    );

    // Also verify the same pair shifted far from the origin and turned about Z at the origin.
    let shift = [25_000.0, -30_000.0, 15_000.0];
    let a_shifted = cyl(
        [shift[0] - 15_000.0, shift[1], shift[2]],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        r_big,
    );
    let b_shifted = cyl(
        [shift[0], shift[1] - 15_000.0, shift[2]],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
        r_small,
    );
    let inter_shifted = boolean(a_shifted, b_shifted, BooleanOp::Intersect)
        .unwrap_or_else(|e| {
            panic!(
                "shifted intersect failed: {e} ({:?})",
                session::take_failure_detail()
            )
        })
        .expect("non-empty shifted intersection");
    let check_s = inter_shifted.check(CheckLevel::All).unwrap();
    assert!(check_s.is_valid(), "shifted intersect invalid: {check_s:?}");
    let vol_s = volume(&inter_shifted);
    assert!(
        vol_s >= lo - 1.0 && vol_s <= hi + 1.0,
        "shifted intersect vol {vol_s} outside [{lo}, {hi}]"
    );

    let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
    let ax_z = [inv_s2, inv_s2, 0.0];
    let ay_z = [-inv_s2, inv_s2, 0.0];
    let a_rot = cyl(
        [-15_000.0 * inv_s2, -15_000.0 * inv_s2, 0.0],
        ax_z,
        ay_z,
        r_big,
    );
    let b_rot = cyl(
        [15_000.0 * inv_s2, -15_000.0 * inv_s2, 0.0],
        ay_z,
        [-ax_z[0], -ax_z[1], 0.0],
        r_small,
    );
    let inter_rot = boolean(a_rot, b_rot, BooleanOp::Intersect)
        .unwrap_or_else(|e| {
            panic!(
                "rotated intersect failed: {e} ({:?})",
                session::take_failure_detail()
            )
        })
        .expect("non-empty rotated intersection");
    let check_r = inter_rot.check(CheckLevel::All).unwrap();
    assert!(check_r.is_valid(), "rotated intersect invalid: {check_r:?}");
    let vol_r = volume(&inter_rot);
    assert!(
        vol_r >= lo - 1.0 && vol_r <= hi + 1.0,
        "rotated intersect vol {vol_r} outside [{lo}, {hi}]"
    );
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = det::sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
    a.map(|x| x / l)
}

/// The sine and cosine of `degrees` (at most 90) by their power series, to a few units in the
/// last place (the sum's rounding): ops computes no geometry, its tests take no trigonometry
/// from the kernel. The planes of 0 and 90 degrees are given exactly ([`planes_14418`]).
fn sin_cos_degrees(degrees: f64) -> (f64, f64) {
    let x = PI * degrees / 180.0;
    let (mut s, mut c) = (0.0, 0.0);
    let mut term = 1.0; // (-1)^k x^n / n!, n = 2k then 2k + 1
    for k in 0..15_u32 {
        c += term;
        term *= x / f64::from(2 * k + 1);
        s += term;
        term *= -x / f64::from(2 * k + 2);
    }
    (s, c)
}

/// The sketch plane XY turned `degrees` about the unit `axis` through the origin (Rodrigues'
/// formula): its x and y directions.
fn turned_xy(axis: [f64; 3], degrees: f64) -> ([f64; 3], [f64; 3]) {
    let (s, c) = sin_cos_degrees(degrees);
    let turn = |v: [f64; 3]| {
        let (kv, k_dot_v) = (
            cross(axis, v),
            axis[0] * v[0] + axis[1] * v[1] + axis[2] * v[2],
        );
        [0, 1, 2].map(|i| v[i] * c + kv[i] * s + axis[i] * k_dot_v * (1.0 - c))
    };
    (turn([1.0, 0.0, 0.0]), turn([0.0, 1.0, 0.0]))
}

/// The x direction SolidCraft's Pipe gives its circle on the plane square to the path's start
/// direction `n` (`PlaneGeom::from_normal`): z × n, or x where n is within 0.9 of z. This copies
/// the app's choice so that the tests build what Pipe builds today. The angle itself does not
/// matter to the kernel: what matters is that the two circles start at different angles, which
/// [`a_sweep_whose_circle_starts_at_any_angle_intersects_and_unites_with_a_pipe_to_the_body`]
/// tests directly.
fn pipe_reference(n: [f64; 3]) -> [f64; 3] {
    let cand = if n[2].abs() > 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        cross([0.0, 0.0, 1.0], n)
    };
    let along = cand[0] * n[0] + cand[1] * n[1] + cand[2] * n[2];
    unit([0, 1, 2].map(|i| cand[i] - n[i] * along))
}

/// tangency-labs/solidcraft#14418: a tube of radius 3 swept from the origin along a path drawn
/// on the plane of unit directions `e1` (x) and `e2` (y): `line` straight on along `e1` (none
/// for 0), then a quarter turn of radius 20 towards `e2`, the profile circle's angle 0 along
/// `reference` (square to `e1`). Pipe and Sweep make the same body with the circle started
/// at different angles: Pipe along [`pipe_reference`], a Sweep of a circle drawn on a sketch
/// along that sketch's x direction.
fn tube_14418(e1: [f64; 3], e2: [f64; 3], line: f64, reference: [f64; 3]) -> Body {
    use solidcore_ops::sweep::{sweep_placed, SweepFrame};
    let profile = [Curve::Arc {
        center: [0.0; 3],
        axis: e1,
        reference,
        radius: 3.0,
        start: 0.0,
        end: TAU,
    }];
    let bend_start = e1.map(|x| line * x);
    let mut path = Vec::new();
    if line > 0.0 {
        path.push(Curve::Line {
            start: [0.0; 3],
            end: bend_start,
        });
    }
    path.push(Curve::Arc {
        center: [0, 1, 2].map(|i| bend_start[i] + 20.0 * e2[i]),
        axis: cross(e1, e2),
        reference: e2.map(|x| -x),
        radius: 20.0,
        start: 0.0,
        end: PI / 2.0,
    });
    sweep_placed(&profile, &path, SweepFrame::Follow, true)
        .unwrap()
        .0
}

/// The path planes of tangency-labs/solidcraft#14418: XY and the issue's XZ (x along x, y
/// along z), both exact, then XY turned about x by 10, 35 and 60 degrees and turned 50 degrees
/// about (1, 1, 1).
fn planes_14418() -> Vec<(&'static str, [f64; 3], [f64; 3])> {
    let x = [1.0, 0.0, 0.0];
    let diagonal = unit([1.0, 1.0, 1.0]);
    let mut planes = vec![("XY", x, [0.0, 1.0, 0.0])];
    planes.extend(
        [
            ("10 about x", x, 10.0),
            ("35 about x", x, 35.0),
            ("60 about x", x, 60.0),
        ]
        .into_iter()
        .map(|(what, axis, degrees)| {
            let (e1, e2) = turned_xy(axis, degrees);
            (what, e1, e2)
        }),
    );
    planes.push(("XZ", x, [0.0, 0.0, 1.0]));
    let (e1, e2) = turned_xy(diagonal, 50.0);
    planes.push(("50 about (1, 1, 1)", e1, e2));
    planes
}

/// `a` op `b` and `b` op `a` for every op (`make(false)` is `a`, `make(true)` is `b`; which
/// torus covers the other depends on the order): the intersection and the union are the body
/// itself (one valid solid of `counts` faces, edges and vertices, of volume `want` to 1e-6
/// relative), and the difference is empty, as two copies of one body give.
fn same_body_booleans(what: &str, make: impl Fn(bool) -> Body, counts: [usize; 3], want: f64) {
    for (first, order) in [(false, "a op b"), (true, "b op a")] {
        for op in [BooleanOp::Intersect, BooleanOp::Union] {
            let r = boolean(make(first), make(!first), op);
            assert!(
                r.is_ok(),
                "{what} {order} {op:?}: {:?} ({:?})",
                r.as_ref().err(),
                session::take_failure_detail()
            );
            let r = r.unwrap();
            assert!(r.is_some(), "{what} {order} {op:?}: empty");
            let r = r.unwrap();
            let report = r.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what} {order} {op:?}: {}", report.text);
            assert_eq!(r.solid_count().unwrap(), 1, "{what} {order} {op:?}");
            assert_eq!(r.counts().unwrap(), counts, "{what} {order} {op:?}");
            let v = r.volume(1e-11).unwrap();
            assert!(
                (v - want).abs() <= 1e-6 * want,
                "{what} {order} {op:?}: volume {v}, closed form {want}"
            );
        }
        let d = boolean(make(first), make(!first), BooleanOp::Subtract);
        assert!(d.is_ok(), "{what} {order} Subtract: {:?}", d.as_ref().err());
        assert!(d.unwrap().is_none(), "{what} {order} Subtract: not empty");
    }
}

/// tangency-labs/solidcraft#14418: a pipe of diameter 6 and a sweep of a circle of radius 3
/// along one quarter turn of radius 20 are one body, pi 3^2 (20 pi / 2) = 90 pi^2 =
/// 888.2644 mm^3 of three faces (two caps, a torus), three edges and two vertices, but Pipe
/// starts its circle along z x (the path's start direction) and the sweep along its sketch's x
/// direction, here the path plane's y direction. Their tori are one surface whose tubes start
/// at different angles. Off XY the angles differ, and the intersection and the union came out
/// invalid (the torus face's edges a whole turn outside its domain, the check's "`UVEdge` Gap
/// offset=360"): the boolean splits each torus face at the other's seam and merges the
/// pieces back onto one torus, and the piece of the other torus, dropped onto it, was clipped
/// to the tube angles 0 to 360 where this torus's tube runs from -180 or -90, so the merged
/// face took half a turn or three quarters of one. Both are the body itself on every plane;
/// their difference is empty, as on XY.
#[test]
fn a_pipe_and_a_sweep_of_one_arc_off_the_xy_plane_intersect_and_unite_to_the_body_itself() {
    all_fixes();
    let want = 90.0 * PI * PI;
    for (what, e1, e2) in planes_14418() {
        let reference = |sweep: bool| if sweep { e2 } else { pipe_reference(e1) };
        same_body_booleans(
            &format!("pipe and sweep on {what}"),
            |sweep| tube_14418(e1, e2, 0.0, reference(sweep)),
            [3, 3, 2],
            want,
        );
    }
    // On XY too, where the sweep's circle starts elsewhere (its sketch's x along z): the cause
    // is where each circle starts, not the plane.
    let (e1, e2) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    same_body_booleans(
        "XY, the sweep's circle started along z",
        |turned| tube_14418(e1, e2, 0.0, if turned { [0.0, 0.0, 1.0] } else { e2 }),
        [3, 3, 2],
        want,
    );
}

/// tangency-labs/solidcraft#14418, its cause on its own: on one tilted plane (35 degrees about
/// x), a pipe's circle starts along [`pipe_reference`], and a sweep's circle of the same tube
/// starts 0, 37, 90, 180 or 270 degrees on from it about the path's start direction. Every
/// pair is one body (90 pi^2 mm^3, three faces, three edges, two vertices): the intersection
/// and the union are that body, and the difference is empty, in both orders.
#[test]
fn a_sweep_whose_circle_starts_at_any_angle_intersects_and_unites_with_a_pipe_to_the_body() {
    all_fixes();
    let want = 90.0 * PI * PI;
    let (e1, e2) = turned_xy([1.0, 0.0, 0.0], 35.0);
    let p = pipe_reference(e1);
    let q = cross(e1, p);
    let (s37, c37) = sin_cos_degrees(37.0);
    for (degrees, start) in [
        (0, p),
        (37, [0, 1, 2].map(|i| c37 * p[i] + s37 * q[i])),
        (90, q),
        (180, p.map(|x| -x)),
        (270, q.map(|x| -x)),
    ] {
        same_body_booleans(
            &format!("a sweep's circle {degrees} degrees on from the pipe's, 35 about x"),
            |sweep| tube_14418(e1, e2, 0.0, if sweep { start } else { p }),
            [3, 3, 2],
            want,
        );
    }
}

/// tangency-labs/solidcraft#14418's controls: two pipes, or two sweeps, of one arc start their
/// circles at one angle and were the body itself on every plane before the fix; they still
/// are (same closed form as above).
#[test]
fn two_pipes_or_two_sweeps_of_one_arc_intersect_and_unite_to_the_body_itself() {
    all_fixes();
    let want = 90.0 * PI * PI;
    for (what, e1, e2) in planes_14418() {
        for (kind, reference) in [("pipes", pipe_reference(e1)), ("sweeps", e2)] {
            same_body_booleans(
                &format!("two {kind} on {what}"),
                |_| tube_14418(e1, e2, 0.0, reference),
                [3, 3, 2],
                want,
            );
        }
    }
}

/// tangency-labs/solidcraft#27976: a Ø18 cylinder cut ending at `x = -8.0` slices
/// 0.002 mm past the `+X` crest (`x = -7.998`) of an inner R7 cylindrical arc. For the
/// default `solid.cylinder` seam (`ref = [0, -1, 0], start = 0.6131`), the lower rim leaf
/// midpoint lands on the stationary penetration extremum between the two 0.439 mm-spaced
/// crossings; `local_curve_intersect` escapes that saddle (`saddle_crossing_seeds`) so
/// both top and bottom cylinder-cylinder branches are found and the cut closes cleanly
/// with identical volume across all seam orientations and monotonically decreasing volume
/// across `height ∈ {28.99, 29.0, 29.01}`.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands, not ops computing geometry
fn cylinder_cut_ending_slightly_inside_inner_arc_closes_loop() {
    all_fixes();
    let outer = vec![
        Curve::Line {
            start: [-19.5, 40.0, -50.0],
            end: [20.0, -39.5, -50.0],
        },
        Curve::Line {
            start: [20.0, -39.5, -50.0],
            end: [-20.0, -39.5, -50.0],
        },
        Curve::Line {
            start: [-20.0, -39.5, -50.0],
            end: [-19.5, 40.0, -50.0],
        },
    ];
    let c = [-14.998_f64, -25.812_f64, -51.0];
    let r = 7.0_f64;
    let a0 = 344.928_f64.to_radians();
    let sweep = (360.0 + 4.682 - 344.928_f64).to_radians();
    let a1 = a0 + sweep;
    let p0 = [c[0] + r * det::cos(a0), c[1] + r * det::sin(a0), -51.0];
    let p1 = [c[0] + r * det::cos(a1), c[1] + r * det::sin(a1), -51.0];
    let inner = vec![
        Curve::Line {
            start: [7.789, -15.231, -51.0],
            end: p0,
        },
        Curve::Arc {
            center: c,
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: a0,
            end: a1,
        },
        Curve::Line {
            start: p1,
            end: [7.789, -15.231, -51.0],
        },
    ];
    let make_target = || {
        let outer_body = extrude(
            &outer,
            [0.0, 0.0, 1.0],
            100.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let inner_body = extrude(
            &inner,
            [0.0, 0.0, 1.0],
            102.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        boolean(outer_body, inner_body, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let mut ref_vol_29: Option<f64> = None;
    for reference in [
        [0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ] {
        let make_tool = |height: f64| {
            let rim = [Curve::Arc {
                center: [21.0, -19.99, 25.0],
                axis: [-1.0, 0.0, 0.0],
                reference,
                radius: 9.0,
                start: 0.6131,
                end: 0.6131 + TAU,
            }];
            extrude(
                &rim,
                [-1.0, 0.0, 0.0],
                height,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap()
        };
        let mut vols = [0.0_f64; 3];
        for (i, h) in [28.99, 29.0, 29.01].into_iter().enumerate() {
            let body = boolean(make_target(), make_tool(h), BooleanOp::Subtract)
                .unwrap_or_else(|e| {
                    panic!(
                        "ref={reference:?} h={h}: failed: {e:?}, detail: {:?}",
                        session::take_failure_detail()
                    )
                })
                .expect("non-empty cut");
            let check = body.check(CheckLevel::All).unwrap();
            assert!(
                check.is_valid(),
                "ref={reference:?} h={h}: invalid {check:?}"
            );
            assert_eq!(body.solid_count().unwrap(), 1, "ref={reference:?} h={h}");
            vols[i] = volume(&body);
        }
        assert!(
            vols[0] > vols[1] && vols[1] > vols[2],
            "ref={reference:?}: volumes must decrease monotonically: {vols:?}"
        );
        if let Some(first_vol) = ref_vol_29 {
            assert!(
                (vols[1] - first_vol).abs() <= 1e-4,
                "ref={reference:?}: h=29 volume {} differs from {first_vol}",
                vols[1]
            );
        } else {
            ref_vol_29 = Some(vols[1]);
        }
    }
}

/// tangency-labs/solidcraft#14418 along a path of a line and an arc: 10 straight on, then the
/// quarter turn of radius 20. A pipe and a sweep of it are one body, pi 3^2 (10 + 10 pi) =
/// 90 pi + 90 pi^2 mm^3, of four faces (two caps, the cylinder and the torus), five edges (the
/// three circles, the cylinder's and the torus's seams) and three vertices (one on each
/// circle). Each operand's cylinder and torus start their circles where its profile does.
#[test]
fn a_pipe_and_a_sweep_of_a_line_and_an_arc_off_the_xy_plane_intersect_and_unite_to_the_body() {
    all_fixes();
    let want = 90.0 * PI + 90.0 * PI * PI;
    for (what, e1, e2) in planes_14418()
        .into_iter()
        .filter(|(what, _, _)| matches!(*what, "XY" | "35 about x" | "XZ"))
    {
        let reference = |sweep: bool| if sweep { e2 } else { pipe_reference(e1) };
        same_body_booleans(
            &format!("pipe and sweep along a line and an arc on {what}"),
            |sweep| tube_14418(e1, e2, 10.0, reference(sweep)),
            [4, 5, 3],
            want,
        );
    }
}

/// solidcraft#28340: intersecting a plate whose cylindrical hole carries a coarse vertex
/// sitting 0.001 mm inside the hole wall (within its own 0.002 mm vertex tolerance, as on an
/// imported STEP thread crest) with a coaxial fine plug cylinder of the exact hole radius is
/// empty (`Ok(None)`), not refused with `EmptyRefuted`.
#[test]
fn empty_boolean_respects_coarse_vertex_tolerance() {
    all_fixes();
    let make_plate_with_coarse_hole = || {
        let block = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 4.0]).unwrap();
        let bore = solidcore_ops::make_cylinder([5.0, 5.0, -1.0], 2.0, 6.0).unwrap();
        let plate = boolean(block, bore, BooleanOp::Subtract).unwrap().unwrap();
        {
            let mut g = plate.lock();
            let mut shifted = 0usize;
            let ids: Vec<_> = g.vertex_list().to_vec();
            for vid in ids {
                let v = g.vertex_mut(vid).unwrap();
                let dx = v.point.x - 5.0;
                let dy = v.point.y - 5.0;
                if (dx * dx + dy * dy - 4.0).abs() < 1e-3 {
                    let scale = 1.999 / 2.0;
                    v.point.x = 5.0 + dx * scale;
                    v.point.y = 5.0 + dy * scale;
                    shifted += 1;
                }
                if v.tolerance < 0.002 {
                    v.tolerance = 0.002;
                }
            }
            assert!(shifted >= 2, "expected hole-wall vertices, got {shifted}");
            let eids: Vec<_> = g.edge_list().to_vec();
            for eid in eids {
                let e = g.edge_mut(eid).unwrap();
                if e.tolerance < 0.002 {
                    e.tolerance = 0.002;
                }
            }
            let fids: Vec<_> = g.face_list().to_vec();
            for fid in fids {
                let f = g.face_mut(fid).unwrap();
                if f.tolerance < 0.002 {
                    f.tolerance = 0.002;
                }
            }
            g.set_tolerance(0.002);
        }
        let check = plate.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "coarse plate must be valid: {check:?}");
        plate
    };
    let make_plug = || solidcore_ops::make_cylinder([5.0, 5.0, -0.1], 2.0, 4.2).unwrap();

    // Confirm the perturbed hole vertex lies strictly inside the fine plug at the plug's own
    // tolerance (which is what made the old witness check refute the empty result).
    {
        let plate = make_plate_with_coarse_hole();
        let plug = make_plug();
        let g = plate.lock();
        let inside_plug = g.vertex_list().iter().any(|&vid| {
            let p = g.vertex(vid).unwrap().point;
            plug.classify_point([p.x, p.y, p.z]).unwrap() == PointClass::Inside
        });
        assert!(
            inside_plug,
            "perturbed hole vertex should sit inside the fine plug at the plug's own tolerance"
        );
    }

    // Both operand orders and intersect_copies must return Ok(None) (not EmptyRefuted).
    assert!(boolean(
        make_plate_with_coarse_hole(),
        make_plug(),
        BooleanOp::Intersect
    )
    .unwrap()
    .is_none());
    assert!(boolean(
        make_plug(),
        make_plate_with_coarse_hole(),
        BooleanOp::Intersect
    )
    .unwrap()
    .is_none());
    assert!(
        solidcore_ops::boolean::intersect_copies(&make_plate_with_coarse_hole(), &make_plug())
            .unwrap()
            .is_none()
    );
}

/// tangency-labs/solidcraft#29332: cutting a cylinder whose radius equals the wall
/// thickness of a hollowed closed spline extrusion (`t = -1.9`, `r = 1.9`) makes the
/// cutter wall tangent to the inner offset spline wall (`y ≈ 16.1` at `(0, 18, 12.5)` and
/// symmetrically at `(±30.07319, 1.89631, 12.5)`). Before absorbing grazing face self-loops
/// into their proto vertex, the `+X`/`-X` cylinder seam split the bottom circle's ~1 µm
/// grazing chord into a dangling degree-1 spur on the inner wall face and refused the cut
/// with "keeps faces that bound no material". Every position and seam orientation must yield
/// one valid solid with consistent volume, decreasing monotonically across `r ∈ {1.899, 1.9, 1.901}`.
#[test]
fn cylinder_cut_tangent_to_shelled_spline_wall_across_seams() {
    all_fixes();
    let knots = vec![
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        1.0,
        1.0,
        2.3644462148286856,
        2.3644462148286856,
        2.3644462148286856,
        3.7288924296573707,
        3.7288924296573707,
        3.7288924296573707,
        4.72889242965737,
        4.72889242965737,
        4.72889242965737,
        5.72247296245332,
        5.72247296245332,
        5.72247296245332,
        7.011354564409313,
        7.011354564409313,
        7.011354564409313,
        8.300236166365305,
        8.300236166365305,
        8.300236166365305,
        9.293816699161257,
        9.293816699161257,
        9.293816699161257,
        9.293816699161257,
    ];
    let points = vec![
        [30.0, 0.0, 0.0],
        [30.673825483413076, 5.32064353123241, 0.0],
        [27.23978185386842, 11.828872446190253, 0.0],
        [22.7, 15.1, 0.0],
        [16.50571183334128, 19.563277609017522, 0.0],
        [8.252855916670642, 18.0, 0.0],
        [0.0, 18.0, 0.0],
        [-8.252855916670642, 18.0, 0.0],
        [-16.50571183334128, 19.563277609017522, 0.0],
        [-22.7, 15.1, 0.0],
        [-27.23978185386842, 11.828872446190253, 0.0],
        [-30.673825483413076, 5.32064353123241, 0.0],
        [-30.0, 0.0, 0.0],
        [-29.330500117178946, -5.286487834579224, 0.0],
        [-24.60570250002315, -9.400588676408523, 0.0],
        [-19.7, -13.1, 0.0],
        [-13.336278602242025, -17.898909636068662, 0.0],
        [-6.668139301121012, -22.0, 0.0],
        [0.0, -22.0, 0.0],
        [6.668139301121012, -22.0, 0.0],
        [13.336278602242025, -17.898909636068662, 0.0],
        [19.7, -13.1, 0.0],
        [24.60570250002315, -9.400588676408523, 0.0],
        [29.330500117178946, -5.286487834579224, 0.0],
        [30.0, 0.0, 0.0],
    ];
    let make_shelled = || {
        let curve = [Curve::Nurbs {
            degree: 3,
            knots: knots.clone(),
            points: points.iter().map(|&[x, y, z]| [x, y, z, 1.0]).collect(),
        }];
        let body = extrude(
            &curve,
            [0.0, 0.0, 1.0],
            25.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let order = body.to_record().unwrap().1;
        solidcore_ops::offset::shell(&body, &order, &[], -1.9).unwrap();
        round_tripped(&body)
    };
    let cut_with = |base: [f64; 3], radius: f64, reference: [f64; 3]| -> f64 {
        let target = make_shelled();
        let rim = [Curve::Arc {
            center: base,
            axis: [0.0, 0.0, 1.0],
            reference,
            radius,
            start: 0.0,
            end: TAU,
        }];
        let tool = round_tripped(
            &extrude(
                &rim,
                [0.0, 0.0, 1.0],
                12.5,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap(),
        );
        let out = boolean(target, tool, BooleanOp::Subtract)
            .unwrap_or_else(|e| {
                panic!(
                    "base={base:?} r={radius} ref={reference:?}: failed: {e:?} detail={:?}",
                    session::take_failure_detail()
                )
            })
            .expect("non-empty cut");
        let check = out.check(CheckLevel::All).unwrap();
        assert!(
            check.is_valid(),
            "base={base:?} r={radius} ref={reference:?}: invalid: {}",
            check.text
        );
        assert_eq!(
            out.solid_count().unwrap(),
            1,
            "base={base:?} r={radius} ref={reference:?}"
        );
        volume(&out)
    };

    let before_vol = volume(&make_shelled());
    let full_cyl = PI * 1.9 * 1.9 * 12.5;
    let seams = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
    ];
    let mut recorded = Vec::new();
    for (name, base, refs) in [
        ("top_0_18", [0.0, 18.0, 12.5], seams.as_slice()),
        (
            "repro_pos",
            [30.073191071849813, 1.8963088922587372, 12.5],
            seams.as_slice(),
        ),
        (
            "repro_neg",
            [-30.073191071849813, 1.8963088922587372, 12.5],
            &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]][..],
        ),
        (
            "start_30_0",
            [30.0, 0.0, 12.5],
            &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]][..],
        ),
    ] {
        let mut first_vol: Option<f64> = None;
        for &reference in refs {
            let vol = cut_with(base, 1.9, reference);
            let removed = before_vol - vol;
            assert!(
                removed > 0.25 * full_cyl && removed < 0.75 * full_cyl,
                "{name} ref={reference:?}: removed {removed} outside plausible wall-notch range for full_cyl={full_cyl}"
            );
            if let Some(v0) = first_vol {
                assert!(
                    (vol - v0).abs() <= 1e-4,
                    "{name} ref={reference:?}: vol {vol} differs from {v0}"
                );
            } else {
                first_vol = Some(vol);
            }
        }
        recorded.push((name, first_vol.unwrap()));
    }
    let vol_pos = recorded.iter().find(|&&(n, _)| n == "repro_pos").unwrap().1;
    let vol_neg = recorded.iter().find(|&&(n, _)| n == "repro_neg").unwrap().1;
    assert!(
        (vol_pos - vol_neg).abs() <= 1e-4,
        "symmetric cuts repro_pos ({vol_pos}) and repro_neg ({vol_neg}) must match"
    );

    // Monotonicity and continuity across wall-thickness tangency at `top_0_18` and `repro_pos`.
    for (name, base) in [
        ("top_0_18", [0.0, 18.0, 12.5]),
        ("repro_pos", [30.073191071849813, 1.8963088922587372, 12.5]),
    ] {
        let v_thin = cut_with(base, 1.899, [1.0, 0.0, 0.0]);
        let v_exact = cut_with(base, 1.9, [1.0, 0.0, 0.0]);
        let v_thick = cut_with(base, 1.901, [1.0, 0.0, 0.0]);
        assert!(
            v_thin > v_exact && v_exact > v_thick,
            "{name} volumes must decrease monotonically across r=1.9: 1.899={v_thin}, 1.9={v_exact}, 1.901={v_thick}"
        );
        assert!(
            (v_thin - v_exact) < 0.2 && (v_exact - v_thick) < 0.2,
            "{name} tangent cut must sit continuously between non-grazing neighbours: 1.899={v_thin}, 1.9={v_exact}, 1.901={v_thick}"
        );
    }
}

/// The issue's two half-space intersections must partition the block, including
/// a slab at either end. Volumes follow length * width * retained height.
#[test]
fn near_face_plane_partitions_small_and_large_blocks() {
    all_fixes();
    for scale in [1.0, 10.0, 100.0] {
        let [l, w, h] = [0.6 * scale, 0.4 * scale, 0.25 * scale];
        for z in [0.00002, h - 0.00002] {
            let mut volumes = Vec::new();
            for positive in [true, false] {
                let reach = 10.0 * (l + w + h);
                let block = make_box([0.0; 3], [l, w, h]).unwrap();
                let plane = Plane {
                    origin: solidcore_record::Vec3::new(0.0, 0.0, z),
                    ..Plane::XY
                };
                let region = Region2 {
                    outer: Loop2::polygon(&[
                        Vec2::new(-reach, -reach),
                        Vec2::new(reach, -reach),
                        Vec2::new(reach, reach),
                        Vec2::new(-reach, reach),
                    ]),
                    holes: vec![],
                };
                let (start, end) = if positive {
                    (0.0, reach)
                } else {
                    (-reach, 0.0)
                };
                let tool = extrude_planar_regions(&plane, &[region], start, end).unwrap();
                let piece = boolean(block, tool, BooleanOp::Intersect)
                    .unwrap()
                    .expect("an interior plane keeps a solid on both sides");
                let actual = volume(&piece);
                let expected = l * w * if positive { h - z } else { z };
                println!("scale={scale} z={z} positive={positive} volume={actual:.17} expected={expected:.17}");
                assert!((actual - expected).abs() <= expected * 1e-9);
                volumes.push(actual);
            }
            assert!((volumes.iter().sum::<f64>() - l * w * h).abs() <= l * w * h * 1e-9);
        }
    }
}

/// The boss touches the block only at z = 25: their volumes add exactly.
#[test]
fn a_boss_overhanging_a_block_edge_resolves_its_bottom_sliver() {
    all_fixes();
    for overhang in [0.00002, -0.00002, 0.0, 0.00001, 0.00003, 0.00005, 0.0001] {
        let block = make_box([0.0; 3], [60.0, 40.0, 25.0]).unwrap();
        let boss = solidcore_ops::make_cylinder([5.0 - overhang, 20.0, 25.0], 5.0, 10.0).unwrap();
        let joined = boolean(block, boss, BooleanOp::Union).unwrap().unwrap();
        assert!(joined.is_manifold_solid().unwrap());
        assert!(joined.check(CheckLevel::All).unwrap().is_valid());
        let expected = 60000.0 + 250.0 * PI;
        let measured = volume(&joined);
        eprintln!("overhang={overhang:e} volume={measured:.15} expected={expected:.15}");
        assert!((measured - expected).abs() <= expected * 1e-9);
    }
}

/// `solidcore#3300`: cutting a bored cube with a two-sided revolved torus whose generator
/// ring lies tangent to the bore along `z = 0` must succeed regardless of cut order and
/// match the volume of cutting the torus first and boring second.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn two_sided_revolve_cut_tangent_to_bore_matches_other_order() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let pts = [
        Vec2::new(-40.0, -40.0),
        Vec2::new(40.0, -40.0),
        Vec2::new(40.0, 40.0),
        Vec2::new(-40.0, 40.0),
    ];
    let square = Loop2 {
        segs: (0..4)
            .map(|i| Seg2::Line {
                a: pts[i],
                b: pts[(i + 1) % 4],
            })
            .collect(),
    };
    let hole = Loop2::circle_from(Vec2::ZERO, 20.0, 0.0);
    let region = Region2 {
        outer: square,
        holes: vec![hole],
    };
    let roundtrip = |b: Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };
    let fractions: Vec<_> = (0..=16).map(|i| f64::from(i) / 16.0).collect();
    let tol = 5e-6;

    for (axis_name, axis) in [("negY", [0.0, -1.0, 0.0]), ("posY", [0.0, 1.0, 0.0])] {
        for (s_deg, e_deg) in [(90.0, 90.0), (100.0, 100.0), (120.0, 80.0)] {
            let total = (s_deg + e_deg) * (PI / 180.0);
            let start = -s_deg * (PI / 180.0);
            let label = format!("rt_{axis_name}_1arc_{s_deg}_{e_deg}");
            let rot = solidcore_ops::affine::rotation([-40.0, 0.0, 0.0], axis, start).unwrap();
            let make_tool = || {
                let profile = vec![Curve::Arc {
                    center: [0.0, 0.0, 0.0],
                    axis: [0.0, 0.0, 1.0],
                    reference: [1.0, 0.0, 0.0],
                    radius: 20.0,
                    start: 0.0,
                    end: TAU,
                }];
                let mut body = revolve(&profile, [-40.0, 0.0, 0.0], axis, total, true).unwrap();
                body = roundtrip(body);
                body.transform(&rot).unwrap();
                roundtrip(body)
            };
            let plain = roundtrip(make_box([-40.0, -40.0, 0.0], [80.0, 80.0, 80.0]).unwrap());
            let cut_torus_first = boolean(plain, make_tool(), BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let cyl = roundtrip(
                extrude(
                    &[Curve::Arc {
                        center: [0.0, 0.0, 0.0],
                        axis: [0.0, 0.0, 1.0],
                        reference: [1.0, 0.0, 0.0],
                        radius: 20.0,
                        start: 0.0,
                        end: TAU,
                    }],
                    [0.0, 0.0, 1.0],
                    80.0,
                    0.0,
                    DraftCorner::Curvature,
                    true,
                )
                .unwrap(),
            );
            let ref_body = boolean(cut_torus_first, cyl, BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let want = volume(&ref_body);

            let bored = roundtrip(
                extrude_planar_regions(&Plane::XY, std::slice::from_ref(&region), 0.0, 80.0)
                    .unwrap(),
            );
            let got_body = boolean(bored, make_tool(), BooleanOp::Subtract)
                .unwrap_or_else(|e| {
                    panic!(
                        "{label}: {e}: {:?}, {:?}",
                        session::take_failure_code(),
                        session::take_failure_detail()
                    )
                })
                .unwrap();
            // Six box faces, one torus and one cylinder. An upward sweep under 90 degrees
            // ends inside the box and adds its cap in place of the opening on the side.
            // Besides the box's 12 edges and 8 vertices, there are three rim arcs, two
            // circular ends, two arch halves and two seams, meeting at six vertices.
            // The bore-first extrusion uses two semicylinders: one more face, a second
            // vertical seam and one extra split on each bore rim.
            let upward = if axis[1] < 0.0 { e_deg } else { s_deg };
            let cap = usize::from(upward < 90.0);
            for (order, body, counts) in [
                ("bore first", &got_body, [9 + cap, 24, 16]),
                ("torus first", &ref_body, [8 + cap, 21, 14]),
            ] {
                assert!(body.is_manifold_solid().unwrap(), "{label} {order}");
                let chk = body.check(CheckLevel::All).unwrap();
                assert!(chk.is_valid(), "{label} {order}: {}", chk.text);
                assert_eq!(body.counts().unwrap(), counts, "{label} {order}");
                let (record, topology) = body.to_record().unwrap();
                let samples = body.edge_samples(&topology, &fractions).unwrap();
                let mut arch_edges = 0;
                for (edge, points) in record.edges.iter().zip(samples) {
                    let [a, b] = edge.uses.as_slice() else {
                        continue;
                    };
                    let surfaces = (
                        &record.faces[a.face as usize].surface,
                        &record.faces[b.face as usize].surface,
                    );
                    if !matches!(
                        surfaces,
                        (Surface::Cylinder { .. }, Surface::Torus { .. })
                            | (Surface::Torus { .. }, Surface::Cylinder { .. })
                    ) {
                        continue;
                    }
                    arch_edges += 1;
                    assert_eq!(
                        points.len(),
                        fractions.len(),
                        "{label} {order}: arch samples"
                    );
                    for [x, y, z] in points {
                        let bore_gap = (det::hypot(x, y) - 20.0).abs();
                        let ring = det::hypot(x + 40.0, z) - 40.0;
                        let torus_gap = (det::hypot(ring, y) - 20.0).abs();
                        assert!(
                            bore_gap <= tol && torus_gap <= tol,
                            "{label} {order}: arch at ({x}, {y}, {z}) is {bore_gap} mm from the bore and {torus_gap} mm from the torus"
                        );
                        // The rim also lies on both surfaces, but not on the arch factor.
                        assert!(
                            z >= -tol && (x + z * z / 160.0).abs() <= tol,
                            "{label} {order}: ({x}, {y}, {z}) is off the upper arch"
                        );
                    }
                }
                assert_eq!(arch_edges, 2, "{label} {order}: cylinder-torus arch edges");
                for y in [-20.0, 20.0] {
                    assert!(
                        record.vertices.iter().any(|v| {
                            let [x, vy, z] = v.point;
                            x.abs() <= tol && (vy - y).abs() <= tol && z.abs() <= tol
                        }),
                        "{label} {order}: the arch must join the rim at (0, {y}, 0)"
                    );
                }
            }
            let got = volume(&got_body);
            assert!(near(got, want), "{label}: got={got} vs want={want}");
            if (s_deg, e_deg) == (90.0, 90.0) {
                // At each y, t = sqrt(20^2 - y^2), a = 40 - t, b = 40 + t.
                // The torus outside the bore removes the upper half of the section
                // between radii a and b centred at x = -40, left of x = -t:
                // (a sqrt(b^2 - a^2) + b^2 asin(a/b))/2 - pi a^2/4.
                // Integrate over y and subtract that and the bore from 80^3.
                let expected = 379_446.024_500_385_2;
                assert!(near(got, expected), "{label}: got={got} vs {expected}");
            }
        }
    }
}

/// #19255: a pocket of radius 0.145 about (1.85498, 0), 1 mm deep from z = 1 down to the
/// bottom face z = 0 of a 2 mm extrusion of eight cubic Bézier pieces closed at (2, 0). Its
/// floor's rim crosses the last piece at y ≈ -9.37e-3 and y ≈ -6.84e-4, at a sine of 0.027,
/// so each crossing is known along the rim to about 1e-5 / 0.027 = 3.7e-4 (4.5e-4 enclosed):
/// the two crossings and the corner (2, 0) are three points, and taking them for one refused
/// the cut.
///
/// Closed form of the volume removed, over 1 mm: the disc less the lens of it outside the
/// outline, `π r² - lens`. The lens lies between the last piece and the circle from one
/// crossing to the other: Green's theorem about the circle's centre, where the circle's part
/// is `r² Δφ / 2` and the piece's is a quintic. The sliver of the part between the second
/// crossing and the corner, the same integral from there to (2, 0), is 2e-5 thick at most,
/// the sum of the bodies' tolerances (1e-5 each), so its two walls may be taken for one: the
/// volume removed is the closed form, or that and the sliver (6.7e-9), and nothing else.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own construction and closed form
fn a_circular_pocket_near_a_fixed_spline_seam_leaves_one_valid_solid() {
    all_fixes();
    let points = [
        [2.0, 0.0],
        [2.018454036021937, 0.5884855965894988],
        [1.8237297697756447, 0.9528650285834209],
        [1.5099999999999998, 1.14],
        [1.1245443425409294, 1.3699183577399912],
        [0.5594481113967767, 1.3322835718326091],
        [-5.551115123125783e-17, 1.35],
        [-0.559448111396777, 1.367716428167391],
        [-1.1132481030461783, 1.4407840704095545],
        [-1.5099999999999998, 1.1400000000000001],
        [-1.8329239962643173, 0.8951860626879214],
        [-2.0518092043852807, 0.4027086360161276],
        [-2.0000000000000004, 0.0],
        [-1.9497521442357761, -0.3905724030630926],
        [-1.6448795986909825, -0.6967051227908351],
        [-1.31, -0.986],
        [-0.9013187671679307, -1.3390504322508534],
        [-0.44794701968407996, -1.6670236986728975],
        [0.0, -1.6500000000000001],
        [0.44794701968407974, -1.6329763013271028],
        [0.8904693115683888, -1.2709556375592643],
        [1.31, -0.9860000000000001],
        [1.6537698071109102, -0.7525030300283188],
        [1.9821021042245237, -0.5707506943525623],
        [2.0, 0.0],
    ];
    let (r, height) = (0.145, 1.0);
    let c = [1.85498, 0.0];
    // the last piece about the circle's centre
    let last = [21, 22, 23, 24].map(|i: usize| Vec2 {
        x: points[i][0] - c[0],
        y: points[i][1] - c[1],
    });
    let roots = bezier_circle_crossings(&last, [0.0, 0.0], r);
    assert_eq!(roots.len(), 2, "{roots:?}");
    // the area between the circle and the piece from `t0` to `t1`, positive where the circle
    // lies outside the outline
    let between = |t0: f64, t1: f64| {
        let angle = |t: f64| {
            let (p, _) = bezier_at(&last, t);
            det::atan2(p[1], p[0])
        };
        0.5 * r * r * (angle(t1) - angle(t0)) - bezier_green(&last, t0, t1)
    };
    let lens = between(roots[0], roots[1]);
    let sliver = -between(roots[1], 1.0);
    assert!(lens > 3.4e-7 && lens < 3.5e-7, "{lens}");
    assert!(sliver > 6e-9 && sliver < 7e-9, "{sliver}");
    let outline: Vec<Curve> = points
        .windows(4)
        .step_by(3)
        .map(|piece| Curve::Nurbs {
            degree: 3,
            points: piece.iter().map(|p| [p[0], p[1], 0.0, 1.0]).collect(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        })
        .collect();
    let part = extrude(
        &outline,
        [0.0, 0.0, 1.0],
        2.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let before = part.volume(1e-11).unwrap();
    let circle = Curve::Arc {
        center: [c[0], c[1], height],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        // where the app starts its circles, so the seam is away from the corner at (2, 0)
        start: 0.6131,
        end: 0.6131 + TAU,
    };
    let tool = extrude(
        &[circle],
        [0.0, 0.0, -1.0],
        height,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let cut = boolean(part, tool, BooleanOp::Subtract)
        .unwrap_or_else(|e| panic!("{e}: {:?}", session::take_failure_detail()))
        .unwrap();
    assert_eq!(cut.solid_count().unwrap(), 1);
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let removed = before - cut.volume(1e-11).unwrap();
    let least = (PI * r * r - lens) * height;
    let most = least + sliver * height;
    // 1e-9: the two volumes' quadrature, 1e-11 of 18.8 each, and some rounding
    assert!(
        removed >= least - 1e-9 && removed <= most + 1e-9,
        "removed {removed}, closed form {least} to {most}"
    );
}

/// Regression for #30084: cutting a small torus (R=0.2, r=0.056) in half by a plane through
/// its centre that touches it at two points (normal (0.28, 0, 0.96), intersection = two
/// crossing Villarceau circles) must build a valid closed solid of volume pi^2 * R * r^2,
/// matching the same cut at larger scales and non-touching angles.
#[test]
#[allow(clippy::disallowed_methods)] // unit normalization of the test's cutter frame
fn small_torus_cut_by_bitangent_villarceau_plane_builds() {
    all_fixes();
    let cases = [
        (
            "1x touching",
            0.2,
            0.056,
            [0.27999999999999997, 0.0, 0.96],
            0.4,
        ),
        (
            "1x touching reversed normal",
            0.2,
            0.056,
            [-0.27999999999999997, 0.0, -0.96],
            0.4,
        ),
        (
            "1x touching rotated 90 deg",
            0.2,
            0.056,
            [0.0, 0.27999999999999997, 0.96],
            0.4,
        ),
        (
            "0.5x touching",
            0.1,
            0.028,
            [0.27999999999999997, 0.0, 0.96],
            0.2,
        ),
        (
            "1x 0.27",
            0.2,
            0.056,
            [0.27, 0.0, (1.0_f64 - 0.27 * 0.27).sqrt()],
            0.4,
        ),
        (
            "1x 0.29",
            0.2,
            0.056,
            [0.29, 0.0, (1.0_f64 - 0.29 * 0.29).sqrt()],
            0.4,
        ),
        (
            "3x touching",
            0.6,
            0.168,
            [0.27999999999999997, 0.0, 0.96],
            1.2,
        ),
        (
            "10x touching",
            2.0,
            0.56,
            [0.27999999999999997, 0.0, 0.96],
            4.0,
        ),
        (
            "100x touching",
            20.0,
            5.6,
            [0.27999999999999997, 0.0, 0.96],
            40.0,
        ),
        ("1x thick touching", 0.2, 0.12, [0.6, 0.0, 0.8], 0.4),
    ];
    for (label, major, minor, axis, cyl_r) in cases {
        let torus = round_tripped(&solidcore_ops::make_torus([0.0; 3], major, minor).unwrap());
        let ax_len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let n = [axis[0] / ax_len, axis[1] / ax_len, axis[2] / ax_len];
        let reference = if n[0].abs() <= n[1].abs() {
            [0.0, n[2], -n[1]]
        } else {
            [n[2], 0.0, -n[0]]
        };
        let ref_len = (reference[0] * reference[0]
            + reference[1] * reference[1]
            + reference[2] * reference[2])
            .sqrt();
        let reference = [
            reference[0] / ref_len,
            reference[1] / ref_len,
            reference[2] / ref_len,
        ];
        let circle = [Curve::Arc {
            center: [0.0; 3],
            axis: n,
            reference,
            radius: cyl_r,
            start: 0.6131,
            end: 0.6131 + TAU,
        }];
        let cutter =
            round_tripped(&extrude(&circle, n, cyl_r, 0.0, DraftCorner::Curvature, true).unwrap());
        let body = boolean(torus, cutter, BooleanOp::Subtract)
            .unwrap_or_else(|e| {
                panic!(
                    "{label}: boolean failed: {e:?}; detail={:?}",
                    session::take_failure_detail()
                )
            })
            .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
        let check = body.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{label}: check failed: {}", check.text);
        assert_eq!(body.solid_count().unwrap(), 1, "{label}: solid_count");
        let vol = volume(&body);
        let want = PI * PI * major * minor * minor;
        assert!(
            (vol - want).abs() <= 1e-7 * want,
            "{label}: vol {vol:.12} != expected {want:.12} (diff={:.3e})",
            (vol - want).abs()
        );
    }
}

/// A straight-to-arc NURBS wall whose vertical seam at `(10, -5)` meets a tongue's top
/// face edge within tolerance along `y = -5 + dy` splits two vertex images inside the seam
/// proto vertex's absorbed ball. Keeping the closed-loop partner's live vertex definition and
/// combining the two vertex images inside `absorbed_reach` keeps both operands valid across
/// `Union`, `Subtract`, and `Intersect` in either order.
#[test]
fn nurbs_arc_seam_self_loop_inside_absorbed_ball_booleans_validly() {
    all_fixes();
    let r = 4.75_f64;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let cy = -5.0 + r;
    let nurbs_arc = Curve::Nurbs {
        degree: 2,
        points: vec![
            [10.0, -5.0, 0.0, 1.0],
            [10.0 + r, -5.0, 0.0, w],
            [10.0 + r, cy, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    let make_wall = || {
        let profile = vec![
            Curve::Line {
                start: [-5.0, -5.0, 0.0],
                end: [10.0, -5.0, 0.0],
            },
            nurbs_arc.clone(),
            Curve::Line {
                start: [10.0 + r, cy, 0.0],
                end: [10.0 + r, 5.0, 0.0],
            },
            Curve::Line {
                start: [10.0 + r, 5.0, 0.0],
                end: [-5.0, 5.0, 0.0],
            },
            Curve::Line {
                start: [-5.0, 5.0, 0.0],
                end: [-5.0, -5.0, 0.0],
            },
        ];
        extrude(
            &profile,
            [0.0, 0.0, 1.0],
            6.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };

    for dy in [-1.5e-9, -5e-10, 0.0, 5e-10, 1.5e-9, 5e-9] {
        let ys = -5.0 + dy;
        let make_tongue = || {
            let profile = vec![
                Curve::Line {
                    start: [6.0, ys, 0.5],
                    end: [12.4, ys, 0.5],
                },
                Curve::Line {
                    start: [12.4, ys, 0.5],
                    end: [10.0, ys, 2.4],
                },
                Curve::Line {
                    start: [10.0, ys, 2.4],
                    end: [6.0, ys, 2.4],
                },
                Curve::Line {
                    start: [6.0, ys, 2.4],
                    end: [6.0, ys, 0.5],
                },
            ];
            extrude(
                &profile,
                [0.0, 1.0, 0.0],
                3.0,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap()
        };

        let va = volume(&make_wall());
        let vb = volume(&make_tongue());

        let check_valid = |label: &str, res: Option<Body>| -> f64 {
            let body = res.unwrap_or_else(|| panic!("dy={dy:e} {label}: unexpected empty"));
            let chk = body.check(CheckLevel::All).unwrap();
            assert!(chk.is_valid(), "dy={dy:e} {label}: {}", chk.text);
            assert_eq!(body.solid_count().unwrap(), 1, "dy={dy:e} {label}");
            volume(&body)
        };

        let vu_ab = check_valid(
            "Union(A,B)",
            boolean(make_wall(), make_tongue(), BooleanOp::Union).unwrap(),
        );
        let vu_ba = check_valid(
            "Union(B,A)",
            boolean(make_tongue(), make_wall(), BooleanOp::Union).unwrap(),
        );
        let vs_ab = check_valid(
            "Subtract(A,B)",
            boolean(make_wall(), make_tongue(), BooleanOp::Subtract).unwrap(),
        );
        let vs_ba = check_valid(
            "Subtract(B,A)",
            boolean(make_tongue(), make_wall(), BooleanOp::Subtract).unwrap(),
        );
        let vi = check_valid(
            "Intersect(A,B)",
            boolean(make_wall(), make_tongue(), BooleanOp::Intersect).unwrap(),
        );

        assert!(near(vu_ab, vu_ba), "dy={dy:e}: {vu_ab} vs {vu_ba}");
        assert!(near(vu_ab + vi, va + vb), "dy={dy:e}: union conservation");
        assert!(near(vs_ab, va - vi), "dy={dy:e}: sub A-B conservation");
        assert!(near(vs_ba, vb - vi), "dy={dy:e}: sub B-A conservation");
    }
}

/// tangency-labs/solidcraft#29959: a cylinder of radius `R/2` centred at `(R/2 + g, 0, 0)`
/// cutting or intersecting a sphere of radius `R` at the origin (Viviani's curve at `g = 0`)
/// must build as a valid manifold solid across the near-tangent tolerance band on both sides
/// of `g = 0`, at both `R = 10` and `R = 10_000` (and across cylinder seam orientations and
/// rigid rotations).
///
/// Exact Viviani volumes and first-order slope at `g = 0` (by Reynolds transport theorem on
/// the circle `x = (R/2)(1 + cos θ), y = (R/2) sin θ`, where `√(R² - x² - y²) = R|sin(θ/2)|`):
/// - `V(ball) = (4/3) π R³`
/// - `V(ball ∩ cyl) = R³ (2π/3 − 8/9) − (4/3) R² g + O(R g²)` (`1205.506213504` at `R = 10, g = 0`)
/// - `V(ball \ cyl) = R³ (2π/3 + 8/9) + (4/3) R² g + O(R g²)` (`2983.283991282` at `R = 10, g = 0`)
#[test]
fn near_tangent_cylinder_through_sphere_builds_across_tolerance_band() {
    all_fixes();

    // 1. R = 10 full sweep (both default seam 0 and SolidCraft's odd seam angle 0.6131 rad),
    // verifying exact g = 0 Viviani volumes, first-order linear expansion in g, and
    // V(sub) + V(int) = V(ball).
    let r = 10.0_f64;
    let v_ball = (4.0 / 3.0) * PI * r * r * r;
    let v_sub_0 = r * r * r * (2.0 * PI / 3.0 + 8.0 / 9.0);
    let v_int_0 = r * r * r * (2.0 * PI / 3.0 - 8.0 / 9.0);
    let dv_dg = (4.0 / 3.0) * r * r;
    let offsets = [
        -1e-3, -1e-4, -2e-5, -1e-5, 0.0, 1e-6, 1e-5, 2e-5, 5e-5, 1e-4, 1e-3,
    ];
    for seam_rad in [0.0_f64, 0.6131_f64] {
        for &g in &offsets {
            let make_pair = || {
                let ball = make_sphere([0.0, 0.0, 0.0], r).unwrap();
                let cyl =
                    solidcore_ops::make_cylinder([0.5 * r + g, 0.0, -1.5 * r], 0.5 * r, 3.0 * r)
                        .unwrap();
                if seam_rad != 0.0 {
                    let xfm = solidcore_ops::affine::rotation(
                        [0.5 * r + g, 0.0, 0.0],
                        [0.0, 0.0, 1.0],
                        seam_rad,
                    )
                    .unwrap();
                    cyl.transform(&xfm).unwrap();
                }
                (ball, cyl)
            };

            let (b_sub, c_sub) = make_pair();
            let sub = boolean(b_sub, c_sub, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("R=10 seam={seam_rad} g={g:+.1e} sub err: {e:?}"))
                .expect("non-empty subtract");
            let chk_sub = sub.check(CheckLevel::All).unwrap();
            assert_eq!(
                chk_sub.failures, 0,
                "R=10 seam={seam_rad} g={g:+.1e} sub failed check:\n{}",
                chk_sub.text
            );
            assert!(
                sub.is_manifold_solid().unwrap(),
                "R=10 seam={seam_rad} g={g:+.1e} sub not manifold"
            );
            let v_sub = sub.volume(1e-6).unwrap();

            let (b_int, c_int) = make_pair();
            let inter = boolean(b_int, c_int, BooleanOp::Intersect)
                .unwrap_or_else(|e| panic!("R=10 seam={seam_rad} g={g:+.1e} int err: {e:?}"))
                .expect("non-empty intersect");
            let chk_int = inter.check(CheckLevel::All).unwrap();
            assert_eq!(
                chk_int.failures, 0,
                "R=10 seam={seam_rad} g={g:+.1e} int failed check:\n{}",
                chk_int.text
            );
            assert!(
                inter.is_manifold_solid().unwrap(),
                "R=10 seam={seam_rad} g={g:+.1e} int not manifold"
            );
            let v_int = inter.volume(1e-6).unwrap();

            assert!(
                (v_sub + v_int - v_ball).abs() < 1e-2,
                "R=10 seam={seam_rad} g={g:+.1e}: V(sub)+V(int)={} != V(ball)={v_ball}",
                v_sub + v_int
            );
            let exp_sub = v_sub_0 + dv_dg * g;
            let exp_int = v_int_0 - dv_dg * g;
            let tol = if g == 0.0 { 1e-4 } else { 5e-3 };
            assert!(
                (v_sub - exp_sub).abs() < tol,
                "R=10 seam={seam_rad} g={g:+.1e} sub vol {v_sub} != {exp_sub} (tol {tol})"
            );
            assert!(
                (v_int - exp_int).abs() < tol,
                "R=10 seam={seam_rad} g={g:+.1e} int vol {v_int} != {exp_int} (tol {tol})"
            );
        }
    }

    // 2. Rigid rotation control at R = 10 across the near-tangent band.
    let rot = solidcore_ops::affine::rotation([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 37.0 * PI / 180.0)
        .unwrap();
    for g in [-1e-5, 1e-6, 1e-5, 2e-5] {
        for op in [BooleanOp::Subtract, BooleanOp::Intersect] {
            let ball = make_sphere([0.0, 0.0, 0.0], r).unwrap();
            let cyl = solidcore_ops::make_cylinder([0.5 * r + g, 0.0, -1.5 * r], 0.5 * r, 3.0 * r)
                .unwrap();
            ball.transform(&rot).unwrap();
            cyl.transform(&rot).unwrap();
            let res = boolean(ball, cyl, op).unwrap().unwrap();
            let chk = res.check(CheckLevel::All).unwrap();
            assert_eq!(
                chk.failures, 0,
                "R=10 rot37 g={g:+.1e} {op:?} failed:\n{}",
                chk.text
            );
            assert!(res.is_manifold_solid().unwrap());
        }
    }

    // 3. Large scale R = 10_000 (SolidCraft's odd cylinder seam 0.6131 rad) across the
    // near-tangent band [-2e-5, +2e-5].
    let r_big = 10_000.0_f64;
    let v_big_ball = (4.0 / 3.0) * PI * r_big * r_big * r_big;
    for g in [-2e-5, -1e-5, 0.0, 1e-6, 1e-5, 2e-5] {
        let make_big = || {
            let ball = make_sphere([0.0, 0.0, 0.0], r_big).unwrap();
            let cyl = solidcore_ops::make_cylinder(
                [0.5 * r_big + g, 0.0, -1.5 * r_big],
                0.5 * r_big,
                3.0 * r_big,
            )
            .unwrap();
            let xfm = solidcore_ops::affine::rotation(
                [0.5 * r_big + g, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                0.6131_f64,
            )
            .unwrap();
            cyl.transform(&xfm).unwrap();
            (ball, cyl)
        };
        let (b_sub, c_sub) = make_big();
        let sub = boolean(b_sub, c_sub, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("R=10000 g={g:+.1e} sub err: {e:?}"))
            .expect("non-empty subtract");
        let chk_sub = sub.check(CheckLevel::All).unwrap();
        assert_eq!(
            chk_sub.failures, 0,
            "R=10000 g={g:+.1e} sub failed check:\n{}",
            chk_sub.text
        );
        assert!(sub.is_manifold_solid().unwrap());
        let v_sub = sub.volume(1e-6).unwrap();

        let (b_int, c_int) = make_big();
        let inter = boolean(b_int, c_int, BooleanOp::Intersect)
            .unwrap_or_else(|e| panic!("R=10000 g={g:+.1e} int err: {e:?}"))
            .expect("non-empty intersect");
        let chk_int = inter.check(CheckLevel::All).unwrap();
        assert_eq!(
            chk_int.failures, 0,
            "R=10000 g={g:+.1e} int failed check:\n{}",
            chk_int.text
        );
        assert!(inter.is_manifold_solid().unwrap());
        let v_int = inter.volume(1e-6).unwrap();

        assert!(
            ((v_sub + v_int - v_big_ball) / v_big_ball).abs() < 1e-4,
            "R=10000 g={g:+.1e}: V(sub)+V(int)={} vs V(ball)={v_big_ball}",
            v_sub + v_int
        );
    }
}

/// Regression for #30533: subtracting a box from a body reloaded via `.smb` (`to_smb` /
/// `from_smb`) must produce the same valid, copyable, measurable solid as subtracting from
/// the original body, never returning `Ok` with a dangling edge reference.
#[test]
#[allow(clippy::disallowed_methods)] // the test's section arc angles
fn cut_after_smb_roundtrip_preserves_valid_topology() {
    use solidcore::kernel::UpstreamFixes;
    use solidcore_ops::sweep::loft;

    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let side_profile = {
        let (x, l, t, r) = (-12.0, 7.6, 1.5, 1.1);
        let arc = |y: f64, start: f64| Curve::Arc {
            center: [x, y, 0.0],
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, 1.0, 0.0],
            radius: r,
            start,
            end: start + PI,
        };
        vec![
            line([x, 0.0, -t], [x, l, -t]),
            line([x, l, -t], [x, l, -r]),
            arc(l, -PI / 2.0),
            line([x, l, r], [x, l, t]),
            line([x, l, t], [x, 0.0, t]),
            line([x, 0.0, t], [x, 0.0, r]),
            arc(0.0, PI / 2.0),
            line([x, 0.0, -r], [x, 0.0, -t]),
        ]
    };
    let section = |xa: f64, xb: f64, y: f64| {
        let (apex, shoulder, bottom, bev) = (1.48, 1.18, -1.48, 0.15);
        let (ax, bx) = (xa + bev, xb - bev);
        let half = (bx - ax) / 2.0;
        let sag = apex - shoulder;
        let radius = (half * half + sag * sag) / (2.0 * sag);
        let cz = apex - radius;
        let a0 = det::atan2(shoulder - cz, half);
        vec![
            Curve::Arc {
                center: [(ax + bx) / 2.0, y, cz],
                axis: [0.0, -1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
                radius,
                start: a0,
                end: PI - a0,
            },
            line([ax, y, shoulder], [xa, y, shoulder - bev]),
            line([xa, y, shoulder - bev], [xa, y, bottom]),
            line([xa, y, bottom], [xb, y, bottom]),
            line([xb, y, bottom], [xb, y, shoulder - bev]),
            line([xb, y, shoulder - bev], [bx, y, shoulder]),
        ]
    };

    // Build slab with swept B-spline round ends (without `linear_sweep_arc_is_cylinder`).
    session::set_thread_fixes(
        UpstreamFixes::NAMES
            .iter()
            .copied()
            .filter(|&n| n != "linear_sweep_arc_is_cylinder"),
    )
    .unwrap();
    let slab = extrude(
        &side_profile,
        [1.0, 0.0, 0.0],
        24.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let taper = loft(
        &[section(3.55, 10.07, -1.4), section(3.36, 9.53, 9.0)],
        1,
        true,
    )
    .unwrap();
    let body = boolean(slab, taper, BooleanOp::Intersect).unwrap().unwrap();

    all_fixes();
    let top = || make_box([-13.0, -15.0, 1.02], [26.0, 30.0, 6.0]).unwrap();
    let orig_cut = boolean(body.copy().unwrap(), top(), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let orig_vol = volume(&orig_cut);
    assert!(orig_cut.check(CheckLevel::All).unwrap().is_valid());

    for ascii in [false, true] {
        let reloaded = Body::from_smb(body.to_smb(ascii).unwrap(), ascii).unwrap();
        let cut = boolean(reloaded, top(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let vol = cut
            .volume(1e-9)
            .unwrap_or_else(|e| panic!("ascii={ascii}: volume failed: {e:?}"));
        assert!(
            near(vol, orig_vol),
            "ascii={ascii}: volume {vol} != orig {orig_vol}"
        );
        let _ = cut
            .copy()
            .unwrap_or_else(|e| panic!("ascii={ascii}: copy failed: {e:?}"));
        let chk = cut
            .check(CheckLevel::All)
            .unwrap_or_else(|e| panic!("ascii={ascii}: check failed: {e:?}"));
        assert!(chk.is_valid(), "ascii={ascii}: {}", chk.text);
        let _ = cut
            .to_record()
            .unwrap_or_else(|e| panic!("ascii={ascii}: to_record failed: {e:?}"));
    }
}

/// Regression for #30534: subtracting a straight prism whose sloping bottom crosses a twisted
/// ruled loft face and meets it at the wedge's top corner line must produce a valid solid
/// without `SmBSplineCurve::Test #15 Bad Repeated CPts`.
#[test]
fn prism_cut_across_twisted_ruled_face_builds_valid_solid() {
    use solidcore_ops::sweep::loft;

    all_fixes();
    let section = |x: f64, yz: &[[f64; 2]]| -> Vec<Curve> {
        let n = yz.len();
        (0..n)
            .map(|i| Curve::Line {
                start: [x, yz[i][0], yz[i][1]],
                end: [x, yz[(i + 1) % n][0], yz[(i + 1) % n][1]],
            })
            .collect()
    };
    let ruled = |a: &[[f64; 2]], b: &[[f64; 2]], x0: f64, x1: f64| -> Body {
        loft(&[section(x0, a), section(x1, b)], 1, true).unwrap()
    };

    let block = make_box([-100.0, -125.0, -15.0], [200.0, 250.0, 30.0]).unwrap();
    let wedge = ruled(
        &[[-125.0, 15.0], [-125.0, -10.0], [-31.25, 15.0]],
        &[[-125.0, 15.0], [-125.0, 10.0], [-31.25, 15.0]],
        -125.0,
        -12.5,
    );
    let cut = boolean(block, wedge, BooleanOp::Subtract).unwrap().unwrap();
    let ramp_section = [
        [-125.0, 30.0],
        [-125.0, 5.0],
        [-31.25, 15.0],
        [-31.25, 30.0],
    ];
    let ramp = ruled(&ramp_section, &ramp_section, -250.0, 250.0);
    let result = boolean(cut, ramp, BooleanOp::Subtract).unwrap().unwrap();

    let vol = result.volume(1e-9).unwrap();
    let want = 1_391_560.872_4;
    assert!(
        (vol - want).abs() <= 1e-3,
        "volume {vol:.6} != expected {want:.6}"
    );
    let chk = result.check(CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "single-wedge check failed:\n{}", chk.text);
    assert!(result.is_manifold_solid().unwrap());

    // Second symmetric wedge from the opposite end (x from 125 to 12.5) before the ramp.
    let block2 = make_box([-100.0, -125.0, -15.0], [200.0, 250.0, 30.0]).unwrap();
    let wedge_l = ruled(
        &[[-125.0, 15.0], [-125.0, -10.0], [-31.25, 15.0]],
        &[[-125.0, 15.0], [-125.0, 10.0], [-31.25, 15.0]],
        -125.0,
        -12.5,
    );
    let wedge_r = ruled(
        &[[-125.0, 15.0], [-125.0, 10.0], [-31.25, 15.0]],
        &[[-125.0, 15.0], [-125.0, -10.0], [-31.25, 15.0]],
        12.5,
        125.0,
    );
    let cut_both = boolean(
        boolean(block2, wedge_l, BooleanOp::Subtract)
            .unwrap()
            .unwrap(),
        wedge_r,
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let ramp2 = ruled(&ramp_section, &ramp_section, -250.0, 250.0);
    let result_both = boolean(cut_both, ramp2, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let vol_both = result_both.volume(1e-9).unwrap();
    let want_both = 1_376_871.744_8;
    assert!(
        (vol_both - want_both).abs() <= 1e-2,
        "double-wedge volume {vol_both:.6} != expected {want_both:.6}"
    );
    let chk_both = result_both.check(CheckLevel::All).unwrap();
    assert!(
        chk_both.is_valid(),
        "double-wedge check failed:\n{}",
        chk_both.text
    );
    assert!(result_both.is_manifold_solid().unwrap());
}

/// Exact area of the intersection of a disk of radius `r` centred at `(0, 0)` with the
/// axis-aligned rectangle `[x0, x1] x [y0, y1]`.
#[allow(clippy::disallowed_methods)] // test oracle, not ops computing geometry
fn disk_rect_intersection_area(r: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> f64 {
    if !(r > 0.0 && x0 < x1 && y0 < y1) {
        return 0.0;
    }
    let y_lo = y0.max(-r);
    let y_hi = y1.min(r);
    if y_lo >= y_hi {
        return 0.0;
    }
    let mut ys = Vec::with_capacity(6);
    ys.push(y_lo);
    ys.push(y_hi);
    for c in [x0, x1] {
        if c.abs() < r {
            let y = (r * r - c * c).sqrt();
            for cand in [-y, y] {
                if cand > y_lo && cand < y_hi {
                    ys.push(cand);
                }
            }
        }
    }
    ys.sort_by(f64::total_cmp);
    let r2 = r * r;
    let anti = |y: f64| {
        let clamped = (y / r).clamp(-1.0, 1.0);
        0.5 * (y * (r2 - y * y).max(0.0).sqrt() + r2 * det::asin(clamped))
    };
    let mut area = 0.0;
    for w in ys.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b - a <= 1e-15 {
            continue;
        }
        let m = 0.5 * (a + b);
        let wm = (r2 - m * m).max(0.0).sqrt();
        let hi_val = x1.min(wm);
        let lo_val = x0.max(-wm);
        if hi_val <= lo_val {
            continue;
        }
        let int_hi = if x1 < wm {
            x1 * (b - a)
        } else {
            anti(b) - anti(a)
        };
        let int_lo = if x0 > -wm {
            x0 * (b - a)
        } else {
            -(anti(b) - anti(a))
        };
        area += int_hi - int_lo;
    }
    area
}

/// #30927: boolean union, difference, and intersection when a torus's flat top or bottom
/// circle touches a box edge (quartic boundary tangency on `x = 0`, plus intersection
/// kept-region void recheck) or a perpendicular cylinder's extreme generator (torus-cylinder
/// tacnode). Both native and record-round-tripped operands, in both operand orders, must
/// produce valid solids matching the independently integrated horizontal-slice volumes.
#[test]
#[allow(clippy::disallowed_methods)] // test oracle, not ops computing geometry
fn torus_flat_circle_tangency_with_box_edge_and_cylinder_generator() {
    use solidcore_ops::make_torus;
    all_fixes();

    let rt = |b: Body| {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };
    let torus_vol = |major: f64, minor: f64| 2.0 * PI * PI * major * minor * minor;

    // --- Case 1: Box [0, 30] x [0, 20] x [15, 25] + Torus (10, 15, 22.5), R=10, r=2.5 ---
    // Torus top circle at z = 25 touches box edge (x = 0, z = 25) at (0, 15, 25).
    let v_box = 30.0 * 20.0 * 10.0;
    let v_t1 = torus_vol(10.0, 2.5);
    // Horizontal slice at z = 22.5 + 2.5 * sin(theta), dz = 2.5 * cos(theta) dtheta.
    let v_inter_1 = simpson(
        |theta| {
            let c = det::cos(theta);
            let w = 2.5 * c;
            let area = disk_rect_intersection_area(10.0 + w, -10.0, 20.0, -15.0, 5.0)
                - disk_rect_intersection_area(10.0 - w, -10.0, 20.0, -15.0, 5.0);
            area * 2.5 * c
        },
        -0.5 * PI,
        0.5 * PI,
        2000,
    );

    let rect = [
        Curve::Line {
            start: [0.0, 0.0, 15.0],
            end: [30.0, 0.0, 15.0],
        },
        Curve::Line {
            start: [30.0, 0.0, 15.0],
            end: [30.0, 20.0, 15.0],
        },
        Curve::Line {
            start: [30.0, 20.0, 15.0],
            end: [0.0, 20.0, 15.0],
        },
        Curve::Line {
            start: [0.0, 20.0, 15.0],
            end: [0.0, 0.0, 15.0],
        },
    ];
    let mk_box1 = |use_rt: bool| {
        let b = extrude(
            &rect,
            [0.0, 0.0, 1.0],
            10.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        if use_rt {
            rt(b)
        } else {
            b
        }
    };
    let mk_torus1 = |use_rt: bool| {
        let t = make_torus([10.0, 15.0, 22.5], 10.0, 2.5).unwrap();
        if use_rt {
            rt(t)
        } else {
            t
        }
    };

    for (tag, use_rt) in [("case1 native", false), ("case1 round-trip", true)] {
        for (op_name, op, swap, want_vol, expect_manifold) in [
            (
                "box U torus",
                BooleanOp::Union,
                false,
                v_box + v_t1 - v_inter_1,
                true,
            ),
            (
                "box - torus",
                BooleanOp::Subtract,
                false,
                v_box - v_inter_1,
                false,
            ),
            ("box ∩ torus", BooleanOp::Intersect, false, v_inter_1, true),
            (
                "torus U box",
                BooleanOp::Union,
                true,
                v_box + v_t1 - v_inter_1,
                true,
            ),
            (
                "torus - box",
                BooleanOp::Subtract,
                true,
                v_t1 - v_inter_1,
                true,
            ),
            ("torus ∩ box", BooleanOp::Intersect, true, v_inter_1, true),
        ] {
            let (a, b) = if swap {
                (mk_torus1(use_rt), mk_box1(use_rt))
            } else {
                (mk_box1(use_rt), mk_torus1(use_rt))
            };
            let res = boolean(a, b, op)
                .unwrap_or_else(|e| panic!("{tag} {op_name} failed: {e}"))
                .unwrap_or_else(|| panic!("{tag} {op_name} returned empty"));
            let chk = res.check(CheckLevel::All).unwrap();
            assert!(chk.is_valid(), "{tag} {op_name} invalid:\n{}", chk.text);
            if expect_manifold {
                assert!(
                    res.is_manifold_solid().unwrap(),
                    "{tag} {op_name} not manifold"
                );
            }
            let vol = volume(&res);
            assert!(
                (vol - want_vol).abs() <= 1e-4 * want_vol.max(1.0),
                "{tag} {op_name}: vol={vol:.6} != oracle={want_vol:.6}"
            );
        }
    }

    // --- Case 2: Torus (30, 12.5, 15), R=12.5, r=2.5 + Cylinder X from (17.5, 0, 20), r=7.5, h=22.5 ---
    // Torus bottom circle at z = 12.5 touches cylinder lowest generator at (30, 0, 12.5).
    let v_t2 = torus_vol(12.5, 2.5);
    let v_cyl2 = PI * 7.5 * 7.5 * 22.5;
    let v_inter_2 = simpson(
        |theta| {
            let s = det::sin(theta);
            let c = det::cos(theta);
            let z = 15.0 + 2.5 * s;
            let hy = (7.5 * 7.5 - (z - 20.0) * (z - 20.0)).max(0.0).sqrt();
            let w = 2.5 * c;
            let area = disk_rect_intersection_area(12.5 + w, -12.5, 10.0, -12.5 - hy, -12.5 + hy)
                - disk_rect_intersection_area(12.5 - w, -12.5, 10.0, -12.5 - hy, -12.5 + hy);
            area * 2.5 * c
        },
        -0.5 * PI,
        0.5 * PI,
        2000,
    );

    let circle = Curve::Arc {
        center: [17.5, 0.0, 20.0],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius: 7.5,
        start: 0.6131,
        end: 0.6131 + TAU,
    };
    let mk_torus2 = |use_rt: bool| {
        let t = make_torus([30.0, 12.5, 15.0], 12.5, 2.5).unwrap();
        if use_rt {
            rt(t)
        } else {
            t
        }
    };
    let mk_cyl2 = |use_rt: bool| {
        let c = extrude(
            std::slice::from_ref(&circle),
            [1.0, 0.0, 0.0],
            22.5,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        if use_rt {
            rt(c)
        } else {
            c
        }
    };

    for (tag, use_rt) in [("case2 native", false), ("case2 round-trip", true)] {
        for (op_name, op, swap, want_vol) in [
            (
                "torus U cyl",
                BooleanOp::Union,
                false,
                v_t2 + v_cyl2 - v_inter_2,
            ),
            ("torus - cyl", BooleanOp::Subtract, false, v_t2 - v_inter_2),
            ("torus ∩ cyl", BooleanOp::Intersect, false, v_inter_2),
            (
                "cyl U torus",
                BooleanOp::Union,
                true,
                v_t2 + v_cyl2 - v_inter_2,
            ),
            ("cyl - torus", BooleanOp::Subtract, true, v_cyl2 - v_inter_2),
            ("cyl ∩ torus", BooleanOp::Intersect, true, v_inter_2),
        ] {
            let (a, b) = if swap {
                (mk_cyl2(use_rt), mk_torus2(use_rt))
            } else {
                (mk_torus2(use_rt), mk_cyl2(use_rt))
            };
            let res = boolean(a, b, op)
                .unwrap_or_else(|e| panic!("{tag} {op_name} failed: {e}"))
                .unwrap_or_else(|| panic!("{tag} {op_name} returned empty"));
            let chk = res.check(CheckLevel::All).unwrap();
            assert!(chk.is_valid(), "{tag} {op_name} invalid:\n{}", chk.text);
            assert!(
                res.is_manifold_solid().unwrap(),
                "{tag} {op_name} not manifold"
            );
            let vol = volume(&res);
            assert!(
                (vol - want_vol).abs() <= 1e-4 * want_vol.max(1.0),
                "{tag} {op_name}: vol={vol:.6} != oracle={want_vol:.6}"
            );
        }
    }
}

/// The hub of tangency-labs/solidcraft#4280 cut by its groove: the hub revolved about z from a
/// flat ring (z = 0, r 50 to 60) that runs tangent into an arc of radius 50 about (50, 0, 50),
/// and the groove a tube of radius 2 swept along a lead-in line, that arc and the ring. The
/// tube's profile circle starts on +y, square to the path's plane, so the seam of every wall of
/// the tube lies along the hub's surface: in the ring's plane along the ring. Where the ring
/// ends at r 50, the groove's edge on the ring runs 1.6e-5 beside the seam of the tube's torus
/// wall, within the tolerance, and the seam test refused the cut (test 36, "Face Near missing
/// Seam"). The same tube from two half circles, its walls split along +y and -y where the seam
/// was, has no seam there: both cuts take out the same material, so they have the same volume,
/// and the cut and the hub's common part with the tube make up the hub.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operands and checks, not ops computing geometry
fn a_groove_whose_tube_seam_lies_along_a_flat_ring_is_cut() {
    use solidcore_ops::sweep::{sweep_placed, SweepFrame};
    all_fixes();
    let p = |x: f64, z: f64| [x, 0.0, z];
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    // about (50, 0, 50), its angles rising: about -y the point at angle t is
    // (50 + 50 cos t, 0, 50 + 50 sin t), about +y (50 + 50 cos t, 0, 50 - 50 sin t)
    let arc = |down: bool, start: f64, end: f64| Curve::Arc {
        center: p(50.0, 50.0),
        axis: [0.0, if down { -1.0 } else { 1.0 }, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 50.0,
        start,
        end,
    };
    // (10, 20) on the arc: (-40, -30) from its centre
    let top = det::atan2(-30.0, -40.0);
    let hub = || {
        let section = [
            line(p(0.0, -10.0), p(60.0, -10.0)),
            line(p(60.0, -10.0), p(60.0, 0.0)),
            line(p(60.0, 0.0), p(50.0, 0.0)),
            arc(false, PI / 2.0, -top),
            line(p(10.0, 20.0), p(0.0, 20.0)),
            line(p(0.0, 20.0), p(0.0, -10.0)),
        ];
        revolve(&section, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap()
    };
    // the lead-in comes down along the arc's tangent at (10, 20), (0.6, 0, -0.8)
    let path = [
        line(p(7.0, 24.0), p(10.0, 20.0)),
        arc(true, top, -PI / 2.0),
        line(p(50.0, 0.0), p(66.0, 0.0)),
    ];
    let circle = |start: f64, end: f64| Curve::Arc {
        center: p(7.0, 24.0),
        axis: [0.6, 0.0, -0.8],
        reference: [0.0, 1.0, 0.0],
        radius: 2.0,
        start,
        end,
    };
    let tube = |profile: &[Curve]| {
        sweep_placed(profile, &path, SweepFrame::Follow, true)
            .unwrap()
            .0
    };
    let whole = [circle(0.0, TAU)];
    let halves = [circle(0.0, PI), circle(PI, TAU)];
    let cut = boolean(hub(), tube(&whole), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let split = boolean(hub(), tube(&halves), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert!(split.check(CheckLevel::All).unwrap().is_valid());
    let common = boolean(hub(), tube(&whole), BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let (v, v_split, v_common, v_hub) = (
        volume(&cut),
        volume(&split),
        volume(&common),
        volume(&hub()),
    );
    assert!(
        near(v, v_split),
        "the cut {v}, the cut by the split tube {v_split}"
    );
    assert!(
        near(v + v_common, v_hub),
        "the cut {v} and the common part {v_common}: the hub {v_hub}"
    );
    // The hub by Pappus: 2π times the integral of x over its section. Below z = 0 a 60 × 10
    // block, 10 · 60² / 2; above it x runs to X(z) = 50 - s, with u = z - 50 from -50 to -30
    // and s = sqrt(2500 - u²), so X² = 5000 - u² - 100 s, whose integral over u is
    // 5000 · 20 - (50³ - 30³) / 3 - 100 · [u s / 2 + 1250 asin(u / 50)] from -50 to -30.
    let s_int = (-30.0 * 40.0 / 2.0 + 1250.0 * det::asin(-0.6)) - 1250.0 * det::asin(-1.0);
    let x2_int = 5000.0 * 20.0 - (125_000.0 - 27_000.0) / 3.0 - 100.0 * s_int;
    let want_hub = TAU * (10.0 * 60.0 * 60.0 / 2.0 + x2_int / 2.0);
    assert!(
        (v_hub - want_hub).abs() <= 1e-6 * want_hub,
        "the hub {v_hub}, by Pappus {want_hub}"
    );
    // The common part lies inside the tube, of volume 4π times its path's length: the lead-in
    // of 5, the arc of 50 from `top` to -π/2 and the ring's line of 16.
    let tube_volume = PI * 4.0 * (5.0 + 50.0 * (-PI / 2.0 - top) + 16.0);
    assert!(
        v_common > 0.0 && v_common < tube_volume,
        "the common part {v_common}, the tube {tube_volume}"
    );
}

/// #30924: Cylinder A (r = 5, h = 20, Z, base (0, 0, -10)) cut by Torus B (centre (5, 0, 0),
/// major 7.5, minor 2.5), whose outer equator touches A's wall internally at (-5, 0, 0). The
/// intersection forms a figure-eight of two closed loops meeting tangentially at (-5, 0, 0);
/// `boolean_post_process` previously classified that pinch vertex as topological and half-joined
/// the two closed edges before `squeeze_edge` refused with `ClosedEdge`.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form numerical oracle in test
fn cylinder_cut_by_internally_tangent_torus_satisfies_volume_identities() {
    use solidcore_ops::{make_cylinder, make_torus};
    use std::f64::consts::FRAC_PI_2;

    // Exact analytic volumes:
    //   V(A) = pi * 5^2 * 20
    //   V(B) = 2 * pi^2 * 7.5 * 2.5^2
    // Exact 1D smooth integral for V(A cap B) in polar coordinates (rho, psi) about (5, 0):
    //   x^2 + y^2 <= 25 <=> cos(psi) <= -rho / 10, arc angle = 2 * arccos(rho / 10),
    //   torus height = 2 * sqrt(2.5^2 - (rho - 7.5)^2), rho = 7.5 + 2.5 * sin(theta).
    let v_a = PI * 25.0 * 20.0;
    let v_b = 2.0 * PI * PI * 7.5 * 6.25;
    let n = 20_000usize;
    let dtheta = PI / n as f64;
    let v_inter_exact: f64 = (0..n)
        .map(|i| {
            let theta = -FRAC_PI_2 + (i as f64 + 0.5) * dtheta;
            let rho = 7.5 + 2.5 * theta.sin();
            let c = 2.5 * theta.cos();
            4.0 * c * c * (rho / 10.0).acos() * rho * dtheta
        })
        .sum();
    let v_cut_exact = v_a - v_inter_exact;
    let v_union_exact = v_a + v_b - v_inter_exact;

    for fixes_on in [false, true] {
        if fixes_on {
            all_fixes();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        let make_a = || make_cylinder([0.0, 0.0, -10.0], 5.0, 20.0).unwrap();
        let make_b = || make_torus([5.0, 0.0, 0.0], 7.5, 2.5).unwrap();

        let cut = boolean(make_a(), make_b(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let inter = boolean(make_a(), make_b(), BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let uni = boolean(make_a(), make_b(), BooleanOp::Union)
            .unwrap()
            .unwrap();

        for (label, body) in [("cut", &cut), ("intersect", &inter), ("union", &uni)] {
            assert!(
                body.is_manifold_solid().unwrap(),
                "fixes={fixes_on} {label}: not a manifold solid"
            );
            let chk = body.check(CheckLevel::All).unwrap();
            assert!(
                chk.is_valid(),
                "fixes={fixes_on} {label}: CheckLevel::All failed:\n{}",
                chk.text
            );
        }

        let v_cut = cut.volume(1e-6).unwrap();
        let v_inter = inter.volume(1e-6).unwrap();
        let v_uni = uni.volume(1e-6).unwrap();

        assert!(
            (v_cut - v_cut_exact).abs() < 1e-3,
            "fixes={fixes_on}: V(A-B)={v_cut:.6} vs exact {v_cut_exact:.6}"
        );
        assert!(
            (v_inter - v_inter_exact).abs() < 1e-3,
            "fixes={fixes_on}: V(A∩B)={v_inter:.6} vs exact {v_inter_exact:.6}"
        );
        assert!(
            (v_uni - v_union_exact).abs() < 1e-3,
            "fixes={fixes_on}: V(A∪B)={v_uni:.6} vs exact {v_union_exact:.6}"
        );
        assert!(
            ((v_cut + v_inter) - v_a).abs() < 1e-3,
            "fixes={fixes_on}: V(A-B)+V(A∩B) != V(A)"
        );
        assert!(
            ((v_uni + v_inter) - (v_a + v_b)).abs() < 1e-3,
            "fixes={fixes_on}: V(A∪B)+V(A∩B) != V(A)+V(B)"
        );
    }
}

/// #30925: Cylinder A (r = 2.5, h = 27.5, axis Y, base (5, 0, 10)) cut by Torus B (centre
/// (15, 10, 7.5), major 10, minor 5), whose top circle touches A's top generatrix at (5, 10, 12.5).
/// The cut splits A into two solid pieces touching at (5, 10, 12.5); previously, the stepped
/// radial-sector check on a short near-tangent edge along the grazing neck placed one torus cut
/// face into the infinite region, inverting that piece and failing `Bad Infinite Region`.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form numerical oracle in test
fn cylinder_cut_by_top_tangent_torus_satisfies_volume_identities() {
    use solidcore_ops::make_torus;
    use std::f64::consts::FRAC_PI_2;

    // Exact analytic volumes:
    //   V(A) = pi * 2.5^2 * 27.5
    //   V(B) = 2 * pi^2 * 10 * 5^2
    // Exact 1D slice integral for V(A cap B): substitute z = 10 + 2.5 * sin(alpha),
    // alpha in [-pi/2, pi/2]; for each z-slice the intersection of the cylinder chord
    // dx = 15 - x in [10 - w, 10 + w] (w = 2.5 * cos(alpha)), dy = y - 10 in [-10, 17.5]
    // with the torus annulus r_lo <= sqrt(dx^2 + dy^2) <= r_hi (10 +- sqrt(25 - (z - 7.5)^2))
    // has closed-form area via int sqrt(R^2 - x^2) dx.
    let cap_area = |r: f64, x_lo: f64, x_hi: f64, y_max: f64| -> f64 {
        let x_hi = x_hi.min(r);
        if r <= 0.0 || x_lo >= x_hi {
            return 0.0;
        }
        let x_flat = (r * r - y_max * y_max).max(0.0).sqrt();
        let mut area = 0.0;
        if x_lo < x_flat {
            area += (x_hi.min(x_flat) - x_lo) * y_max;
        }
        let lo = x_lo.max(x_flat);
        if lo < x_hi {
            let antideriv = |x: f64| {
                let xc = x.clamp(-r, r);
                0.5 * (xc * (r * r - xc * xc).max(0.0).sqrt() + r * r * (xc / r).asin())
            };
            area += antideriv(x_hi) - antideriv(lo);
        }
        area
    };

    let v_a = PI * 2.5 * 2.5 * 27.5;
    let v_b = 2.0 * PI * PI * 10.0 * 25.0;
    let n = 4_000usize;
    let da = PI / n as f64;
    let v_inter_exact: f64 = (0..n)
        .map(|i| {
            let a = -FRAC_PI_2 + (i as f64 + 0.5) * da;
            let ca = a.cos();
            let z = 10.0 + 2.5 * a.sin();
            let dz = z - 7.5;
            let hr = (25.0 - dz * dz).max(0.0).sqrt();
            let (r_lo, r_hi) = (10.0 - hr, 10.0 + hr);
            let w = 2.5 * ca;
            let (dx_lo, dx_hi) = (10.0 - w, 10.0 + w);
            let slice = cap_area(r_hi, dx_lo, dx_hi, 10.0) - cap_area(r_lo, dx_lo, dx_hi, 10.0)
                + cap_area(r_hi, dx_lo, dx_hi, 17.5)
                - cap_area(r_lo, dx_lo, dx_hi, 17.5);
            slice * (2.5 * ca) * da
        })
        .sum();
    let v_cut_exact = v_a - v_inter_exact;
    let v_union_exact = v_a + v_b - v_inter_exact;

    for fixes_on in [false, true] {
        if fixes_on {
            all_fixes();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        for seam in [0.6131_f64, 0.0_f64] {
            let circle = Curve::Arc {
                center: [5.0, 0.0, 10.0],
                axis: [0.0, 1.0, 0.0],
                reference: [-1.0, 0.0, 0.0],
                radius: 2.5,
                start: seam,
                end: seam + TAU,
            };
            let make_a = || {
                extrude(
                    std::slice::from_ref(&circle),
                    [0.0, 1.0, 0.0],
                    27.5,
                    0.0,
                    DraftCorner::default(),
                    true,
                )
                .unwrap()
            };
            let make_b = || make_torus([15.0, 10.0, 7.5], 10.0, 5.0).unwrap();

            let cut = boolean(make_a(), make_b(), BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let inter = boolean(make_a(), make_b(), BooleanOp::Intersect)
                .unwrap()
                .unwrap();
            let uni = boolean(make_a(), make_b(), BooleanOp::Union)
                .unwrap()
                .unwrap();

            for (label, body) in [("cut", &cut), ("intersect", &inter), ("union", &uni)] {
                assert!(
                    body.is_manifold_solid().unwrap(),
                    "fixes={fixes_on} seam={seam} {label}: not a manifold solid"
                );
                let chk = body.check(CheckLevel::All).unwrap();
                assert!(
                    chk.is_valid(),
                    "fixes={fixes_on} seam={seam} {label}: CheckLevel::All failed:\n{}",
                    chk.text
                );
            }

            let v_cut = cut.volume(1e-6).unwrap();
            let v_inter = inter.volume(1e-6).unwrap();
            let v_uni = uni.volume(1e-6).unwrap();

            assert!(
                (v_cut - v_cut_exact).abs() < 1e-3,
                "fixes={fixes_on} seam={seam}: V(A-B)={v_cut:.6} vs exact {v_cut_exact:.6}"
            );
            assert!(
                (v_inter - v_inter_exact).abs() < 1e-3,
                "fixes={fixes_on} seam={seam}: V(A∩B)={v_inter:.6} vs exact {v_inter_exact:.6}"
            );
            assert!(
                (v_uni - v_union_exact).abs() < 1e-3,
                "fixes={fixes_on} seam={seam}: V(A∪B)={v_uni:.6} vs exact {v_union_exact:.6}"
            );
            assert!(
                ((v_cut + v_inter) - v_a).abs() < 1e-3,
                "fixes={fixes_on} seam={seam}: V(A-B)+V(A∩B) != V(A)"
            );
            assert!(
                ((v_uni + v_inter) - (v_a + v_b)).abs() < 1e-3,
                "fixes={fixes_on} seam={seam}: V(A∪B)+V(A∩B) != V(A)+V(B)"
            );
        }
    }
}

/// #31029: a quarter disc in z = 0 (the arc of the circle of radius r = 12 about (20, 12)
/// from (20, 0) to (32, 12), closed by its two radii) revolved a quarter turn about the line
/// x = 20 - major, z = 0 along +y into z < 0, combined with the cylinder of that same circle
/// from z = -10 to z = 0. The torus face touches the cylinder wall tangentially along the
/// profile's arc at z = 0 and crosses it along the arch x = 20 - z^2 / (4 * major) for
/// 0 < y < 12 - sqrt(144 - min(major, 12)^2).
///
/// Covers both a spindle torus (major = 4 < r = 12, the issue's exact geometry) and a horn
/// torus (major = 12 == r = 12), across all three Boolean operations in both operand orders
/// and both with all opt-in fixes on and with none. Every volume is checked against the
/// exact 1D slice integral in y (verified against Pappus's theorem on the revolved body).
#[test]
#[allow(clippy::disallowed_methods)] // independent exact volume oracle, not ops computing geometry
fn cylinder_and_quarter_turn_revolve_with_tangent_rim_arch_agree_in_both_orders() {
    use solidcore_ops::{make_cylinder, session};
    use std::f64::consts::FRAC_PI_2;

    let under_circle = |r: f64, a: f64, h: f64| -> f64 {
        if a >= r {
            return 0.0;
        }
        let top = h.min((r * r - a * a).max(0.0).sqrt());
        let prim = |v: f64| {
            0.5 * (v * (r * r - v * v).max(0.0).sqrt() + r * r * det::asin((v / r).min(1.0)))
        };
        prim(top) - prim(0.0) - a * top
    };

    let slice_area = |major: f64, w: f64, wall: bool, floor: bool| -> f64 {
        let a = if wall { (major - w).max(0.0) } else { 0.0 };
        let h = if floor { 10.0 } else { f64::INFINITY };
        under_circle(major + w, a, h) - under_circle(major, a, h)
    };

    // 40-point Gauss-Legendre nodes and weights on [-1, 1].
    let n_gauss = 40usize;
    let nodes: Vec<(f64, f64)> = (1..=n_gauss)
        .map(|i| {
            let mut x = det::cos(PI * (i as f64 - 0.25) / (n_gauss as f64 + 0.5));
            loop {
                let (mut p0, mut p1) = (1.0, x);
                for k in 2..=n_gauss {
                    let kf = k as f64;
                    (p0, p1) = (p1, ((2.0 * kf - 1.0) * x * p1 - (kf - 1.0) * p0) / kf);
                }
                let dp = n_gauss as f64 * (x * p1 - p0) / (x * x - 1.0);
                let dx = p1 / dp;
                x -= dx;
                if dx.abs() < 1e-16 {
                    return (x, 2.0 / ((1.0 - x * x) * dp * dp));
                }
            }
        })
        .collect();

    let integrate = |major: f64, wall: bool, floor: bool| -> f64 {
        let mut cuts = vec![0.0, FRAC_PI_2];
        for cand in [
            major / 12.0,
            (10.0 - major) / 12.0,
            (25.0 / major) / 12.0,
            (major - (major * major - 100.0).max(0.0).sqrt()) / 12.0,
        ] {
            if cand > 0.0 && cand < 1.0 {
                cuts.push(det::asin(cand));
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        let panels = 32usize;
        let mut total = 0.0;
        for piece in cuts.windows(2) {
            let (lo, hi) = (piece[0], piece[1]);
            for j in 0..panels {
                let u0 = j as f64 / panels as f64;
                let u1 = (j + 1) as f64 / panels as f64;
                let a = lo + (hi - lo) * (u0 * u0);
                let b = lo + (hi - lo) * (u1 * u1);
                for &(x, wt) in &nodes {
                    let phi = 0.5 * (a + b) + 0.5 * (b - a) * x;
                    let w = 12.0 * det::sin(phi);
                    total += 0.5 * (b - a) * wt * slice_area(major, w, wall, floor) * w;
                }
            }
        }
        total
    };

    let profile = vec![
        Curve::Arc {
            center: [20.0, 12.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 12.0,
            start: 1.5 * PI,
            end: 2.0 * PI,
        },
        Curve::Line {
            start: [32.0, 12.0, 0.0],
            end: [20.0, 12.0, 0.0],
        },
        Curve::Line {
            start: [20.0, 12.0, 0.0],
            end: [20.0, 0.0, 0.0],
        },
    ];
    let v_cyl = PI * 144.0 * 10.0;
    let a_probe = 80.0 * PI / 180.0;

    for major in [4.0_f64, 12.0] {
        let axis_x = 20.0 - major;
        let v_turn_pappus = 36.0 * PI * (major + 16.0 / PI) * FRAC_PI_2;
        let v_turn_int = integrate(major, false, false);
        assert!(
            (v_turn_int - v_turn_pappus).abs() < 1e-6,
            "major={major}: oracle self-check {v_turn_int} vs Pappus {v_turn_pappus}"
        );
        let v_common = integrate(major, true, true);
        let v_union = v_cyl + v_turn_pappus - v_common;
        let v_turn_minus_cyl = v_turn_pappus - v_common;
        let v_cyl_minus_turn = v_cyl - v_common;

        // Point inside the revolved body's sliver outside the cylinder wall.
        let r_probe = major + 0.5;
        let probe = [
            axis_x + r_probe * det::cos(a_probe),
            0.25,
            -r_probe * det::sin(a_probe),
        ];

        for fixes_on in [false, true] {
            if fixes_on {
                session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
                    .unwrap();
            } else {
                session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
            }

            let turned = revolve(
                &profile,
                [axis_x, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                FRAC_PI_2,
                true,
            )
            .unwrap();
            let cylinder = make_cylinder([20.0, 12.0, -10.0], 12.0, 10.0).unwrap();
            assert_eq!(turned.classify_point(probe).unwrap(), PointClass::Inside);
            assert_eq!(cylinder.classify_point(probe).unwrap(), PointClass::Outside);

            let inter_ct = boolean(
                cylinder.copy().unwrap(),
                turned.copy().unwrap(),
                BooleanOp::Intersect,
            )
            .unwrap()
            .unwrap();
            let inter_tc = boolean(
                turned.copy().unwrap(),
                cylinder.copy().unwrap(),
                BooleanOp::Intersect,
            )
            .unwrap()
            .unwrap();
            let union_ct = boolean(
                cylinder.copy().unwrap(),
                turned.copy().unwrap(),
                BooleanOp::Union,
            )
            .unwrap()
            .unwrap();
            let union_tc = boolean(
                turned.copy().unwrap(),
                cylinder.copy().unwrap(),
                BooleanOp::Union,
            )
            .unwrap()
            .unwrap();
            let sub_tc = boolean(
                turned.copy().unwrap(),
                cylinder.copy().unwrap(),
                BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();
            let sub_ct = boolean(
                cylinder.copy().unwrap(),
                turned.copy().unwrap(),
                BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();

            assert_eq!(
                inter_ct.counts().unwrap(),
                inter_tc.counts().unwrap(),
                "major={major} fixes={fixes_on}: Intersect counts differ by order"
            );
            assert_eq!(
                union_ct.counts().unwrap(),
                union_tc.counts().unwrap(),
                "major={major} fixes={fixes_on}: Union counts differ by order"
            );

            // For major = 4 the side sliver ends at z = -8 (above z = -10), so `turn - cyl`
            // has two disconnected solids; for major = 12 it connects below z = -10 into one.
            let sub_tc_solids = if major < 10.0 { 2 } else { 1 };
            for (label, body, want_vol, want_probe, want_solids) in [
                ("cyl ∩ turn", &inter_ct, v_common, PointClass::Outside, 1),
                ("turn ∩ cyl", &inter_tc, v_common, PointClass::Outside, 1),
                ("cyl ∪ turn", &union_ct, v_union, PointClass::Inside, 1),
                ("turn ∪ cyl", &union_tc, v_union, PointClass::Inside, 1),
                (
                    "turn - cyl",
                    &sub_tc,
                    v_turn_minus_cyl,
                    PointClass::Inside,
                    sub_tc_solids,
                ),
                (
                    "cyl - turn",
                    &sub_ct,
                    v_cyl_minus_turn,
                    PointClass::Outside,
                    1,
                ),
            ] {
                let chk = body.check(CheckLevel::All).unwrap();
                assert!(
                    chk.is_valid(),
                    "major={major} fixes={fixes_on} {label}: CheckLevel::All failed:\n{}",
                    chk.text
                );
                assert_eq!(
                    body.solid_count().unwrap(),
                    want_solids,
                    "major={major} fixes={fixes_on} {label}: solid count"
                );
                let vol = body.volume(1e-7).unwrap();
                assert!(
                    (vol - want_vol).abs() <= 1e-4,
                    "major={major} fixes={fixes_on} {label}: vol={vol:.6} vs exact {want_vol:.6}"
                );
                assert_eq!(
                    body.classify_point(probe).unwrap(),
                    want_probe,
                    "major={major} fixes={fixes_on} {label}: probe class"
                );
            }
        }
    }
}

/// #31718: a notch box whose vertical wall passes through a pointed cone's apex and axis with its
/// floor strictly between base and tip must succeed for Subtract, Intersect, and Union (in either
/// operand order and regardless of cone seam azimuth), producing valid single solids matching the
/// exact closed-form half-tip volume `pi * r_floor^2 * (h - z_floor) / 6`.
#[test]
fn issue_31718_notch_through_cone_apex_and_axis() {
    use solidcore_ops::sweep::{extrude, revolve, Curve, DraftCorner};

    struct NotchCase {
        label: &'static str,
        radius: f64,
        height: f64,
        z_floor: f64,
        seam_rot_z: f64,
        revolved: bool,
        all_ops: bool,
    }

    let make_revolved_cone = |r: f64, h: f64, axis_z: f64| {
        let profile = [
            Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [r, 0.0, 0.0],
            },
            Curve::Line {
                start: [r, 0.0, 0.0],
                end: [0.0, 0.0, h],
            },
            Curve::Line {
                start: [0.0, 0.0, h],
                end: [0.0, 0.0, 0.0],
            },
        ];
        revolve(&profile, [0.0, 0.0, 0.0], [0.0, 0.0, axis_z], TAU, true).unwrap()
    };

    let cases = [
        NotchCase {
            label: "revolved R=5 H=25 z=10 default seam",
            radius: 5.0,
            height: 25.0,
            z_floor: 10.0,
            seam_rot_z: 0.0,
            revolved: true,
            all_ops: true,
        },
        NotchCase {
            label: "revolved R=5 H=25 z=10 seam=0.6131",
            radius: 5.0,
            height: 25.0,
            z_floor: 10.0,
            seam_rot_z: 0.6131,
            revolved: true,
            all_ops: true,
        },
        NotchCase {
            label: "revolved R=5 H=25 z=10 seam on wall (pi/2)",
            radius: 5.0,
            height: 25.0,
            z_floor: 10.0,
            seam_rot_z: std::f64::consts::FRAC_PI_2,
            revolved: true,
            all_ops: true,
        },
        NotchCase {
            label: "revolved R=5 H=25 z=5",
            radius: 5.0,
            height: 25.0,
            z_floor: 5.0,
            seam_rot_z: 0.0,
            revolved: true,
            all_ops: false,
        },
        NotchCase {
            label: "revolved R=5 H=25 z=15",
            radius: 5.0,
            height: 25.0,
            z_floor: 15.0,
            seam_rot_z: 0.0,
            revolved: true,
            all_ops: false,
        },
        NotchCase {
            label: "revolved R=6 H=15 z=6",
            radius: 6.0,
            height: 15.0,
            z_floor: 6.0,
            seam_rot_z: 0.0,
            revolved: true,
            all_ops: false,
        },
        NotchCase {
            label: "revolved R=10 H=20 z=8",
            radius: 10.0,
            height: 20.0,
            z_floor: 8.0,
            seam_rot_z: 0.0,
            revolved: true,
            all_ops: false,
        },
        NotchCase {
            label: "primitive R=5 H=25 z=10",
            radius: 5.0,
            height: 25.0,
            z_floor: 10.0,
            seam_rot_z: 0.0,
            revolved: false,
            all_ops: true,
        },
    ];

    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            session::set_thread_fixes([]).unwrap();
        }
        for c in &cases {
            let cone = if c.revolved {
                make_revolved_cone(c.radius, c.height, -1.0)
            } else {
                make_cone([0.0, 0.0, 0.0], c.radius, 0.0, c.height).unwrap()
            };
            if c.seam_rot_z != 0.0 {
                cone.transform(
                    &solidcore_ops::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], c.seam_rot_z)
                        .unwrap(),
                )
                .unwrap();
            }
            let bx = 20.0;
            let by = 30.0;
            let bz = c.height + 5.0;
            let rect = [
                Curve::Line {
                    start: [0.0, -0.5 * by, c.z_floor],
                    end: [bx, -0.5 * by, c.z_floor],
                },
                Curve::Line {
                    start: [bx, -0.5 * by, c.z_floor],
                    end: [bx, 0.5 * by, c.z_floor],
                },
                Curve::Line {
                    start: [bx, 0.5 * by, c.z_floor],
                    end: [0.0, 0.5 * by, c.z_floor],
                },
                Curve::Line {
                    start: [0.0, 0.5 * by, c.z_floor],
                    end: [0.0, -0.5 * by, c.z_floor],
                },
            ];
            let notch = extrude(&rect, [0.0, 0.0, 1.0], bz, 0.0, DraftCorner::Round, true).unwrap();

            let v_cone = PI * c.radius * c.radius * c.height / 3.0;
            let v_box = bx * by * bz;
            let h_tip = c.height - c.z_floor;
            let r_floor = c.radius * h_tip / c.height;
            let v_inter = PI * r_floor * r_floor * h_tip / 6.0;

            let ops: &[(&str, bool, BooleanOp, f64)] = if c.all_ops {
                &[
                    ("cone - box", false, BooleanOp::Subtract, v_cone - v_inter),
                    ("box - cone", true, BooleanOp::Subtract, v_box - v_inter),
                    ("cone & box", false, BooleanOp::Intersect, v_inter),
                    ("box & cone", true, BooleanOp::Intersect, v_inter),
                    (
                        "cone | box",
                        false,
                        BooleanOp::Union,
                        v_cone + v_box - v_inter,
                    ),
                    (
                        "box | cone",
                        true,
                        BooleanOp::Union,
                        v_cone + v_box - v_inter,
                    ),
                ]
            } else {
                &[
                    ("cone - box", false, BooleanOp::Subtract, v_cone - v_inter),
                    ("cone & box", false, BooleanOp::Intersect, v_inter),
                    (
                        "cone | box",
                        false,
                        BooleanOp::Union,
                        v_cone + v_box - v_inter,
                    ),
                ]
            };

            for &(op_label, swap, op, want_vol) in ops {
                let (a, b) = if swap {
                    (notch.copy().unwrap(), cone.copy().unwrap())
                } else {
                    (cone.copy().unwrap(), notch.copy().unwrap())
                };
                match boolean(a, b, op) {
                    Ok(Some(res)) => {
                        let chk = res.check(CheckLevel::All).unwrap();
                        if !chk.is_valid() {
                            failures.push(format!(
                                "{} [{op_label}] all_on={all_on}: invalid: {}",
                                c.label, chk.text
                            ));
                            continue;
                        }
                        let solids = res.solid_count().unwrap();
                        if solids != 1 {
                            failures.push(format!(
                                "{} [{op_label}] all_on={all_on}: expected 1 solid, got {solids}",
                                c.label
                            ));
                            continue;
                        }
                        let vol = res.volume(1e-7).unwrap();
                        if !vol.is_finite() || (vol - want_vol).abs() > 1e-4 {
                            failures.push(format!(
                                "{} [{op_label}] all_on={all_on}: vol={vol:.6}, want={want_vol:.6}",
                                c.label
                            ));
                        }
                    }
                    Ok(None) => failures.push(format!(
                        "{} [{op_label}] all_on={all_on}: unexpectedly empty",
                        c.label
                    )),
                    Err(e) => failures.push(format!(
                        "{} [{op_label}] all_on={all_on}: err={e:?}",
                        c.label
                    )),
                }
            }
        }

        // Also test a cone standing on a cylinder (pointed pin, #31718): cylinder R=5 H=10
        // below cone R=5 H=25 (apex at z=35), notched from x=0 above z=20.
        let pin_profile = [
            Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [5.0, 0.0, 0.0],
            },
            Curve::Line {
                start: [5.0, 0.0, 0.0],
                end: [5.0, 0.0, 10.0],
            },
            Curve::Line {
                start: [5.0, 0.0, 10.0],
                end: [0.0, 0.0, 35.0],
            },
            Curve::Line {
                start: [0.0, 0.0, 35.0],
                end: [0.0, 0.0, 0.0],
            },
        ];
        let pin = revolve(&pin_profile, [0.0, 0.0, 0.0], [0.0, 0.0, -1.0], TAU, true).unwrap();
        let pin_rect = [
            Curve::Line {
                start: [0.0, -15.0, 20.0],
                end: [20.0, -15.0, 20.0],
            },
            Curve::Line {
                start: [20.0, -15.0, 20.0],
                end: [20.0, 15.0, 20.0],
            },
            Curve::Line {
                start: [20.0, 15.0, 20.0],
                end: [0.0, 15.0, 20.0],
            },
            Curve::Line {
                start: [0.0, 15.0, 20.0],
                end: [0.0, -15.0, 20.0],
            },
        ];
        let pin_notch = extrude(
            &pin_rect,
            [0.0, 0.0, 1.0],
            30.0,
            0.0,
            DraftCorner::Round,
            true,
        )
        .unwrap();
        let v_pin = PI * 25.0 * 10.0 + PI * 25.0 * 25.0 / 3.0;
        let v_pin_box = 20.0 * 30.0 * 30.0;
        let v_pin_inter = PI * 9.0 * 15.0 / 6.0;
        for (op_label, op, want_vol) in [
            ("pin - box", BooleanOp::Subtract, v_pin - v_pin_inter),
            ("pin & box", BooleanOp::Intersect, v_pin_inter),
            (
                "pin | box",
                BooleanOp::Union,
                v_pin + v_pin_box - v_pin_inter,
            ),
        ] {
            match boolean(pin.copy().unwrap(), pin_notch.copy().unwrap(), op) {
                Ok(Some(res)) => {
                    let chk = res.check(CheckLevel::All).unwrap();
                    if !chk.is_valid() {
                        failures.push(format!(
                            "pointed pin [{op_label}] all_on={all_on}: invalid: {}",
                            chk.text
                        ));
                    } else if res.solid_count().unwrap() != 1 {
                        failures.push(format!(
                            "pointed pin [{op_label}] all_on={all_on}: expected 1 solid"
                        ));
                    } else {
                        let vol = res.volume(1e-7).unwrap();
                        if !vol.is_finite() || (vol - want_vol).abs() > 1e-4 {
                            failures.push(format!(
                                "pointed pin [{op_label}] all_on={all_on}: vol={vol:.6}, want={want_vol:.6}"
                            ));
                        }
                    }
                }
                Ok(None) => failures.push(format!(
                    "pointed pin [{op_label}] all_on={all_on}: unexpectedly empty"
                )),
                Err(e) => failures.push(format!(
                    "pointed pin [{op_label}] all_on={all_on}: err={e:?}"
                )),
            }
        }
    }
    all_fixes();
    assert!(
        failures.is_empty(),
        "issue #31718 failed {} case(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #34987: a block's underside 0.0001 or 0.00015 below the apex of a cone leaning 5 or 20
/// degrees cuts a small ellipse round the apex, which the ellipse's own start and the
/// cone's seam cut into two arcs between the same two vertices. The two arcs were taken
/// for one edge (the midpoint of one lies within ten reaches of the other), the second made
/// no edge, and the loop stayed open: the join was refused with "no radial sector of the
/// edge takes the new edge use" and the intersect with `LoopLeftOpen(SectorsDisagree)`,
/// for every underside less than 1.8e-4 below the apex.
///
/// The cone (base radius 15, height 20: sin a = 3/5, cos a = 4/5) has its apex at
/// (30, 20, 20) and its axis turned by the lean t about x. The plane a depth d below the apex
/// cuts the ellipse of semi-axes d sin a cos a / K and d sin a / sqrt(K), K = cos^2 t -
/// sin^2 a, so the tip above it is pi d^3 sin^2 a cos a / (3 K^(3/2)) = pi d^3 (12/125) /
/// K^(3/2) (3/16 pi d^3 for t = 0, the right cone of radius 3d/4). The intersect is that tip,
/// compared squared; the join is the block's 60000 and the cone's 1500 pi less the tip, which
/// at under 3e-12 is below what the join's measure resolves.
#[test]
fn issue_34987_leaning_cone_apex_under_a_block_face_keeps_both_arcs() {
    all_fixes();
    let mut failures = Vec::new();
    // the leans of the issue's axes, 5 and 20 degrees, with their sines and cosines
    for (lean, s, c) in [
        (5, 0.087_155_742_747_658_17_f64, 0.996_194_698_091_745_5_f64),
        (20, 0.342_020_143_325_668_7, 0.939_692_620_785_908_4),
    ] {
        for depth in [0.0001_f64, 0.00015] {
            for (op, name) in [
                (BooleanOp::Union, "join"),
                (BooleanOp::Intersect, "intersect"),
            ] {
                let label = format!("{name} lean {lean} depth {depth}");
                // the apex at the origin, turned about x (rows: the images of x, y and z),
                // then moved to (30, 20, 20)
                let cone = make_cone([0.0, 0.0, -20.0], 15.0, 0.0, 20.0).unwrap();
                cone.transform(&[
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, c, s, 0.0],
                    [0.0, -s, c, 0.0],
                    [30.0, 20.0, 20.0, 1.0],
                ])
                .unwrap();
                let block = make_box([0.0, 0.0, 20.0 - depth], [60.0, 40.0, 25.0]).unwrap();
                // the tip is `tip_k` over K^(3/2)
                let k = c * c - 9.0 / 25.0;
                let tip_k = PI * depth * depth * depth * (12.0 / 125.0);
                let whole = 60_000.0 + 1500.0 * PI;
                let want_faces = if op == BooleanOp::Union { 8 } else { 2 };
                match boolean(cone, block, op) {
                    Ok(Some(res)) => {
                        let chk = res.check(CheckLevel::All).unwrap();
                        if !chk.is_valid() {
                            failures.push(format!("{label}: invalid:\n{}", chk.text));
                            continue;
                        }
                        if !res.is_manifold_solid().unwrap() {
                            failures.push(format!("{label}: not a manifold solid"));
                            continue;
                        }
                        let counts = res.counts().unwrap();
                        if counts[0] != want_faces {
                            failures.push(format!("{label}: counts {counts:?}"));
                        }
                        let (_, brep) = common::kernel_copy(&res);
                        let widest = brep
                            .edges()
                            .iter()
                            .map(|(_, e)| e.tolerance)
                            .fold(0.0_f64, f64::max);
                        if widest > 2.0 * res.tolerance().unwrap() {
                            failures.push(format!("{label}: an edge's tolerance is {widest:e}"));
                        }
                        match (op, res.volume(1e-9)) {
                            (BooleanOp::Union, Ok(got)) if (got - whole).abs() <= 1e-9 * whole => {}
                            // the tip's volume squared, so that the closed form needs no root
                            (BooleanOp::Intersect, Ok(got))
                                if (got * got * k * k * k - tip_k * tip_k).abs()
                                    <= 2e-6 * tip_k * tip_k => {}
                            (_, got) => failures.push(format!("{label}: volume {got:?}")),
                        }
                    }
                    Ok(None) => failures.push(format!("{label}: empty result")),
                    Err(e) => failures.push(format!("{label}: err={e:?}")),
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "#34987 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #31833: two orthogonal crossing cylinders far from the origin whose intersection curve meets
/// a cylinder seam must place the seam intersection vertex and its incident edge ends accurately
/// so `CheckLevel::All` (specifically face test 36, seam near-miss) accepts the valid solid and
/// its volume matches the exact cross-section integral.
#[test]
#[allow(clippy::disallowed_methods)] // independent exact volume oracle, not ops computing geometry
fn issue_31833_crossing_cylinders_far_from_origin_seam_test_36() {
    const SEAM_ANGLE: f64 = 0.6131;
    let cyl_extruded = |base: [f64; 3], axis: [f64; 3], reference: [f64; 3], r: f64, len: f64| {
        let arc = Curve::Arc {
            center: base,
            axis,
            reference,
            radius: r,
            start: SEAM_ANGLE,
            end: SEAM_ANGLE + TAU,
        };
        extrude(&[arc], axis, len, 0.0, DraftCorner::default(), true).unwrap()
    };

    // Exact intersection volume of orthogonal cylinders:
    //   A: radius r1 along X centered on (y=0, z=0)
    //   B: radius r2 along Y centered on (x=0, z=dz)
    // Cross-section at height z is a rectangle 2*sqrt(r1^2 - z^2) by 2*sqrt(r2^2 - (z-dz)^2).
    // Substitution z = mid + half * sin(theta) removes endpoint square-root singularities.
    let exact_inter_vol = |r1: f64, r2: f64, dz: f64| -> f64 {
        let z_lo = (-r1).max(dz - r2);
        let z_hi = r1.min(dz + r2);
        let mid = 0.5 * (z_lo + z_hi);
        let half = 0.5 * (z_hi - z_lo);
        let n = 2000usize;
        let h = PI / (n as f64);
        let mut sum = 0.0;
        for i in 0..=n {
            let theta = -0.5 * PI + (i as f64) * h;
            let z = mid + half * det::sin(theta);
            let a = (r1 * r1 - z * z).max(0.0).sqrt();
            let b = (r2 * r2 - (z - dz) * (z - dz)).max(0.0).sqrt();
            let integrand = 4.0 * a * b * half * det::cos(theta);
            let w = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            sum += w * integrand;
        }
        sum * h / 3.0
    };

    let far = [100_000.0, -200_000.0, 50_000.0];
    let len = 30.0;
    let r1 = 5.0;

    // All 7 far-from-origin corpus cases from #31833 (plus origin control).
    let cases: &[(&str, [f64; 3], f64, f64, BooleanOp)] = &[
        (
            "origin dr=-2e-5 intersect",
            [0.0, 0.0, 0.0],
            -2e-5,
            0.0,
            BooleanOp::Intersect,
        ),
        (
            "far dr=-2e-5 intersect",
            far,
            -2e-5,
            0.0,
            BooleanOp::Intersect,
        ),
        (
            "far dr=+2e-5 intersect",
            far,
            2e-5,
            0.0,
            BooleanOp::Intersect,
        ),
        (
            "far dr=-1e-5 intersect",
            far,
            -1e-5,
            0.0,
            BooleanOp::Intersect,
        ),
        (
            "far dr=+1e-5 intersect",
            far,
            1e-5,
            0.0,
            BooleanOp::Intersect,
        ),
        ("far dr=-2e-5 cut", far, -2e-5, 0.0, BooleanOp::Subtract),
        ("far dr=+1e-5 cut", far, 1e-5, 0.0, BooleanOp::Subtract),
        (
            "far dz=+1e-5 intersect",
            far,
            0.0,
            1e-5,
            BooleanOp::Intersect,
        ),
    ];

    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
                .unwrap();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        for &(label, offset, dr, dz, op) in cases {
            let r2 = r1 + dr;
            let base_a = [offset[0] - 0.5 * len, offset[1], offset[2]];
            let base_b = [offset[0], offset[1] - 0.5 * len, offset[2] + dz];
            let a = cyl_extruded(base_a, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], r1, len);
            let b = cyl_extruded(base_b, [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], r2, len);
            let v_a = PI * r1 * r1 * len;
            let v_inter = exact_inter_vol(r1, r2, dz);
            let want_vol = match op {
                BooleanOp::Intersect => v_inter,
                BooleanOp::Subtract => v_a - v_inter,
                BooleanOp::Union => unreachable!(),
            };
            match boolean(a, b, op) {
                Ok(Some(res)) => {
                    let chk = res.check(CheckLevel::All).unwrap();
                    if !chk.is_valid() {
                        failures.push(format!("{label} all_on={all_on}: invalid:\n{}", chk.text));
                        continue;
                    }
                    let want_solids = if matches!(op, BooleanOp::Subtract) && dr > 0.0 {
                        // A larger cutting cylinder severs the smaller cylinder into two halves.
                        2
                    } else {
                        1
                    };
                    let solids = res.solid_count().unwrap();
                    if solids != want_solids {
                        failures.push(format!(
                            "{label} all_on={all_on}: expected {want_solids} solid(s), got {solids}"
                        ));
                        continue;
                    }
                    let vol = res.volume(1e-7).unwrap();
                    if !vol.is_finite() || (vol - want_vol).abs() > 1e-3 {
                        failures.push(format!(
                            "{label} all_on={all_on}: vol={vol:.6}, want={want_vol:.6}"
                        ));
                    }
                }
                Ok(None) => failures.push(format!("{label} all_on={all_on}: empty result")),
                Err(e) => failures.push(format!("{label} all_on={all_on}: err={e:?}")),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "#31833 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #31839: a cone of base radius 30000 and height 40000 intersected with a sphere of radius
/// 40000.00002 centred on its apex (dipping 0.00002 through the base plane, cutting a circle of
/// radius ~1.26 at a ~3e-5 rad graze angle) must produce a valid single solid whose analytic
/// circle curve passes `SmEllipse::Test #1` (STEP vs NURB agreement) and matches the exact
/// spherical-sector-minus-cap volume across origin, rotated, and far placements.
#[test]
fn issue_31839_sphere_nearly_tangent_to_cone_base_circle_step_nurb() {
    let r_cone = 30_000.0_f64;
    let h_cone = 40_000.0_f64;
    let dip = 0.00002_f64;
    let r_sphere = h_cone + dip;
    // Exact volume: spherical sector of half-angle atan(3/4) (cos = 4/5) minus the protruding cap
    // of height `dip` below z = 0.
    let cos_alpha = 4.0 / 5.0;
    let v_sector = (2.0 * PI / 3.0) * r_sphere * r_sphere * r_sphere * (1.0 - cos_alpha);
    let v_cap = (PI / 3.0) * dip * dip * (3.0 * r_sphere - dip);
    let want_vol = v_sector - v_cap;

    // Rigid transforms: identity, oblique rotation, and oblique rotation + far translation.
    let rot: [[f64; 3]; 3] = [
        [1.0 / 3.0, 2.0 / 3.0, -2.0 / 3.0],
        [2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0],
        [2.0 / 3.0, -2.0 / 3.0, -1.0 / 3.0],
    ];
    let make_xform = |r: [[f64; 3]; 3], t: [f64; 3]| -> [[f64; 4]; 4] {
        [
            [r[0][0], r[0][1], r[0][2], 0.0],
            [r[1][0], r[1][1], r[1][2], 0.0],
            [r[2][0], r[2][1], r[2][2], 0.0],
            [t[0], t[1], t[2], 1.0],
        ]
    };
    let poses: &[(&str, Option<[[f64; 4]; 4]>)] = &[
        ("origin", None),
        ("turned", Some(make_xform(rot, [0.0, 0.0, 0.0]))),
        (
            "turned+far",
            Some(make_xform(rot, [100_000.0, -200_000.0, 50_000.0])),
        ),
    ];

    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
                .unwrap();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        for &(label, xform) in poses {
            let cone = make_cone([0.0, 0.0, 0.0], r_cone, 0.0, h_cone).unwrap();
            let apex = if let Some(m) = xform {
                cone.transform(&m).unwrap();
                [
                    h_cone * m[2][0] + m[3][0],
                    h_cone * m[2][1] + m[3][1],
                    h_cone * m[2][2] + m[3][2],
                ]
            } else {
                [0.0, 0.0, h_cone]
            };
            let sphere = make_sphere(apex, r_sphere).unwrap();
            match boolean(cone, sphere, BooleanOp::Intersect) {
                Ok(Some(res)) => {
                    let chk = res.check(CheckLevel::All).unwrap();
                    if !chk.is_valid() {
                        failures.push(format!("{label} all_on={all_on}: invalid:\n{}", chk.text));
                        continue;
                    }
                    let solids = res.solid_count().unwrap();
                    if solids != 1 {
                        failures.push(format!(
                            "{label} all_on={all_on}: expected 1 solid, got {solids}"
                        ));
                        continue;
                    }
                    let vol = res.volume(1e-7).unwrap();
                    if !vol.is_finite() || (vol - want_vol).abs() > want_vol * 1e-9 {
                        failures.push(format!(
                            "{label} all_on={all_on}: vol={vol:.6}, want={want_vol:.6}"
                        ));
                    }
                }
                Ok(None) => failures.push(format!("{label} all_on={all_on}: empty result")),
                Err(e) => failures.push(format!("{label} all_on={all_on}: err={e:?}")),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "#31839 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #29915: a cone of base radius 30 and height 40 intersected with a ball about its apex that
/// reaches `e` past the base. For `e` of exactly 0.00002, the sum of the two edges' tolerances,
/// the ball's lowest point is that far from the base, and the side of the base the ball is on was
/// read there from their directions, which are parallel: rounding decided it, at some positions
/// wrongly, the disc the ball cuts from the base was dropped, and the cut was refused ("every
/// region of it is void").
/// By hand, with ρ = 40 + e: the sector 2π ρ³ (1 − 0.8) / 3 less the cap π e² (3ρ − e) / 3 below
/// the base, 26808.297522989 for 0.00002.
#[test]
fn a_ball_about_a_cones_apex_reaching_twice_the_tolerance_past_the_base_is_cut_at_every_position() {
    all_fixes();
    let mut wrong = Vec::new();
    for at in [
        [0.0, 0.0, 0.0],
        [1000.0, 0.0, 50_000.0],
        [100_000.0, 0.0, 50_000.0],
        [100_000.0, -200_000.0, 49_000.0],
        [100_000.0, -200_000.0, 50_000.0],
        [100_000.0, -200_000.0, 55_000.0],
        [100_000.0, -200_000.0, 60_000.0],
    ] {
        let [x, y, z] = at;
        let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
        let (rim, apex) = ([x + 30.0, y, z], [x, y, z + 40.0]);
        let section = [line(at, rim), line(rim, apex), line(apex, at)];
        let rim = [x, y + 30.0, z];
        let quarter = [line(at, rim), line(rim, apex), line(apex, at)];
        for e in [1.99e-5, 2e-5, 2.01e-5] {
            let reach = 40.0 + e;
            let want =
                2.0 * PI * reach * reach * reach * 0.2 / 3.0 - PI * e * e * (3.0 * reach - e) / 3.0;
            for (how, cone) in [
                ("made", make_cone(at, 30.0, 0.0, 40.0).unwrap()),
                (
                    "turned",
                    revolve(&section, at, [0.0, 0.0, 1.0], TAU, true).unwrap(),
                ),
                (
                    "turned the other way, as SolidCraft's Cone",
                    revolve(&section, at, [0.0, 0.0, -1.0], TAU, true).unwrap(),
                ),
                (
                    "that one a quarter turn on (#31834)",
                    revolve(&quarter, at, [0.0, 0.0, -1.0], TAU, true).unwrap(),
                ),
            ] {
                let ball = make_sphere(apex, reach).unwrap();
                match boolean(round_tripped(&cone), ball, BooleanOp::Intersect) {
                    Ok(Some(got)) => {
                        let report = got.check(CheckLevel::All).unwrap();
                        let (n, v) = (got.solid_count().unwrap(), volume(&got));
                        if !report.is_valid() || n != 1 || (v - want).abs() > 1e-9 * want {
                            wrong.push(format!(
                                "{how} at {at:?}, {e}: {n} solids of {v}, by hand {want}: {}",
                                report.text
                            ));
                        }
                    }
                    other => wrong.push(format!("{how} at {at:?}, {e}: {other:?}")),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #32157: intersecting a block holding a spherical void of radius `r` with a concentric ball
/// of radius `r + 0.00002` produces a valid spherical shell 0.00002 thick. Its inner-shell
/// containment check (`SmBrep::Test #12`, `is_inner_shell_of`) must keep the ray's crossings
/// of the inner and outer spheres distinct instead of merging them under the sum of the two
/// face tolerances (`2e-5`).
#[test]
fn issue_32157_thin_spherical_shell_passes_inner_shell_check() {
    // Exact volume 4/3 * pi * ((r + dr)^3 - r^3) without catastrophic cancellation.
    let shell_volume = |r: f64, dr: f64| -> f64 {
        let ro = r + dr;
        (4.0 / 3.0) * PI * dr * (ro * ro + ro * r + r * r)
    };

    let cases: &[(&str, f64, f64, f64, [f64; 3])] = &[
        // Exact #32157 repro: 40000 cube, void R=10000, ball R=10000.00002 at [20000; 3].
        ("scale 1000 origin", 40_000.0, 10_000.0, 0.00002, [0.0; 3]),
        (
            "scale 1000 far",
            40_000.0,
            10_000.0,
            0.00002,
            [100_000.0, -200_000.0, 50_000.0],
        ),
        ("scale 1 origin", 40.0, 10.0, 0.00002, [0.0; 3]),
        ("scale 0.01 origin", 0.4, 0.1, 0.00002, [0.0; 3]),
    ];

    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names().iter().copied())
                .unwrap();
        }
        for &(label, side, r, dr, shift) in cases {
            let center = [
                shift[0] + 0.5 * side,
                shift[1] + 0.5 * side,
                shift[2] + 0.5 * side,
            ];
            let block = make_box(shift, [side, side, side]).unwrap();
            let void = make_sphere(center, r).unwrap();
            let hollow = boolean(block, void, BooleanOp::Subtract).unwrap().unwrap();
            let ball = make_sphere(center, r + dr).unwrap();
            match boolean(hollow, ball, BooleanOp::Intersect) {
                Ok(Some(res)) => {
                    let chk = res.check(CheckLevel::All).unwrap();
                    if !chk.is_valid() {
                        failures.push(format!("{label} all_on={all_on}: invalid:\n{}", chk.text));
                        continue;
                    }
                    if !res.is_manifold_solid().unwrap() {
                        failures.push(format!("{label} all_on={all_on}: not manifold solid"));
                        continue;
                    }
                    let want = shell_volume(r, dr);
                    let got = res.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-3 * want.max(1e-6) {
                        failures.push(format!(
                            "{label} all_on={all_on}: vol={got:.6} vs want={want:.6}"
                        ));
                    }
                }
                Ok(None) => failures.push(format!("{label} all_on={all_on}: empty result")),
                Err(e) => failures.push(format!("{label} all_on={all_on}: err={e:?}")),
            }
        }
        // Control: a ball 0.000005 larger than the void puts the two faces within one face's
        // tolerance band (5e-6 < 1e-5), so it must still not be accepted as a valid thin shell.
        let center = [20_000.0; 3];
        let block = make_box([0.0; 3], [40_000.0; 3]).unwrap();
        let void = make_sphere(center, 10_000.0).unwrap();
        let hollow = boolean(block, void, BooleanOp::Subtract).unwrap().unwrap();
        let too_close_ball = make_sphere(center, 10_000.0 + 0.000005).unwrap();
        if let Ok(Some(res)) = boolean(hollow, too_close_ball, BooleanOp::Intersect) {
            let chk = res.check(CheckLevel::All).unwrap();
            if chk.is_valid() {
                failures.push(format!(
                    "dr=0.000005 all_on={all_on}: expected invalid/refused shell, got valid body"
                ));
            }
        }
    }
    all_fixes();
    assert!(
        failures.is_empty(),
        "#32157 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #31831: cutting a Viviani cylinder from a sphere when the cylinder breaks out past the
/// sphere's polar axis by a hair (`g = 0.00002` at `R = 10` or `10_000`, `g = 0.0001` at
/// `R = 10_000`) passes `g` from both poles. Merging the intersection curve's endpoint
/// into a sphere pole vertex grows that vertex's tolerance and leaves edge UV trims
/// outside their face domains (`SmBrep::Test #70/#71/#72`, `ValidatePointers`).
///
/// The exact volume is the sphere less the cylinder-sphere intersection, computed by
/// integrating the closed-form `y`-slice area `2 (Y sqrt(A^2 - Y^2) + A^2 asin(Y / A))`
/// over `x in [g, x_*]` via `x = g + (x_* - g) sin^2(t)` plus the spherical cap over
/// `[x_*, R]`, where `d = r + g` and `x_* = (R^2 - r^2 + d^2) / (2 d)`.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form and pole-distance check, not ops computing geometry
fn issue_31831_viviani_cylinder_breakout_near_sphere_pole() {
    fn sphere_minus_cyl_volume(r_sph: f64, r_cyl: f64, g: f64) -> f64 {
        let d = r_cyl + g;
        let x_star = (r_sph * r_sph - r_cyl * r_cyl + d * d) / (2.0 * d);
        let cap = PI
            * ((r_sph * r_sph * r_sph * (2.0 / 3.0))
                - (r_sph * r_sph * x_star - x_star * x_star * x_star / 3.0));
        let integrand = |t: f64| -> f64 {
            let s = t.sin();
            let c = t.cos();
            let x = g + (x_star - g) * s * s;
            let a2 = (r_sph * r_sph - x * x).max(0.0);
            let y2 = (r_cyl * r_cyl - (x - d) * (x - d)).max(0.0);
            let y = y2.sqrt();
            let a = a2.sqrt();
            let ratio = if a > 0.0 { (y / a).min(1.0) } else { 0.0 };
            let area = 2.0 * (y * (a2 - y2).max(0.0).sqrt() + a2 * ratio.asin());
            area * 2.0 * (x_star - g) * s * c
        };
        let n = 4000_usize;
        let h = (PI * 0.5) / (n as f64);
        let mut total = integrand(0.0) + integrand(PI * 0.5);
        for i in 1..n {
            let weight = if i % 2 == 1 { 4.0 } else { 2.0 };
            total += weight * integrand((i as f64) * h);
        }
        let v_inter = cap + total * h / 3.0;
        (4.0 / 3.0) * PI * r_sph * r_sph * r_sph - v_inter
    }

    // Rigid pose applied to both bodies so the cylinder stays parallel to the sphere's
    // pole axis.
    let apply_pose = |body: &Body, turned: bool, shift: [f64; 3]| {
        if turned {
            body.transform(
                &solidcore_ops::affine::rotation([0.0; 3], [1.0, 2.0, 2.0], 0.7).unwrap(),
            )
            .unwrap();
        }
        if shift != [0.0; 3] {
            body.transform(&solidcore_ops::affine::translation(shift).unwrap())
                .unwrap();
        }
    };

    let cases: &[(&str, f64, f64, bool, [f64; 3])] = &[
        ("R10 g=2e-5 origin", 10.0, 0.00002, false, [0.0; 3]),
        ("R10 g=2e-5 turned", 10.0, 0.00002, true, [0.0; 3]),
        (
            "R10 g=2e-5 turned+far",
            10.0,
            0.00002,
            true,
            [100.0, -200.0, 50.0],
        ),
        ("R10000 g=2e-5 origin", 10_000.0, 0.00002, false, [0.0; 3]),
        ("R10000 g=1e-4 origin", 10_000.0, 0.0001, false, [0.0; 3]),
        (
            "R10000 g=2e-5 turned+far",
            10_000.0,
            0.00002,
            true,
            [100_000.0, -200_000.0, 50_000.0],
        ),
    ];

    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names().iter().copied())
                .unwrap();
        }
        for &(label, r_sph, g, turned, shift) in cases {
            let r_cyl = r_sph * 0.5;
            let want_vol = sphere_minus_cyl_volume(r_sph, r_cyl, g);
            let a = make_sphere([0.0; 3], r_sph).unwrap();
            // Match `solid.cylinder`: extrude a full circle starting at SEAM_ANGLE = 0.6131.
            let seam = 0.6131_f64;
            let circle = Curve::Arc {
                center: [r_cyl + g, 0.0, -1.5 * r_sph],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r_cyl,
                start: seam,
                end: seam + TAU,
            };
            let b = extrude(
                &[circle],
                [0.0, 0.0, 1.0],
                3.0 * r_sph,
                0.0,
                DraftCorner::Round,
                true,
            )
            .unwrap();
            apply_pose(&a, turned, shift);
            apply_pose(&b, turned, shift);
            let (ra, _) = a.to_record().unwrap();
            let (rb, _) = b.to_record().unwrap();
            let poles: Vec<[f64; 3]> = ra.vertices.iter().map(|v| v.point).collect();
            let (a, _) = Body::from_record(&ra, true).unwrap();
            let (b, _) = Body::from_record(&rb, true).unwrap();
            match boolean(a, b, BooleanOp::Subtract) {
                Ok(Some(res)) => {
                    let (rrec, _) = res.to_record().unwrap();
                    let (res_rt, _) = Body::from_record(&rrec, true).unwrap();
                    let chk_raw = res.check(CheckLevel::All).unwrap();
                    let chk = res_rt.check(CheckLevel::All).unwrap();
                    // Geometrically the cylinder misses both sphere poles by `g` (2e-5 or
                    // 1e-4, strictly above 1e-5 tolerance), so neither sphere pole vertex
                    // may be merged into a cylindrical face.
                    let mut pole_on_cyl = false;
                    for face in &rrec.faces {
                        if !matches!(face.surface, Surface::Cylinder { .. }) {
                            continue;
                        }
                        for lp in &face.loops {
                            let check_vtx = |vi: u32, pole_on_cyl: &mut bool| {
                                let pt = rrec.vertices[vi as usize].point;
                                for &pole in &poles {
                                    let d = ((pt[0] - pole[0]).powi(2)
                                        + (pt[1] - pole[1]).powi(2)
                                        + (pt[2] - pole[2]).powi(2))
                                    .sqrt();
                                    if d < 0.25 * g {
                                        *pole_on_cyl = true;
                                    }
                                }
                            };
                            match lp {
                                solidcore_record::brep::Loop::Edges { edges } => {
                                    for oe in edges {
                                        for vi in rrec.edges[oe.edge as usize].vertices {
                                            check_vtx(vi, &mut pole_on_cyl);
                                        }
                                    }
                                }
                                solidcore_record::brep::Loop::Vertex { vertex } => {
                                    check_vtx(*vertex, &mut pole_on_cyl);
                                }
                            }
                        }
                    }
                    if !chk.is_valid() {
                        failures.push(format!("{label} all_on={all_on}: invalid: {}", chk.text));
                    } else if !chk_raw.is_valid() {
                        failures.push(format!(
                            "{label} all_on={all_on}: raw invalid: {}",
                            chk_raw.text
                        ));
                    } else if pole_on_cyl {
                        failures.push(format!(
                            "{label} all_on={all_on}: cylinder face absorbed a sphere pole vertex"
                        ));
                    } else if res.solid_count().unwrap() != 1 {
                        failures.push(format!(
                            "{label} all_on={all_on}: expected 1 solid, got {}",
                            res.solid_count().unwrap()
                        ));
                    } else {
                        match res.volume(1e-7) {
                            Ok(vol) => {
                                let tol = want_vol * 1e-6;
                                if !vol.is_finite() || (vol - want_vol).abs() > tol {
                                    failures.push(format!(
                                        "{label} all_on={all_on}: vol={vol:.6}, want={want_vol:.6}"
                                    ));
                                }
                            }
                            Err(e) => {
                                failures.push(format!("{label} all_on={all_on}: volume err={e:?}"));
                            }
                        }
                    }
                }
                Ok(None) => failures.push(format!("{label} all_on={all_on}: unexpectedly empty")),
                Err(e) => failures.push(format!("{label} all_on={all_on}: err={e:?}")),
            }
        }
    }
    all_fixes();
    assert!(
        failures.is_empty(),
        "issue #31831 failed {} case(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #2963, the comment's ring and symmetric twenty-degree revolve cut.
/// Integrate pi*(outer^2-inner^2) dy; a linear radius from a to b over h
/// contributes h*(a*a+a*b+b*b)/3. The tool occupies 1/18 of a revolution.
#[allow(clippy::disallowed_methods)] // the test's operands and checks, not ops computing geometry
#[test]
fn cone_slot_cut_has_no_void_sided_sheet() {
    fn turned(points: &[[f64; 2]], angle: f64) -> Body {
        let half = if angle == TAU { 0.0 } else { angle / 2.0 };
        let point = |p: [f64; 2]| [p[0] * det::cos(half), p[1], p[0] * det::sin(half)];
        let profile: Vec<_> = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| Curve::Line {
                start: point(a),
                end: point(b),
            })
            .collect();
        revolve(&profile, [0.0; 3], [0.0, 1.0, 0.0], angle, true).unwrap()
    }
    all_fixes();
    let square_integral = |a: f64, b: f64, h: f64| h * (a * a + a * b + b * b) / 3.0;
    let stock = PI
        * (4.0 * (35.0 * 35.0 - 30.0 * 30.0) + square_integral(35.0, 32.5, 2.5)
            - 2.5 * 30.0 * 30.0
            + 3.5 * (32.5 * 32.5 - 30.0 * 30.0));
    for end in [32.5, 32.49885] {
        let ring = turned(
            &[
                [30.0, 0.0],
                [35.0, 0.0],
                [35.0, 4.0],
                [32.5, 6.5],
                [32.5, 10.0],
                [30.0, 10.0],
            ],
            TAU,
        );
        let tool = turned(
            &[[32.5, 0.0], [35.0, 0.0], [35.0, 4.0], [end, 6.5]],
            TAU / 18.0,
        );
        let result = boolean(ring, tool, BooleanOp::Subtract).unwrap().unwrap();
        let removed = PI / 18.0
            * (4.0 * 35.0 * 35.0 + square_integral(35.0, end, 2.5)
                - square_integral(32.5, end, 6.5));
        assert!(result.is_manifold_solid().unwrap());
        assert_eq!(result.solid_count().unwrap(), 1);
        assert!(
            near(volume(&result), stock - removed),
            "volume {}, expected {}",
            volume(&result),
            stock - removed
        );
        for point in [[33.75, 5.3, 0.0], [33.75, 5.2, 0.0]] {
            assert_eq!(
                result.classify_point(point).unwrap(),
                PointClass::Outside,
                "{point:?}"
            );
        }
        // At y=5.25 the stock radius is 33.75. The tool's outer radius is
        // (35+end)/2: equal for the coincident tool, but 33.749425 for the
        // perturbed tool. That leaves real stock up to its conical boundary.
        assert_eq!(
            result.classify_point([33.75, 5.25, 0.0]).unwrap(),
            if end == 32.5 {
                PointClass::Outside
            } else {
                PointClass::OnBoundary
            }
        );
    }
}

/// A circular loft with its tangent tip just off centre cuts a blind pocket into a box.
/// The loft's wall meets its whole tip row at one vertex. Its radius at height y in [0, 1]
/// is sqrt(1 - y²), independent of the tip's lateral shift, so it removes 2π/3 mm³.
#[test]
fn a_loft_cut_to_a_nearly_centred_tangent_tip_keeps_the_pole() {
    all_fixes();
    // Both fits used to change the tip's chart. The first opened the pole into a
    // revolution's small ring. The second kept the net but gave it a sphere definition.
    for ([x, z], [dx, dz]) in [([7.0, 3.0], [-1e-10, -2e-10]), ([0.0, 0.0], [2e-10, 1e-10])] {
        let block = make_box([x - 3.0, 0.0, z - 3.0], [6.0, 4.0, 6.0]).unwrap();
        let tip = [x + dx, 1.0, z + dz];
        let loft = solidcore_ops::sweep::loft_to_point_tangent(
            &[Curve::Arc {
                center: [x, 0.0, z],
                axis: [0.0, -1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
                radius: 1.0,
                start: 0.0,
                end: TAU,
            }],
            tip,
        )
        .unwrap();
        assert!(loft.check(CheckLevel::All).unwrap().is_valid());
        let cut = boolean(block, loft, BooleanOp::Subtract).unwrap().unwrap();

        // The box keeps its six faces, twelve edges and eight vertices. The pocket adds
        // one wall, a rim and a seam, and two vertices (the seam's ends on rim and tip).
        one_valid_solid_of_volume(&cut, [7, 14, 10], 144.0 - 2.0 * PI / 3.0, 1e-9);
        let record = cut.to_record().unwrap().0;
        assert_eq!(record.shells.len(), 1);
        assert_eq!(
            record
                .faces
                .iter()
                .filter(|f| matches!(f.surface, Surface::RationalSpline { .. }))
                .count(),
            1,
            "the wall keeps its rational spline at {tip:?}"
        );
        assert!(
            record.vertices.iter().any(|v| v.point == tip),
            "the cut keeps the exact pole at {tip:?}"
        );
    }
}

/// The difference of `block` and `tool`, checked as one valid solid of volume `want` (within
/// 1e-6 of it), or what went wrong.
fn one_valid_cut(block: Body, tool: Body, want: f64) -> Result<(), String> {
    let cut = match boolean(block, tool, BooleanOp::Subtract) {
        Ok(Some(cut)) => cut,
        Ok(None) => return Err("empty".into()),
        Err(e) => return Err(format!("{e:?}")),
    };
    let report = cut.check(CheckLevel::All).unwrap();
    if !report.is_valid() {
        return Err(format!("invalid:\n{}", report.text));
    }
    let solids = cut.solid_count().unwrap();
    let got = volume(&cut);
    if solids != 1 || (got - want).abs() > 1e-6 * want {
        return Err(format!("{solids} solids, volume {got}, want {want}"));
    }
    Ok(())
}

/// Twice the signed area of the polygon through `p`.
fn twice_area(p: &[(f64, f64)]) -> f64 {
    (0..p.len())
        .map(|i| {
            let ((ax, ay), (bx, by)) = (p[i], p[(i + 1) % p.len()]);
            ax * by - bx * ay
        })
        .sum()
}

/// tangency-labs/solidcraft#31988: a 30 x 30 block along z with a through pocket, one of whose
/// walls a cylinder of radius r = 7.55 about -y runs along, cut 22.5 long from y = 16 as
/// SolidCraft builds it (its seam at 0.6131 rad). The wall leans off the cylinder's side by a
/// hair, `lean`, over its length, and turns into a fillet tangent to it at one end.
///
/// - The first block (100 long, the cylinder through z = 25): the wall runs from (-r, -2) to
///   (-r + lean, 2), then a fillet of radius 1 (centre (-r + lean - 1, 2)) turns it into the
///   pocket's top at y = 3, its other sides x = -11 and y = -2. The cylinder's side touches
///   the wall at y = -2 and lies `lean` past it at y = 2, where the fillet starts.
/// - The second (400 long, the cylinder through z = 175): the pocket lies on +x, the wall
///   from (r - lean, -2.4) to (r, 2.4), then a fillet of radius 0.5 (centre (r + 0.5, 2.4),
///   135° to 180°) and two lines back to the wall's foot. The cylinder's side lies `lean` past
///   the wall at its foot.
///
/// The plane leans off the axis's direction by `lean / 4.0` rad (`lean / 4.8`), past the
/// parallel test's 3.6e-8, and cut the wall in an ellipse of major radius r over that angle
/// (1.5e7 mm at 2e-6): trimmed to the face, a hairpin round the generator whose tip's
/// radius of curvature is r² over the major, 3.8e-6 mm, that the check refused as a cusp.
/// Up to the contact tolerance the plane holds the generator, as a parallel plane a hair off
/// the wall does, and the two touch along it: the cut is one valid solid, the block less the
/// pocket's prism and the 21.5 of the cylinder inside the block (the sliver past the wall,
/// under (4/3) √(2r) lean^1.5 · 4 = 4e-8 mm³, is within the volume's 1e-6).
#[test]
fn a_cylinder_cut_along_a_pocket_wall_leaning_a_hair_into_it_at_a_fillet_is_valid() {
    let r = 7.55;
    let v = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let square = || {
        Loop2::polygon(&[
            v(-15.0, -15.0),
            v(15.0, -15.0),
            v(15.0, 15.0),
            v(-15.0, 15.0),
        ])
    };
    let tool = |z: f64| {
        let circle = [Curve::Arc {
            center: [0.0, 16.0, z],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.6131,
            end: 0.6131 + TAU,
        }];
        extrude(
            &circle,
            [0.0, -1.0, 0.0],
            22.5,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let bore = PI * r * r * 21.5;
    let mut failures = Vec::new();
    for lean in [0.0, 2e-6] {
        let (x0, cx) = (-r + lean, -r + lean - 1.0);
        // clockwise, a hole
        let pocket = Loop2 {
            segs: vec![
                line(v(-r, -2.0), v(-11.0, -2.0)),
                line(v(-11.0, -2.0), v(-11.0, 3.0)),
                line(v(-11.0, 3.0), v(cx, 3.0)),
                Seg2::Arc {
                    center: v(cx, 2.0),
                    radius: 1.0,
                    start: PI / 2.0,
                    sweep: -PI / 2.0,
                },
                line(v(x0, 2.0), v(-r, -2.0)),
            ],
        };
        let region = Region2 {
            outer: square(),
            holes: vec![pocket],
        };
        let block = extrude_planar_regions(&Plane::XY, &[region], -50.0, 50.0).unwrap();
        // the pocket: its polygon to the fillet's chord, and the fillet's segment beyond it
        let area = twice_area(&[
            (-11.0, -2.0),
            (-r, -2.0),
            (x0, 2.0),
            (cx, 3.0),
            (-11.0, 3.0),
        ]) / 2.0
            + (PI / 4.0 - 0.5);
        let want = 30.0 * 30.0 * 100.0 - 100.0 * area - bore;
        if let Err(e) = one_valid_cut(block, tool(25.0), want) {
            failures.push(format!("fillet end, lean {lean}: {e}"));
        }
    }
    for lean in [0.0, 6e-7] {
        let (c, rf) = ((r + 0.5, 2.4), 0.5);
        // the fillet's end at 135°: cos and sin there are -1/√2 and 1/√2
        let h = rf * std::f64::consts::FRAC_1_SQRT_2;
        let corner = (c.0 - h, c.1 + h);
        let (foot, apex) = ((r - lean, -2.4), (8.15, 3.2071));
        // clockwise, a hole: round the fillet, out to the apex, down to the wall's foot
        let pocket = Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: v(c.0, c.1),
                    radius: rf,
                    start: PI,
                    sweep: -PI / 4.0,
                },
                line(v(corner.0, corner.1), v(apex.0, apex.1)),
                line(v(apex.0, apex.1), v(foot.0, foot.1)),
                line(v(foot.0, foot.1), v(r, 2.4)),
            ],
        };
        let region = Region2 {
            outer: square(),
            holes: vec![pocket],
        };
        let block = extrude_planar_regions(&Plane::XY, &[region], -200.0, 200.0).unwrap();
        // the polygon to the fillet's chord, and the fillet's segment beyond it
        let segment = rf * rf * (PI / 4.0 - std::f64::consts::FRAC_1_SQRT_2) / 2.0;
        let area = twice_area(&[(r, 2.4), foot, apex, corner]) / 2.0 + segment;
        let want = 30.0 * 30.0 * 400.0 - 400.0 * area - bore;
        if let Err(e) = one_valid_cut(block, tool(175.0), want) {
            failures.push(format!("far end, lean {lean}: {e}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #32155: two linked tori (A about Z at origin with R=30*s, r=15*s; B revolved from the
/// circle at (60*s, 0, 0) in XY around (30*s, 0, 0) along +Y) touch tangentially along two
/// circles and share no volume. Their intersection must come back empty (`Ok(None)`) at every
/// scale and pose, even though B's seam circle meets the first contact circle at (45*s, 0, 0)
/// and starts/ends at (75*s, 0, 0).
#[test]
fn issue_32155_linked_tori_touching_along_two_circles_intersect_empty() {
    use solidcore::math::det::DetMath;
    use solidcore_ops::make_torus;
    use solidcore_ops::sweep::{revolve, Curve};

    let turn_xf = |shift: [f64; 3], turned: bool| -> [[f64; 4]; 4] {
        if !turned {
            return [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [shift[0], shift[1], shift[2], 1.0],
            ];
        }
        // Rigid rotation about (1, 2, 2)/3 by 0.7 rad, followed by translation `shift`.
        let (ux, uy, uz) = (1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0);
        let (c, s) = (0.7_f64.det_cos(), 0.7_f64.det_sin());
        let t = 1.0 - c;
        [
            [
                t * ux * ux + c,
                t * ux * uy + s * uz,
                t * ux * uz - s * uy,
                0.0,
            ],
            [
                t * uy * ux - s * uz,
                t * uy * uy + c,
                t * uy * uz + s * ux,
                0.0,
            ],
            [
                t * uz * ux + s * uy,
                t * uz * uy - s * ux,
                t * uz * uz + c,
                0.0,
            ],
            [shift[0], shift[1], shift[2], 1.0],
        ]
    };

    let far = [100_000.0, -200_000.0, 50_000.0];
    let cases: &[(&str, f64, bool, [f64; 3])] = &[
        ("scale 0.01 origin", 0.01, false, [0.0; 3]),
        ("scale 0.01 turned", 0.01, true, [0.0; 3]),
        ("scale 0.01 far", 0.01, false, far),
        ("scale 0.01 turned+far", 0.01, true, far),
        ("scale 1 origin", 1.0, false, [0.0; 3]),
        ("scale 1 turned", 1.0, true, [0.0; 3]),
        ("scale 1 far", 1.0, false, far),
        ("scale 1 turned+far", 1.0, true, far),
        ("scale 1000 origin", 1000.0, false, [0.0; 3]),
        ("scale 1000 turned", 1000.0, true, [0.0; 3]),
        ("scale 1000 far", 1000.0, false, far),
        ("scale 1000 turned+far", 1000.0, true, far),
    ];

    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names().iter().copied())
                .unwrap();
        }
        for &(label, s, turned, shift) in cases {
            let a = make_torus([0.0; 3], 30.0 * s, 15.0 * s).unwrap();
            let b = revolve(
                &[Curve::Arc {
                    center: [60.0 * s, 0.0, 0.0],
                    axis: [0.0, 0.0, -1.0],
                    reference: [1.0, 0.0, 0.0],
                    radius: 15.0 * s,
                    start: 0.0,
                    end: 2.0 * PI,
                }],
                [30.0 * s, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                2.0 * PI,
                true,
            )
            .unwrap();
            if turned || shift != [0.0; 3] {
                let xf = turn_xf(shift, turned);
                a.transform(&xf).unwrap();
                b.transform(&xf).unwrap();
            }
            match boolean(a, b, BooleanOp::Intersect) {
                Ok(None) => {}
                Ok(Some(res)) => {
                    let vol = res.volume(1e-7).unwrap_or(f64::NAN);
                    failures.push(format!(
                        "{label} all_on={all_on}: expected empty intersection, got body vol={vol}"
                    ));
                }
                Err(e) => failures.push(format!("{label} all_on={all_on}: err={e:?}")),
            }
        }
    }
    all_fixes();
    assert!(
        failures.is_empty(),
        "#32155 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// solidcraft#32310: uniting a trimmed `SurfOfExtrusion` (`anal_uv_domain.v = [0, 20]`,
/// trimmed to `uv_domain.v = [5, 20]`) with a perpendicular plane at `z = 5 - 1e-6`
/// (within `zone_tol = 1e-5` outside `uv_domain.v`) must not fail with
/// `Unported("SmFace handle of a surface's face")` when `face_intersect_breps_cached`
/// drops cap/band samples onto the face-owned evaluation surfaces.
#[test]
fn issue_32310_trimmed_surf_of_extrusion_union_within_boundary_tol() {
    all_fixes();

    let arch = |[x, y, z]: [f64; 3], width: f64, height: f64, depth: f64| -> Body {
        extrude(
            &[
                Curve::Nurbs {
                    degree: 3,
                    points: vec![
                        [x, y, z, 1.0],
                        [x + width / 3.0, y + height, z, 1.0],
                        [x + 2.0 * width / 3.0, y + 0.75 * height, z, 1.0],
                        [x + width, y, z, 1.0],
                    ],
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                },
                Curve::Line {
                    start: [x + width, y, z],
                    end: [x, y, z],
                },
            ],
            [0.0, 0.0, 1.0],
            depth,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };

    let trimmed_arch = || -> Body {
        let a = arch([0.0; 3], 30.0, 8.0, 20.0);
        let cutter = make_box([-5.0, -5.0, -1.0], [40.0, 20.0, 6.0]).unwrap();
        boolean(a, cutter, BooleanOp::Subtract).unwrap().unwrap()
    };

    let box_at = |z0: f64| -> Body {
        extrude(
            &[
                Curve::Line {
                    start: [5.0, -2.0, z0],
                    end: [25.0, -2.0, z0],
                },
                Curve::Line {
                    start: [25.0, -2.0, z0],
                    end: [25.0, 10.0, z0],
                },
                Curve::Line {
                    start: [25.0, 10.0, z0],
                    end: [5.0, 10.0, z0],
                },
                Curve::Line {
                    start: [5.0, 10.0, z0],
                    end: [5.0, -2.0, z0],
                },
            ],
            [0.0, 0.0, 1.0],
            10.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };

    // Exact closed-form volume:
    // arch x(t) = 30 t, y(t) = 24 t (1-t)^2 + 18 t^2 (1-t) => area = 105, trimmed z in [5, 20] => V_a = 1575.
    // box x in [5, 25], y in [-2, 10], z in [z0, z0+10] => V_b = 2400.
    // Overlap area for t in [1/6, 5/6] is 805 / 9; overlap depth is min(20, z0+10) - max(5, z0).
    let exact_box_union_vol = |z0: f64| -> f64 {
        let overlap_z = (z0 + 10.0).min(20.0) - z0.max(5.0);
        1575.0 + 2400.0 - overlap_z * (805.0 / 9.0)
    };

    // Control 1: strictly interior bottom plane z = 8.0.
    let interior = boolean(trimmed_arch(), box_at(8.0), BooleanOp::Union)
        .unwrap()
        .unwrap();
    assert!(interior.check(CheckLevel::All).unwrap().is_valid());
    let v_int = interior.volume(1e-8).unwrap();
    assert!(
        (v_int - exact_box_union_vol(8.0)).abs() < 1e-4,
        "interior vol={v_int} vs {}",
        exact_box_union_vol(8.0)
    );

    // Control 2: record round-trip at z = 5 - 1e-6.
    let (ra, _) = trimmed_arch().to_record().unwrap();
    let (rb, _) = box_at(5.0 - 1e-6).to_record().unwrap();
    let (ba, _) = Body::from_record(&ra, true).unwrap();
    let (bb, _) = Body::from_record(&rb, true).unwrap();
    let rec = boolean(ba, bb, BooleanOp::Union).unwrap().unwrap();
    assert!(rec.check(CheckLevel::All).unwrap().is_valid());
    let v_rec = rec.volume(1e-8).unwrap();
    assert!(
        (v_rec - exact_box_union_vol(5.0 - 1e-6)).abs() < 1e-4,
        "record vol={v_rec} vs {}",
        exact_box_union_vol(5.0 - 1e-6)
    );

    // Direct unions near the trimmed boundary (just outside, at, and just inside uv_domain.v = [5, 20]).
    for z0 in [5.0 - 1e-6, 5.0, 5.0 + 1e-6] {
        let res = boolean(trimmed_arch(), box_at(z0), BooleanOp::Union)
            .unwrap_or_else(|e| panic!("direct arch+box union at z0={z0} failed: {e:?}"))
            .unwrap();
        let rep = res.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "direct arch+box z0={z0}: {}", rep.text);
        let got = res.volume(1e-8).unwrap();
        let want = exact_box_union_vol(z0);
        assert!(
            (got - want).abs() < 1e-4,
            "direct arch+box z0={z0}: vol={got} vs want={want}"
        );
    }

    // Two spline arches meeting at z = 5 - 1e-6.
    let second_arch = arch([5.0, 0.0, 5.0 - 1e-6], 20.0, 10.0, 10.0);
    let two_arches = boolean(trimmed_arch(), second_arch, BooleanOp::Union)
        .unwrap_or_else(|e| panic!("direct arch+arch union failed: {e:?}"))
        .unwrap();
    let rep = two_arches.check(CheckLevel::All).unwrap();
    assert!(rep.is_valid(), "direct arch+arch: {}", rep.text);
    // Compare directly against record-round-tripped control for the two-arch union.
    let (ra2, _) = trimmed_arch().to_record().unwrap();
    let (rb2, _) = arch([5.0, 0.0, 5.0 - 1e-6], 20.0, 10.0, 10.0)
        .to_record()
        .unwrap();
    let (ba2, _) = Body::from_record(&ra2, true).unwrap();
    let (bb2, _) = Body::from_record(&rb2, true).unwrap();
    let rec2 = boolean(ba2, bb2, BooleanOp::Union).unwrap().unwrap();
    let v_direct2 = two_arches.volume(1e-8).unwrap();
    let v_rec2 = rec2.volume(1e-8).unwrap();
    assert!(
        (v_direct2 - v_rec2).abs() < 1e-4,
        "arch+arch vol={v_direct2} vs record={v_rec2}"
    );
}

/// A block with a twisted leg on top, and a cut behind the block whose lower front edge lies on
/// the block's upper back edge, end for end.
///
/// The block is the hexagon (0, 0), (94.5, 0), (94.5, 20), (57.25, 21), (37.25, 21), (0, 20)
/// extruded from z = 0 to 50. The leg is the ruled loft from the rectangle 47 × 21 about
/// c = (47.25, 10.5) at z = 50 to the same rectangle at z = 80 turned by a = 5° about c (its
/// x axis along (cos a, -sin a)). The cut is the box x 37.25..57.25, y 21..30, z 50..85: its
/// edge from (37.25, 21, 50) to (57.25, 21, 50) is the edge between the block's back face and
/// the leg's back face.
///
/// At the height fraction s (z = 50 + 30 s) the point (u, v) of the rectangle, measured from c,
/// stands at
///
/// ```text
/// x = 47.25 + κ u + s v sin a,    y = 10.5 - s u sin a + κ v,    κ(s) = 1 - s + s cos a
/// ```
///
/// On the leg's back face (v = 10.5), y - 21 = s sin a (u* - u) with u* = -10.5 tan(a / 2): the
/// face crosses the cut's front plane y = 21 along the edge (s = 0) and along the ruling u = u*,
/// which starts at (47.25 + u*, 21, 50) = (46.7916, 21, 50), inside the edge. The leg stands
/// behind y = 21 for u < u*, and the cut takes that part from x = 37.25 on, where
/// u = `u_L(s)` = (-10 - 10.5 s sin a) / κ. With dx = κ du along the back face, the section the
/// cut removes at s has the area
///
/// ```text
/// A(s) = ∫ (y - 21) dx = s sin a κ (u* - u_L)² / 2    (u from u_L to u*)
/// ```
///
/// and the cut removes 30 ∫₀¹ A(s) ds = 67.584454 mm³ (Simpson's rule on 1024 intervals; 64
/// intervals agree to 4e-11). The block's back face stops at z = 50 and the leg's other faces
/// stay in front of y = 21 or left of x = 37.25, so nothing else is removed. The body before
/// the cut is the block, 1947.25 × 50, and the leg, 47 × 21 × 30 × (2 + cos a) / 3 (the
/// section's area is 47 × 21 × ((1 - s)² + 2 s (1 - s) cos a + s²)).
///
/// The ruling ends on the cut's edge and on the body's edge, a coincident line edge pair, which
/// it crosses at 88°. Without a vertex there the leg's back face was not split along the ruling,
/// one class was given to the whole face and the cut was refused ("the intersection loop is left
/// open across the cut").
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_cut_along_a_body_edge_splits_the_twisted_face_that_crosses_its_front_plane() {
    all_fixes();
    let removed = leg_part_behind(0.0, 0.0);
    assert!((removed - 67.584_454).abs() < 1e-6, "{removed}");
    let (before, cut) = twisted_leg_on_block_cut(0.0, 0.0);
    let cut = cut.unwrap();
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(cut.solid_count().unwrap(), 1);
    // (the integrator at 1e-10 of 126 935 mm³ is good to 1.3e-5 mm³)
    let got = cut.volume(1e-10).unwrap();
    println!("removed {:.6}, closed form {removed:.6}", before - got);
    assert!(
        (before - got - removed).abs() < 1e-4,
        "removed {}, closed form {removed}",
        before - got
    );
}

/// The block with the twisted leg of
/// [`a_cut_along_a_body_edge_splits_the_twisted_face_that_crosses_its_front_plane`], its
/// closed-form volume, and what the cut by the box x 37.25..57.25, y 21 + `dy`..30,
/// z 50 + `dz`..85 gives.
#[allow(clippy::disallowed_methods)] // the test's operand geometry
fn twisted_leg_on_block_cut(dy: f64, dz: f64) -> (f64, Result<Body, Error>) {
    let (sin_a, cos_a) = 5f64.to_radians().sin_cos();
    let closed = |points: &[[f64; 3]]| -> Vec<Curve> {
        (0..points.len())
            .map(|i| Curve::Line {
                start: points[i],
                end: points[(i + 1) % points.len()],
            })
            .collect()
    };
    let block = extrude(
        &closed(&[
            [0.0, 0.0, 0.0],
            [94.5, 0.0, 0.0],
            [94.5, 20.0, 0.0],
            [57.25, 21.0, 0.0],
            [37.25, 21.0, 0.0],
            [0.0, 20.0, 0.0],
        ]),
        [0.0, 0.0, 1.0],
        50.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let corners = [[-23.5, -10.5], [23.5, -10.5], [23.5, 10.5], [-23.5, 10.5]];
    let bottom = corners.map(|[u, v]| [47.25 + u, 10.5 + v, 50.0]);
    let top = corners.map(|[u, v]| {
        [
            47.25 + u * cos_a + v * sin_a,
            10.5 - u * sin_a + v * cos_a,
            80.0,
        ]
    });
    let leg = solidcore_ops::sweep::loft(&[closed(&bottom), closed(&top)], 1, true).unwrap();
    let body = boolean(block, leg, BooleanOp::Union).unwrap().unwrap();
    let before = 1947.25 * 50.0 + 47.0 * 21.0 * 30.0 * (2.0 + cos_a) / 3.0;
    assert!(near(volume(&body), before), "{}, {before}", volume(&body));
    let tool = make_box([37.25, 21.0 + dy, 50.0 + dz], [20.0, 9.0 - dy, 35.0 - dz]).unwrap();
    let cut = boolean(body, tool, BooleanOp::Subtract).map(|b| b.unwrap());
    (before, cut)
}

/// The volume of that leg behind y = 21 + `dy`, from x = 37.25 to 57.25 and above
/// z = 50 + `dz`: what the cut removes. With g(u) = s sin a (u* - u) - `dy` the leg's back
/// face stands g(u) behind the cut's front plane, and the section at s is
///
/// ```text
/// A(s) = ∫ max(g, 0) κ du = κ (g(u_L)² - max(g(u_R), 0)²) / (2 s sin a),    g(u_L) > 0
/// ```
///
/// between `u_L` and `u_R`, where x is 37.25 and 57.25 (u = (x - 47.25 - 10.5 s sin a) / κ), and
/// 0 where `g(u_L)` <= 0. A(0) is 20 max(-`dy`, 0). The integral over s from max(`dz`, 0) / 30
/// to 1 is the midpoint rule on 200 000 intervals graded as t³ towards the lower end, where A
/// has a kink for `dy` other than 0; 400 000 intervals agree to 2e-10 mm³.
#[allow(clippy::disallowed_methods)] // the test's closed form
fn leg_part_behind(dy: f64, dz: f64) -> f64 {
    let a = 5f64.to_radians();
    let (sin_a, cos_a) = a.sin_cos();
    let u_star = -10.5 * (a / 2.0).tan();
    let area = |s: f64| {
        let kappa = 1.0 - s + s * cos_a;
        let u_at = |x: f64| (x - 47.25 - 10.5 * s * sin_a) / kappa;
        let g = |u: f64| s * sin_a * (u_star - u) - dy;
        let left = g(u_at(37.25));
        if left <= 0.0 {
            return 0.0;
        }
        let right = g(u_at(57.25)).max(0.0);
        kappa * (left * left - right * right) / (2.0 * s * sin_a)
    };
    let s0 = (dz / 30.0).max(0.0);
    let n = 200_000;
    let at = |i: i32| s0 + (1.0 - s0) * (f64::from(i) / f64::from(n)).powi(3);
    30.0 * (0..n)
        .map(|i| area(0.5 * (at(i) + at(i + 1))) * (at(i + 1) - at(i)))
        .sum::<f64>()
}

/// The same cut moved by less than the intersection tolerance (2e-5 mm here): back in y, where
/// the cut's front plane leaves the block's back face and the two edges are no pair, and down
/// in z, where the two edges are still a pair and the leg's ruling still ends on it. The
/// removed volume is [`leg_part_behind`]'s, worked out before the run: 67.584304 and 67.579954
/// for 5e-7 and 1.5e-5 back, 67.584454 for both moves down. Forward in y, the plane is inside the
/// body and the box still stands on the block: 67.584604, 67.585954 and 67.587454 for 5e-7,
/// 5e-6 and 1e-5.
#[test]
fn a_cut_a_fraction_of_the_tolerance_off_a_body_edge_splits_the_twisted_face() {
    all_fixes();
    for (dy, dz, want) in [
        (5e-7, 0.0, 67.584_304),
        (1.5e-5, 0.0, 67.579_954),
        (0.0, -5e-7, 67.584_454),
        (0.0, -1.5e-5, 67.584_454),
        // forward, into the body (SolidCraft #37496): these removed nothing
        (-5e-7, 0.0, 67.584_604),
        (-5e-6, 0.0, 67.585_954),
        (-1e-5, 0.0, 67.587_454),
    ] {
        let removed = leg_part_behind(dy, dz);
        assert!((removed - want).abs() < 1e-6, "{dy} {dz}: {removed}");
        let (before, cut) = twisted_leg_on_block_cut(dy, dz);
        let cut = cut.unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{dy} {dz}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1);
        let got = before - cut.volume(1e-10).unwrap();
        println!("dy {dy:e} dz {dz:e}: removed {got:.6}, closed form {removed:.6}");
        assert!((got - removed).abs() < 1e-4, "{dy} {dz}: {got}, {removed}");
    }
}

/// The part of a ruled loft inside a box: the loft runs from the convex polygon `bottom` at
/// `z0` to `top` at `z1`, corner to corner, and the box reaches from the corner `lo` to `hi`. The section at the height fraction s is the polygon of the points
/// (1 - s) `bottom` + s `top`; it is clipped to the box in x and y (Sutherland and Hodgman) and
/// its area (the shoelace formula) summed by the midpoint rule on 200 000 intervals graded as t³
/// towards the lower end, where the area has a kink.
fn ruled_loft_in_box(
    (bottom, z0): (&[[f64; 2]], f64),
    (top, z1): (&[[f64; 2]], f64),
    lo: [f64; 3],
    hi: [f64; 3],
) -> f64 {
    let clip = |points: &[[f64; 2]], inside: &dyn Fn([f64; 2]) -> f64| -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        for i in 0..points.len() {
            let (p, q) = (points[i], points[(i + 1) % points.len()]);
            let (dp, dq) = (inside(p), inside(q));
            if dp >= 0.0 {
                out.push(p);
            }
            if (dp >= 0.0) != (dq >= 0.0) {
                let t = dp / (dp - dq);
                out.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
            }
        }
        out
    };
    let area = |s: f64| -> f64 {
        let mut section: Vec<[f64; 2]> = bottom
            .iter()
            .zip(top)
            .map(|(b, t)| [b[0] + s * (t[0] - b[0]), b[1] + s * (t[1] - b[1])])
            .collect();
        section = clip(&section, &|p| p[0] - lo[0]);
        section = clip(&section, &|p| hi[0] - p[0]);
        section = clip(&section, &|p| p[1] - lo[1]);
        section = clip(&section, &|p| hi[1] - p[1]);
        // (from the box's corner, so the products carry no rounding of the coordinates' size)
        let at = |i: usize| {
            let p = section[i % section.len()];
            [p[0] - lo[0], p[1] - lo[1]]
        };
        0.5 * (0..section.len())
            .map(|i| at(i)[0] * at(i + 1)[1] - at(i + 1)[0] * at(i)[1])
            .sum::<f64>()
    };
    let s0 = ((lo[2] - z0) / (z1 - z0)).max(0.0);
    let s1 = ((hi[2] - z0) / (z1 - z0)).min(1.0);
    let n = 200_000;
    let at = |i: i32| {
        let t = f64::from(i) / f64::from(n);
        s0 + (s1 - s0) * t * t * t
    };
    (z1 - z0)
        * (0..n)
            .map(|i| area(0.5 * (at(i) + at(i + 1))) * (at(i + 1) - at(i)))
            .sum::<f64>()
}

/// SolidCraft #37439: a box cuts a twisted leg on a block, and its front plane stands 5e-7 to
/// 5e-6 inside the block's upper back edge, which is the foot of the leg's back face. The leg's
/// back face crosses that plane along a curve that runs a few 1e-6 above the foot for most of
/// its length, so near the foot the two faces are nearly parallel. Read by stepping off the foot, the
/// wedge of the leg behind the plane lay in front of the box, and the cut returned the body whole
/// without an error. The wedge's other edges, where the box's sides and the curve cut it at a
/// clear angle, put it in the box.
///
/// Three cuts: the issue's, whose box also starts 5e-5 below the foot, and two of a
/// 40 × 20 × 10 block with a leg turned by 5°. The removed volume is [`ruled_loft_in_box`]'s;
/// the box takes at most 1e-8 mm³ of the block itself. The issue's independent integration gives
/// 45036.711423 - 45032.343414 = 4.368009 for the first.
#[test]
fn a_cut_a_hair_inside_the_foot_of_a_twisted_face_takes_the_wedge_behind_it() {
    all_fixes();
    let small_block = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 19.0],
        [30.0, 20.0],
        [10.0, 20.0],
        [0.0, 19.0],
    ];
    let small_foot = [[5.0, 0.0], [35.0, 0.0], [35.0, 20.0], [5.0, 20.0]];
    let small_top = [
        [4.185522101, 1.34538916],
        [34.071363044, -1.269283122],
        [35.814477899, 18.65461084],
        [5.928636956, 21.269283122],
    ];
    let issue_block = [
        [0.0, 0.0],
        [57.01661246716548, 0.0],
        [57.01661246716548, 18.877850550912818],
        [41.336553806475415, 19.871421632539807],
        [12.705218703001277, 19.871421632539807],
        [0.0, 18.877850550912818],
    ];
    let issue_foot = [
        [2.65454240763766, 6.304239183846634],
        [54.84658385280413, 6.304239183846634],
        [54.84658385280413, 19.871421632539807],
        [2.65454240763766, 19.871421632539807],
    ];
    let issue_top = [
        [3.3192761033589786, 4.1285309037737745],
        [55.32554262441866, 8.528239161656533],
        [54.181850157082806, 22.047129912612665],
        [2.175583636023129, 17.647421654729907],
    ];
    let closed = |points: &[[f64; 2]], z: f64| -> Vec<Curve> {
        (0..points.len())
            .map(|i| {
                let (p, q) = (points[i], points[(i + 1) % points.len()]);
                Curve::Line {
                    start: [p[0], p[1], z],
                    end: [q[0], q[1], z],
                }
            })
            .collect()
    };
    for (block, foot, top, [z0, z1], corner, size, want) in [
        (
            issue_block,
            issue_foot,
            issue_top,
            [32.39869096099105, 44.82105199493989],
            [15.56835221334869, 19.87142113253981, 32.398640960991045],
            [20.0419345724319, 11.922852979523883, 7.453466620369303],
            4.368_009,
        ),
        (
            small_block,
            small_foot,
            small_top,
            [10.0, 30.0],
            [8.0, 20.0 - 2e-6, 10.0],
            [24.0, 8.0, 25.0],
            64.467_972,
        ),
        (
            small_block,
            small_foot,
            small_top,
            [10.0, 30.0],
            [10.0, 20.0 - 5e-6, 10.0],
            [20.0, 8.0, 25.0],
            44.990_792,
        ),
    ] {
        let hi = [0, 1, 2].map(|i| corner[i] + size[i]);
        let removed = ruled_loft_in_box((&foot, z0), (&top, z1), corner, hi);
        assert!((removed - want).abs() < 1e-6, "{removed}, {want}");
        let base = extrude(
            &closed(&block, 0.0),
            [0.0, 0.0, 1.0],
            z0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let leg =
            solidcore_ops::sweep::loft(&[closed(&foot, z0), closed(&top, z1)], 1, true).unwrap();
        let body = boolean(base, leg, BooleanOp::Union).unwrap().unwrap();
        let before = body.volume(1e-10).unwrap();
        let cut = boolean(body, make_box(corner, size).unwrap(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{corner:?}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1);
        let got = before - cut.volume(1e-10).unwrap();
        println!("{corner:?}: removed {got:.6}, integral {removed:.6}");
        assert!((got - removed).abs() < 1e-4, "{corner:?}: {got}, {removed}");
    }
}

/// SolidCraft #32272: cutting a scale-1000 torus (`R = 30000, r = 8000`) with a plane a
/// small distance `g` (`-0.00002` to `+0.001`) off its seam meridian plane `y = 0` must
/// succeed and pass `CheckLevel::All` without tying the cut curve onto the seam circle.
#[test]
fn issue_32272_torus_cut_near_seam_meridian_at_scale_1000() {
    use solidcore_ops::{make_box, make_torus};

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    // Exact volume of the torus `(R, r)` on the half-space `y <= g` for `|g| << R - r`:
    // half-torus `pi^2 R r^2` plus the two near-meridian slices `2 pi r^2 g` (quadratic
    // correction is `O(g^2 / (R - r)^2) < 1e-13`).
    let exact_vol = |big_r: f64, small_r: f64, g: f64| -> f64 {
        PI * PI * big_r * small_r * small_r + 2.0 * PI * small_r * small_r * g
    };

    let apply_pt = |m: &[[f64; 4]; 4], p: [f64; 3]| -> [f64; 3] {
        [
            m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + m[3][0],
            m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + m[3][1],
            m[0][2] * p[0] + m[1][2] * p[1] + m[2][2] * p[2] + m[3][2],
        ]
    };
    let apply_dir = |m: &[[f64; 4]; 4], d: [f64; 3]| -> [f64; 3] {
        [
            m[0][0] * d[0] + m[1][0] * d[1] + m[2][0] * d[2],
            m[0][1] * d[0] + m[1][1] * d[1] + m[2][1] * d[2],
            m[0][2] * d[0] + m[1][2] * d[1] + m[2][2] * d[2],
        ]
    };

    // Verify the cut actually lies at local plane `y = g` (and was not collapsed onto `y = 0`):
    // both planar cut faces and all of their loop vertices must sit on `y_local = g` within
    // `1e-6`, with vertex tolerances staying at normal intersection tolerance (`<= 2.5e-5`,
    // not bloated onto the seam vertex).
    let check_cut_plane =
        |res: &Body, origin: [f64; 3], y_axis: [f64; 3], g: f64| -> Result<(), String> {
            use solidcore_record::brep::{Loop, Surface};
            let (rec, _) = res.to_record().unwrap();
            let y_local = |p: [f64; 3]| -> f64 {
                (p[0] - origin[0]) * y_axis[0]
                    + (p[1] - origin[1]) * y_axis[1]
                    + (p[2] - origin[2]) * y_axis[2]
            };
            let mut planar_faces = 0usize;
            for face in &rec.faces {
                let (Surface::Plane {
                    origin: plane_origin,
                    ..
                }
                | Surface::PlaneThrough {
                    origin: plane_origin,
                    ..
                }) = face.surface
                else {
                    continue;
                };
                planar_faces += 1;
                let py = y_local(plane_origin);
                if (py - g).abs() > 1e-6 {
                    return Err(format!("planar cut face at y_local={py:.9} vs g={g}"));
                }
                for lp in &face.loops {
                    let Loop::Edges { edges } = lp else {
                        continue;
                    };
                    for oe in edges {
                        let edge = &rec.edges[oe.edge as usize];
                        for &vi in &edge.vertices {
                            let v = &rec.vertices[vi as usize];
                            let vy = y_local(v.point);
                            if (vy - g).abs() > 1e-6 {
                                return Err(format!("cut vertex {vi} at y_local={vy:.9} vs g={g}"));
                            }
                            if v.tolerance > 2.5e-5 {
                                return Err(format!(
                                    "cut vertex {vi} tolerance bloated to {:e}",
                                    v.tolerance
                                ));
                            }
                        }
                    }
                }
            }
            if planar_faces != 2 {
                return Err(format!("expected 2 planar cut faces, got {planar_faces}"));
            }
            Ok(())
        };

    let mut failures = Vec::new();
    let big_r = 30_000.0_f64;
    let small_r = 8_000.0_f64;
    let half = 46_000.0_f64;

    // Origin pose: all failing offsets from #32272 plus neighbouring controls.
    for &g in &[
        -0.0001_f64,
        -0.00002,
        0.0,
        0.00002,
        0.0001,
        0.0002,
        0.0005,
        0.001,
        0.003,
    ] {
        let torus = make_torus([0.0, 0.0, 0.0], big_r, small_r).unwrap();
        let cutter = make_box([-half, g, -half], [2.0 * half, half - g, 2.0 * half]).unwrap();
        match boolean(torus, cutter, BooleanOp::Subtract) {
            Ok(Some(res)) => {
                let res = rt(&res);
                let report = res.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = res.volume(1e-7).unwrap();
                    let want = exact_vol(big_r, small_r, g);
                    if !got.is_finite() || (got - want).abs() > 1e-7 * want {
                        failures.push(format!("origin g={g}: vol={got:.6} vs want={want:.6}"));
                    }
                    if let Err(msg) = check_cut_plane(&res, [0.0; 3], [0.0, 1.0, 0.0], g) {
                        failures.push(format!("origin g={g}: {msg}"));
                    }
                } else {
                    failures.push(format!("origin g={g}: invalid: {}", report.text));
                }
            }
            Ok(None) => failures.push(format!("origin g={g}: empty result")),
            Err(e) => failures.push(format!("origin g={g}: boolean failed: {e:?}")),
        }
    }

    // Turned, far, and turned+far poses matching all 12 rows of #32272's affected table.
    let rot_a = solidcore_ops::affine::rotation([0.0, 0.0, 0.0], [1.0, 2.0, 3.0], 0.7).unwrap();
    let rot_b = solidcore_ops::affine::rotation([0.0, 0.0, 0.0], [-2.0, 1.0, 0.5], 1.1).unwrap();
    let shift = solidcore_ops::affine::translation([100_000.0, -200_000.0, 50_000.0]).unwrap();
    for &(pose, do_turn, do_shift) in &[
        ("turned", true, false),
        ("far", false, true),
        ("turned+far", true, true),
    ] {
        let mut pose_origin = [0.0_f64; 3];
        let mut pose_y = [0.0_f64, 1.0, 0.0];
        if do_turn {
            pose_origin = apply_pt(&rot_b, apply_pt(&rot_a, pose_origin));
            pose_y = apply_dir(&rot_b, apply_dir(&rot_a, pose_y));
        }
        if do_shift {
            pose_origin = apply_pt(&shift, pose_origin);
        }
        for &g in &[-0.00002_f64, 0.00002, 0.0001] {
            let torus = make_torus([0.0, 0.0, 0.0], big_r, small_r).unwrap();
            let cutter = make_box([-half, g, -half], [2.0 * half, half - g, 2.0 * half]).unwrap();
            if do_turn {
                torus.transform(&rot_a).unwrap();
                torus.transform(&rot_b).unwrap();
                cutter.transform(&rot_a).unwrap();
                cutter.transform(&rot_b).unwrap();
            }
            if do_shift {
                torus.transform(&shift).unwrap();
                cutter.transform(&shift).unwrap();
            }
            match boolean(torus, cutter, BooleanOp::Subtract) {
                Ok(Some(res)) => {
                    let res = rt(&res);
                    let report = res.check(CheckLevel::All).unwrap();
                    if report.is_valid() {
                        let got = res.volume(1e-7).unwrap();
                        let want = exact_vol(big_r, small_r, g);
                        if !got.is_finite() || (got - want).abs() > 1e-7 * want {
                            failures.push(format!("{pose} g={g}: vol={got:.6} vs want={want:.6}"));
                        }
                        if let Err(msg) = check_cut_plane(&res, pose_origin, pose_y, g) {
                            failures.push(format!("{pose} g={g}: {msg}"));
                        }
                    } else {
                        failures.push(format!("{pose} g={g}: invalid: {}", report.text));
                    }
                }
                Ok(None) => failures.push(format!("{pose} g={g}: empty result")),
                Err(e) => failures.push(format!("{pose} g={g}: boolean failed: {e:?}")),
            }
        }
    }

    // Scale 1 and scale 0.01 controls matching #32272's table.
    for &(scale_name, s) in &[("scale1", 1.0_f64), ("scale0.01", 0.01_f64)] {
        let sr_big = 30.0 * s;
        let sr_small = 8.0 * s;
        let sh = 46.0 * s;
        for &g in &[-0.00002_f64, 0.00002, 0.0001] {
            let torus = make_torus([0.0, 0.0, 0.0], sr_big, sr_small).unwrap();
            let cutter = make_box([-sh, g, -sh], [2.0 * sh, sh - g, 2.0 * sh]).unwrap();
            let res = boolean(torus, cutter, BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let res = rt(&res);
            assert!(
                res.check(CheckLevel::All).unwrap().is_valid(),
                "{scale_name} g={g} invalid"
            );
            let got = res.volume(1e-7).unwrap();
            let want = exact_vol(sr_big, sr_small, g);
            assert!(
                (got - want).abs() <= 1e-7 * want,
                "{scale_name} g={g}: vol={got} vs want={want}"
            );
            if let Err(msg) = check_cut_plane(&res, [0.0; 3], [0.0, 1.0, 0.0], g) {
                failures.push(format!("{scale_name} g={g}: {msg}"));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "#32272 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Two balls of radius 5 overlapping by `h` (centres `10 - h` apart) meet in a lens of
/// volume π(4r + d)h²/12, d = 2r − h, 2r − d = h.
fn thin_lens(h: f64) -> (Body, Body, f64) {
    let r = 5.0;
    let d = 2.0 * r - h;
    let lens = PI * (4.0 * r + d) * h * h / 12.0;
    (
        make_sphere([0.0; 3], r).unwrap(),
        make_sphere([d, 0.0, 0.0], r).unwrap(),
        lens,
    )
}

/// Balls overlapping by less than the intersection tolerance (the sum of the two zone
/// tolerances, 2e-5) meet in a lens whose two caps lie within the tolerance of each other.
/// At 8e-6 and 1e-5 every point of each cap lies on the other ball, its one edge, the rim, too,
/// so neither cap was classified: both stayed with no material between them, the intersection
/// was refused as bounding no material and the union as not closed. The caps are a coincident
/// pair bounding material on opposite sides: the intersection is empty within the tolerance,
/// the union is the two balls joined at the rim, 2·(4/3)πr³ less the lens, and the difference
/// is a ball less the lens. From 2e-5 on the lens is built at its closed-form volume.
#[test]
fn balls_overlapping_by_less_than_the_tolerance_meet_in_nothing() {
    all_fixes();
    let ball = 4.0 / 3.0 * PI * 125.0;
    for h in [8e-6, 1e-5] {
        let (a, b, lens) = thin_lens(h);
        let common = boolean(a, b, BooleanOp::Intersect).unwrap();
        assert!(
            common.is_none(),
            "h {h:e}: the common part of a lens thinner than the tolerance is empty"
        );
        let (a, b, _) = thin_lens(h);
        let u = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
        assert!(u.is_manifold_solid().unwrap(), "h {h:e}");
        assert!(
            near(volume(&u), 2.0 * ball - lens),
            "h {h:e}: {}",
            volume(&u)
        );
        let (a, b, _) = thin_lens(h);
        let d = boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
        assert!(d.is_manifold_solid().unwrap(), "h {h:e}");
        assert!(near(volume(&d), ball - lens), "h {h:e}: {}", volume(&d));
    }
    // A cap whose middle lies past a face tolerance (1e-5) from the other ball is not on it
    // over its whole extent, though its rim is: it is never deleted, and its middle, inside
    // the other ball, places it (and the other ball's cap, which has no edge but the rim, in
    // the result): the lens is built at its closed form, the union and the difference too.
    for h in [1.2e-5, 1.5e-5] {
        let (a, b, lens) = thin_lens(h);
        let common = boolean(a, b, BooleanOp::Intersect).unwrap().unwrap();
        assert!(common.is_manifold_solid().unwrap(), "h {h:e}");
        let v = common.volume(1e-12).unwrap();
        assert!(
            (v - lens).abs() <= 1e-6 * lens,
            "h {h:e}: {v:e} against {lens:e}"
        );
        let (a, b, _) = thin_lens(h);
        let u = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
        assert!(
            near(volume(&u), 2.0 * ball - lens),
            "h {h:e}: {}",
            volume(&u)
        );
        let (a, b, _) = thin_lens(h);
        let d = boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
        assert!(d.is_manifold_solid().unwrap(), "h {h:e}");
        assert!(near(volume(&d), ball - lens), "h {h:e}: {}", volume(&d));
    }
    for h in [2e-5, 5e-5, 1e-4, 1e-3] {
        let (a, b, lens) = thin_lens(h);
        let common = boolean(a, b, BooleanOp::Intersect).unwrap().unwrap();
        assert!(common.is_manifold_solid().unwrap(), "h {h:e}");
        let v = common.volume(1e-12).unwrap();
        assert!(
            (v - lens).abs() <= 1e-6 * lens,
            "h {h:e}: {v:e} against {lens:e}"
        );
    }
}

/// tangency-labs/solidcraft#33520: a union with a body of two solid regions. A box of 20 has a
/// box of 5 merged into it as a region of its own (`boolean_merge`: volume 8000, two solids,
/// the inner box's faces bounding material on both sides). United with a cylinder of radius 5
/// about (14, 14) through the box's height and 1 past each end, the result is the box with the
/// cylinder's two ends, `20³ + 2 · 25π`. The merge leaves the inner box's region untouched, but
/// the nesting pass that puts each region's outer shell first set every nested region's flag
/// by alternation, made the inner box's region a void, and the union came back 125 short (the
/// inner box) as one solid with a clean check. Untouched regions keep the operand's flags.
#[test]
fn a_union_with_a_body_of_two_solid_regions_keeps_both() {
    use solidcore::boolean::api_brep::boolean_merge;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let regions = common::built(|k| {
        let outer = create_box(k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0)?;
        let inner = create_box(k, Point3::new(5.0, 5.0, 5.0), 5.0, 5.0, 5.0)?;
        boolean_merge(k, outer, inner)
    });
    assert_eq!(regions.solid_count().unwrap(), 2);
    assert!((regions.volume(1e-10).unwrap() - 8000.0).abs() <= 1e-9 * 8000.0);
    let tool = solidcore_ops::make_cylinder([14.0, 14.0, -1.0], 5.0, 22.0).unwrap();
    let r = boolean(regions, tool, BooleanOp::Union).unwrap().unwrap();
    let want = 8000.0 + 50.0 * PI;
    let got = r.volume(1e-10).unwrap();
    assert!(
        (got - want).abs() <= 1e-8 * want,
        "volume {got}, want {want}"
    );
    assert_eq!(
        r.solid_count().unwrap(),
        2,
        "the inner box stays a solid region"
    );
    let report = r.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// #34101: a cone frustum (`make_cone([0,0,0], 4, 1, 6)`, radius 4 at z = 0 to 1 at z = 6)
/// and a rod of radius 1 and length 3 lying on it along one ruling (axis parallel to the
/// ruling through (0, 4, 0), one radius off it), united into two solids touching along the
/// ruling, then cut by z >= 3 or z >= 2. The ruling split the rod's wall into two faces with
/// an edge on the cone's face; the split point where the cut's circle crossed that edge was
/// classified on the rod's edge instead of the cone's face, so neither half of the circle
/// was imprinted, and the cut removed the whole cone, leaving one solid of 1.354π. The union is
/// the two volumes added, 42π + 3π = 45π. Below z = 3: the frustum from radius 4 to 2.5,
/// π·3·(16 + 10 + 6.25)/3 = 32.25π, and the rod below the plane, 1.354101966π (its
/// circular slices across the axis, each less the segment above the plane, integrated along
/// its length); below z = 2: π·2·(16 + 12 + 9)/3 = 24.666666667π and 0.258940202π. The
/// part kept by an intersection is the union less the part below. Each result is two solids
/// that only touch. The rod turned by -1e-5 about the ruling (crossing the cone's face there
/// at that angle instead of lying on it) lost the cone too at z >= 2, and has the same
/// result.
#[test]
#[allow(clippy::disallowed_methods)] // the test operands, not ops computing geometry
fn cone_united_with_tangent_rod_cut_keeps_both_solids() {
    all_fixes();
    let inv_sqrt5 = 1.0 / 5.0_f64.sqrt();
    // the ruling's direction (up the cone), the cone's outward normal there, and their
    // cross product's partner along x: a right-handed frame x, n, d
    let d = [0.0, -inv_sqrt5, 2.0 * inv_sqrt5];
    let n = [0.0, 2.0 * inv_sqrt5, inv_sqrt5];
    let p0 = [0.0, 4.0 + 1.5 * d[1], 1.5 * d[2]];
    let union = |turn: f64| {
        // turned about the ruling by `turn`: x -> x cos + n sin, n -> n cos - x sin
        let (s, c) = det::sin_cos(turn);
        let x = [c, s * n[1], s * n[2]];
        let n = [-s, c * n[1], c * n[2]];
        let o = [p0[0] + n[0], p0[1] + n[1], p0[2] + n[2]];
        let cone = make_cone([0.0, 0.0, 0.0], 4.0, 1.0, 6.0).unwrap();
        let rod = solidcore_ops::make_cylinder([0.0, 0.0, 0.0], 1.0, 3.0).unwrap();
        rod.transform(&[
            [x[0], x[1], x[2], 0.0],
            [n[0], n[1], n[2], 0.0],
            [d[0], d[1], d[2], 0.0],
            [o[0], o[1], o[2], 1.0],
        ])
        .unwrap();
        let u = boolean(cone, rod, BooleanOp::Union).unwrap().unwrap();
        assert!(u.check(CheckLevel::All).unwrap().is_valid(), "turn {turn}");
        assert!(
            near(volume(&u), 45.0 * PI),
            "turn {turn}: union vol={}",
            volume(&u)
        );
        u
    };

    for turn in [0.0, -1e-5] {
        for (z_cut, below) in [(3.0, 33.604_101_966 * PI), (2.0, 24.925_606_869 * PI)] {
            for (op, want) in [
                (BooleanOp::Subtract, below),
                (BooleanOp::Intersect, 45.0 * PI - below),
            ] {
                let cutter = make_box([-10.0, -10.0, z_cut], [20.0, 20.0, 10.0]).unwrap();
                let at = format!("turn {turn} z >= {z_cut} {op:?}");
                let cut = boolean(union(turn), cutter, op)
                    .unwrap_or_else(|e| panic!("{at}: {e:?}"))
                    .unwrap();
                let report = cut.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{at}: {}", report.text);
                let v = volume(&cut);
                assert!(
                    (v - want).abs() <= 1e-6 * want,
                    "{at}: vol={} pi, want {} pi",
                    v / PI,
                    want / PI
                );
                assert_eq!(cut.solid_count().unwrap(), 2, "{at}");
            }
        }
    }
}

/// solidcraft#33496: subtracting a notch whose side lies along a sheet-metal tear relief's
/// zero-width slit (where two coplanar, anti-parallel walls share the slit-tip edge with a
/// 0-degree empty slit and 360-degree solid angle) fails with radial-sector disorder at the
/// slit edge (`cut_x = 0`) and an open intersection loop 1 um into the flange (`cut_x = +0.001`),
/// while 1 um inside the cut (`cut_x = -0.001`) succeeds.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form expected bend area in the test
fn issue_33496_cut_along_tear_relief_slit() {
    use solidcore_ops::stitch::sew;
    use solidcore_ops::sweep::{planar_faces, Curve};

    all_fixes();

    let face_poly = |pts: &[[f64; 3]]| -> Body {
        let mut segs = Vec::with_capacity(pts.len());
        for i in 0..pts.len() {
            segs.push(Curve::Line {
                start: pts[i],
                end: pts[(i + 1) % pts.len()],
            });
        }
        planar_faces(&segs).unwrap()
    };

    // Plate [-20, 20] x [-8, 10] x [-2, 0] (vol 1440)
    // + left tab [-20, 0] x [-10, -8] x [-2, 0] (vol 80)
    // + right sloped flange [0, 20] x [-11, -8], z in [0.75*(y+8)-2, 0.75*(y+8)] (vol 120)
    // separated at x = 0, y in [-10, -8] by a zero-width tear slit sharing edge (0, -8, -2..0).
    let make_tear_plate = || -> Body {
        let faces = vec![
            // Top of plate + left tab (z = 0, +Z)
            face_poly(&[
                [-20.0, -10.0, 0.0],
                [0.0, -10.0, 0.0],
                [0.0, -8.0, 0.0],
                [20.0, -8.0, 0.0],
                [20.0, 10.0, 0.0],
                [-20.0, 10.0, 0.0],
            ]),
            // Bottom of plate + left tab (z = -2, -Z)
            face_poly(&[
                [-20.0, 10.0, -2.0],
                [20.0, 10.0, -2.0],
                [20.0, -8.0, -2.0],
                [0.0, -8.0, -2.0],
                [0.0, -10.0, -2.0],
                [-20.0, -10.0, -2.0],
            ]),
            // Back wall (y = 10, +Y)
            face_poly(&[
                [20.0, 10.0, 0.0],
                [20.0, 10.0, -2.0],
                [-20.0, 10.0, -2.0],
                [-20.0, 10.0, 0.0],
            ]),
            // Left wall (x = -20, -X)
            face_poly(&[
                [-20.0, 10.0, 0.0],
                [-20.0, 10.0, -2.0],
                [-20.0, -10.0, -2.0],
                [-20.0, -10.0, 0.0],
            ]),
            // Left tab front wall (y = -10, -Y)
            face_poly(&[
                [-20.0, -10.0, 0.0],
                [-20.0, -10.0, -2.0],
                [0.0, -10.0, -2.0],
                [0.0, -10.0, 0.0],
            ]),
            // Left tab slit wall (x = 0, +X)
            face_poly(&[
                [0.0, -10.0, 0.0],
                [0.0, -10.0, -2.0],
                [0.0, -8.0, -2.0],
                [0.0, -8.0, 0.0],
            ]),
            // Right plate wall (x = 20, +X)
            face_poly(&[
                [20.0, -8.0, 0.0],
                [20.0, -8.0, -2.0],
                [20.0, 10.0, -2.0],
                [20.0, 10.0, 0.0],
            ]),
            // Right flange top (sloped from y=-8,z=0 to y=-11,z=-2.25)
            face_poly(&[
                [0.0, -8.0, 0.0],
                [0.0, -11.0, -2.25],
                [20.0, -11.0, -2.25],
                [20.0, -8.0, 0.0],
            ]),
            // Right flange bottom (sloped from y=-8,z=-2 to y=-11,z=-4.25)
            face_poly(&[
                [0.0, -8.0, -2.0],
                [20.0, -8.0, -2.0],
                [20.0, -11.0, -4.25],
                [0.0, -11.0, -4.25],
            ]),
            // Right flange front (y = -11, -Y)
            face_poly(&[
                [0.0, -11.0, -2.25],
                [0.0, -11.0, -4.25],
                [20.0, -11.0, -4.25],
                [20.0, -11.0, -2.25],
            ]),
            // Right flange right wall (x = 20, +X)
            face_poly(&[
                [20.0, -8.0, 0.0],
                [20.0, -11.0, -2.25],
                [20.0, -11.0, -4.25],
                [20.0, -8.0, -2.0],
            ]),
            // Right flange slit wall (x = 0, -X)
            face_poly(&[
                [0.0, -8.0, 0.0],
                [0.0, -8.0, -2.0],
                [0.0, -11.0, -4.25],
                [0.0, -11.0, -2.25],
            ]),
        ];
        let refs: Vec<&Body> = faces.iter().collect();
        let sewn = sew(&refs, 1e-6).unwrap();
        assert!(
            sewn.open_edges.is_empty(),
            "open edges: {:?}",
            sewn.open_edges
        );
        let rep = sewn.body.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "sewn tear plate invalid: {}", rep.text);
        sewn.body
    };

    let assert_vertices_on_planes = |label: &str, body: &Body, cut_x: f64, z_cut_bot: f64| {
        let g = body.lock();
        for (idx, &vid) in g.vertex_list().iter().enumerate() {
            let p = g.vertex(vid).unwrap().point;
            let (x, y, z) = (p.x, p.y, p.z);
            let on_x = (x + 20.0).abs() < 1e-9
                || x.abs() < 1e-9
                || (x - cut_x).abs() < 1e-9
                || (x - 20.0).abs() < 1e-9;
            let on_y = (y + 11.0).abs() < 1e-9
                || (y + 10.0).abs() < 1e-9
                || (y + 8.0 + 4.0 / 3.0).abs() < 1e-9
                || (y + 8.0).abs() < 1e-9
                || y.abs() < 1e-9
                || (y - 10.0).abs() < 1e-9;
            let slope_top = 0.75 * (y + 8.0);
            let slope_bot = slope_top - 2.0;
            let on_z = z.abs() < 1e-9
                || (z + 2.0).abs() < 1e-9
                || (z - z_cut_bot).abs() < 1e-9
                || (z - slope_top).abs() < 1e-9
                || (z - slope_bot).abs() < 1e-9;
            assert!(
                on_x && on_y && on_z,
                "{label}: vertex {idx} ({x}, {y}, {z}) off exact planes"
            );
        }
    };

    // Full-depth cuts: 1 um inside cut (control), exact tear-slit line, and 1 um into flange.
    // Exact [F, E, V] counts derived from the 12-face planar tear plate (direct, round_tripped):
    // - cut_x = -0.001: all 12 faces survive + 2 cut walls (y=0, x=-0.001), +4 corner vertices -> [14, 32, 20].
    // - cut_x =  0.0:   merges the two coplanar x=0 faces (11 faces, dropping the (0,-8,-2..0)
    //   seam) and drops the 2 collinear y=-10 imprint vertices in both direct and round_tripped
    //   modes -> [11, 25, 16].
    // - cut_x = +0.001: 12 faces + flange step wall (y=-10), +4 step vertices -> [13, 31, 20].
    for &(cut_x, want_vol, want_direct, want_rt) in &[
        (-0.001, 1240.02, [14, 32, 20], [14, 32, 20]),
        (0.0, 1240.0, [11, 25, 16], [11, 25, 16]),
        (0.001, 1239.98, [13, 31, 20], [13, 31, 20]),
    ] {
        for &(mode, use_rt, want_counts) in &[
            ("direct", false, want_direct),
            ("round_tripped", true, want_rt),
        ] {
            let label = format!("{mode} cut_x={cut_x}");
            let plate = make_tear_plate();
            let tool = make_box([-20.0, -10.0, -10.0], [20.0 + cut_x, 10.0, 10.0]).unwrap();
            let (plate, tool) = if use_rt {
                (round_tripped(&plate), round_tripped(&tool))
            } else {
                (plate, tool)
            };
            let res = boolean(plate, tool, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("{label}: boolean failed: {e:?}"))
                .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
            let rep = res.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "{label}: result invalid: {}", rep.text);
            assert_eq!(res.solid_count().unwrap(), 1, "{label}: solid count");
            let counts @ [f, e, v] = res.counts().unwrap();
            assert_eq!(counts, want_counts, "{label}: exact [F, E, V] topology");
            assert_eq!(
                f + v,
                e + 2,
                "{label}: Euler invariant F-E+V=2 violated: [{f}, {e}, {v}]"
            );
            let got = volume(&res);
            assert!(
                near(got, want_vol),
                "{label}: volume {got:.6} != expected {want_vol:.6}"
            );
            assert_vertices_on_planes(&label, &res, cut_x, -10.0);
        }
    }

    // Partial-height cut along the tear-slit line (z in [-1, 0]): splits the slit wall mid-face,
    // removes half the left tab and plate pocket (20 * 10 * 1 = 200), keeping 1440 mm^3.
    for &(mode, use_rt) in &[("direct", false), ("round_tripped", true)] {
        let label = format!("{mode} partial_z cut_x=0");
        let plate = make_tear_plate();
        let tool = make_box([-20.0, -10.0, -1.0], [20.0, 10.0, 2.0]).unwrap();
        let (plate, tool) = if use_rt {
            (round_tripped(&plate), round_tripped(&tool))
        } else {
            (plate, tool)
        };
        let res = boolean(plate, tool, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{label}: boolean failed: {e:?}"))
            .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
        let rep = res.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{label}: result invalid: {}", rep.text);
        assert_eq!(res.solid_count().unwrap(), 1, "{label}: solid count");
        // The lower half of the tear slit (z in [-2, -1]) still meets at the shared slit-tip edge
        // (0, -8, -2..-1): pinching one edge reduces V by 2 and E by 1, so F - E + V = 1.
        // 12 original faces + 3 step faces (z=-1, y=0, x=0) = 15 faces; 6 top + 6 bottom + 5 step
        // + 1 grazed slope vertex at (0, -8 - 4/3, -1) + 4 flange front = 22 vertices;
        // E = F + V - 1 = 36.
        let counts @ [f, e, v] = res.counts().unwrap();
        assert_eq!(counts, [15, 36, 22], "{label}: exact [F, E, V] topology");
        assert_eq!(
            f + v,
            e + 1,
            "{label}: pinched-slit Euler invariant F-E+V=1 violated: [{f}, {e}, {v}]"
        );
        let got = volume(&res);
        assert!(
            near(got, 1440.0),
            "{label}: volume {got:.6} != expected 1440.0"
        );
        assert_vertices_on_planes(&label, &res, 0.0, -1.0);
    }

    // Intersection at cut_x = 0 isolates the 20 x 10 x 2 = 400 mm^3 rectangular block.
    for &(mode, use_rt) in &[("direct", false), ("round_tripped", true)] {
        let label = format!("{mode} intersect cut_x=0");
        let plate = make_tear_plate();
        let tool = make_box([-20.0, -10.0, -10.0], [20.0, 10.0, 10.0]).unwrap();
        let (plate, tool) = if use_rt {
            (round_tripped(&plate), round_tripped(&tool))
        } else {
            (plate, tool)
        };
        let res = boolean(plate, tool, BooleanOp::Intersect)
            .unwrap_or_else(|e| panic!("{label}: boolean failed: {e:?}"))
            .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
        let rep = res.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{label}: result invalid: {}", rep.text);
        assert_eq!(res.solid_count().unwrap(), 1, "{label}: solid count");
        // Exact 20 x 10 x 2 rectangular block: [6, 12, 8] (F - E + V = 2).
        assert_eq!(res.counts().unwrap(), [6, 12, 8], "{label}: box topology");
        let got = volume(&res);
        assert!(
            near(got, 400.0),
            "{label}: volume {got:.6} != expected 400.0"
        );
        assert_vertices_on_planes(&label, &res, 0.0, -10.0);
    }

    // Exact curved 90-degree cylindrical bend geometry from #33496:
    // 500 x 78 x 2 base plate with a 400-wide edge flange (50 mm setback each end), R_in = 1,
    // R_out = 3, height = 12, position = material_outside, tear relief slit at x = -200 (y in
    // [-39, -38]), cut by a [-250, cut_x] x [-39, -29] x [-10, 0] notch.
    let make_curved_tear_plate = || {
        let raw_base = make_box([-250.0, -39.0, -2.0], [500.0, 78.0, 2.0]).unwrap();
        let bend_slot = make_box([-200.0, -39.0, -2.0], [400.0, 1.0, 2.0]).unwrap();
        let base = boolean(raw_base, bend_slot, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let bend_profile = [
            Curve::Arc {
                center: [-200.0, -38.0, -3.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 0.0, 1.0],
                radius: 3.0,
                start: 0.0,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [-200.0, -41.0, -3.0],
                end: [-200.0, -41.0, -12.0],
            },
            Curve::Line {
                start: [-200.0, -41.0, -12.0],
                end: [-200.0, -39.0, -12.0],
            },
            Curve::Line {
                start: [-200.0, -39.0, -12.0],
                end: [-200.0, -39.0, -3.0],
            },
            Curve::Arc {
                center: [-200.0, -38.0, -3.0],
                axis: [-1.0, 0.0, 0.0],
                reference: [0.0, -1.0, 0.0],
                radius: 1.0,
                start: 0.0,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [-200.0, -38.0, -2.0],
                end: [-200.0, -38.0, 0.0],
            },
        ];
        let flange = extrude(
            &bend_profile,
            [1.0, 0.0, 0.0],
            400.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let joined = boolean(base, flange, BooleanOp::Union).unwrap().unwrap();
        let rep = joined.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "curved tear plate invalid: {}", rep.text);
        joined
    };
    let v_total = 77200.0 + 400.0 * (2.0 * PI + 18.0);
    // Exact integral of (sqrt(9 - u^2) - sqrt(1 - u^2)) over u in [0, 1] for y in [-39, -38]:
    let bend_slit_area = 0.5 * 8.0_f64.sqrt() + 4.5 * det::asin(1.0 / 3.0) - PI / 4.0;
    // Exact [F, E, V] counts derived from the 16-face curved tear plate (9 base + 7 flange;
    // base+flange union splits the tab front edges at (+/-200, -39, -3+sqrt(8)), so the intact
    // curved plate has [16, 40, 26]):
    // - cut_x = -200.001: all 16 faces survive + 2 cut walls (y=-29, x=-200.001), +4 vertices -> [18, 46, 30].
    // - cut_x = -200.0:   left tab front & slit walls removed, coplanar x=-200 cut wall merges
    //   with the flange's left end cap (15 faces), and both (+/-200, -39, -3+sqrt(8)) split
    //   vertices remain (24 + 2 = 26 vertices, E = 15 + 26 - 2 = 39) -> [15, 39, 26].
    // - cut_x = -199.999: the bend step at y=-39 (z in [-3, -3+sqrt(8)]) merges coplanar with
    //   the flange's inner wall y=-39 (16 faces; dropping the collinear vertex at (-200, -39, -3)
    //   leaves 27 vertices and E = 16 + 27 - 2 = 41) -> [16, 41, 27].
    for &(cut_x, want_vol, want_counts) in &[
        (-200.001, v_total - 999.98, [18, 46, 30]),
        (-200.0, v_total - 1000.0, [15, 39, 26]),
        (
            -199.999,
            v_total - 1000.0 - 0.001 * (18.0 + bend_slit_area),
            [16, 41, 27],
        ),
    ] {
        for &(mode, use_rt) in &[("direct", false), ("round_tripped", true)] {
            let label = format!("curved {mode} cut_x={cut_x}");
            let plate = make_curved_tear_plate();
            let tool = make_box([-250.0, -39.0, -10.0], [250.0 + cut_x, 10.0, 10.0]).unwrap();
            let (plate, tool) = if use_rt {
                (round_tripped(&plate), round_tripped(&tool))
            } else {
                (plate, tool)
            };
            let res = boolean(plate, tool, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("{label}: boolean failed: {e:?}"))
                .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
            let rep = res.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "{label}: result invalid: {}", rep.text);
            assert_eq!(res.solid_count().unwrap(), 1, "{label}: solid count");
            let counts @ [f, e, v] = res.counts().unwrap();
            assert_eq!(counts, want_counts, "{label}: exact [F, E, V] topology");
            assert_eq!(
                f + v,
                e + 2,
                "{label}: Euler invariant F-E+V=2 violated: [{f}, {e}, {v}]"
            );
            let got = volume(&res);
            assert!(
                (got - want_vol).abs() < 1e-4,
                "{label}: volume {got:.6} != expected {want_vol:.6}"
            );
            let g = res.lock();
            for (idx, &vid) in g.vertex_list().iter().enumerate() {
                let p = g.vertex(vid).unwrap().point;
                let (x, y, z) = (p.x, p.y, p.z);
                let on_x = (x + 250.0).abs() < 1e-6
                    || (x + 200.0).abs() < 1e-6
                    || (x - cut_x).abs() < 1e-6
                    || (x - 200.0).abs() < 1e-6
                    || (x - 250.0).abs() < 1e-6;
                let r2 = (y + 38.0) * (y + 38.0) + (z + 3.0) * (z + 3.0);
                let on_bend_cyl = (r2 - 1.0).abs() < 1e-5 || (r2 - 9.0).abs() < 1e-5;
                let on_y = (y + 41.0).abs() < 1e-6
                    || (y + 39.0).abs() < 1e-6
                    || (y + 38.0).abs() < 1e-6
                    || (y + 29.0).abs() < 1e-6
                    || (y - 39.0).abs() < 1e-6;
                let on_z = z.abs() < 1e-6
                    || (z + 2.0).abs() < 1e-6
                    || (z + 3.0).abs() < 1e-6
                    || (z + 12.0).abs() < 1e-6;
                assert!(
                    on_x && (on_bend_cyl || (on_y && on_z)),
                    "{label}: vertex {idx} ({x}, {y}, {z}) off exact planes/cylinders"
                );
            }
        }
    }

    // Overhanging through-cuts and 1 mm partial cut on the exact curved tear plate (#33496 review):
    // Build the bend and straight flange as separate solids before unioning into the base plate,
    // matching `sheet.flange` (20 faces: bend end cap split into inner/outer faces at y=-39 plus
    // separate straight flange end cap below z=-3).
    // - y in [-45, -29], depth 20 -> removes 50 * 10 * 2 = 1000 mm^3 -> 85913.27412 mm^3
    // - y in [-40, -20], depth 10 -> removes 50 * 19 * 2 = 1900 mm^3 -> 85013.27412 mm^3
    // - y in [-39, -29], depth 1  -> removes 50 * 10 * 1 =  500 mm^3 -> 86413.27412 mm^3
    let make_sheet_flange_tear_plate = || {
        // Build the exact 20-face `sheet.flange` tear plate (split into two bend sectors along
        // the radial line at theta = atan2(0.507185, 0.861837) through the bend centre
        // (-200, -38, -3), plus separate straight flange leg below z = -3).
        let raw_base = make_box([-250.0, -39.0, -2.0], [500.0, 78.0, 2.0]).unwrap();
        let bend_slot = make_box([-200.0, -39.0, -2.0], [400.0, 1.0, 2.0]).unwrap();
        let base = boolean(raw_base, bend_slot, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let theta = 0.507_185_f64.atan2(0.861_837_f64);
        let (st, ct) = (theta.sin(), theta.cos());
        let p_out_mid = [-200.0, -38.0 - 3.0 * st, -3.0 + 3.0 * ct];
        let p_in_mid = [-200.0, -38.0 - st, -3.0 + ct];
        let bend_a_profile = [
            Curve::Arc {
                center: [-200.0, -38.0, -3.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 0.0, 1.0],
                radius: 3.0,
                start: 0.0,
                end: theta,
            },
            Curve::Line {
                start: p_out_mid,
                end: p_in_mid,
            },
            Curve::Arc {
                center: [-200.0, -38.0, -3.0],
                axis: [-1.0, 0.0, 0.0],
                reference: [0.0, -1.0, 0.0],
                radius: 1.0,
                start: PI / 2.0 - theta,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [-200.0, -38.0, -2.0],
                end: [-200.0, -38.0, 0.0],
            },
        ];
        let bend_b_profile = [
            Curve::Arc {
                center: [-200.0, -38.0, -3.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 0.0, 1.0],
                radius: 3.0,
                start: theta,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [-200.0, -41.0, -3.0],
                end: [-200.0, -39.0, -3.0],
            },
            Curve::Arc {
                center: [-200.0, -38.0, -3.0],
                axis: [-1.0, 0.0, 0.0],
                reference: [0.0, -1.0, 0.0],
                radius: 1.0,
                start: 0.0,
                end: PI / 2.0 - theta,
            },
            Curve::Line {
                start: p_in_mid,
                end: p_out_mid,
            },
        ];
        let bend_a = extrude(
            &bend_a_profile,
            [1.0, 0.0, 0.0],
            400.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let bend_b = extrude(
            &bend_b_profile,
            [1.0, 0.0, 0.0],
            400.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let leg = make_box([-200.0, -41.0, -12.0], [400.0, 2.0, 9.0]).unwrap();
        let p1 = boolean(base, bend_a, BooleanOp::Union).unwrap().unwrap();
        let p2 = boolean(p1, bend_b, BooleanOp::Union).unwrap().unwrap();
        let plate = boolean(p2, leg, BooleanOp::Union).unwrap().unwrap();
        let rep = plate.check(CheckLevel::All).unwrap();
        assert!(
            rep.is_valid(),
            "sheet-flange tear plate invalid: {}",
            rep.text
        );
        plate
    };
    for &(label_case, y0, y1, depth, want_vol) in &[
        ("overhang_y45_d20", -45.0, -29.0, 20.0, v_total - 1000.0),
        ("overhang_y40_y20_d10", -40.0, -20.0, 10.0, v_total - 1900.0),
        ("partial_d1", -39.0, -29.0, 1.0, v_total - 500.0),
    ] {
        for &(mode, use_rt) in &[("direct", false), ("round_tripped", true)] {
            let label = format!("sheet_flange {mode} {label_case}");
            let plate = make_sheet_flange_tear_plate();
            let notch_profile = [
                Curve::Line {
                    start: [-250.0, y1, 0.0],
                    end: [-200.0, y1, 0.0],
                },
                Curve::Line {
                    start: [-200.0, y1, 0.0],
                    end: [-200.0, y0, 0.0],
                },
                Curve::Line {
                    start: [-200.0, y0, 0.0],
                    end: [-250.0, y0, 0.0],
                },
                Curve::Line {
                    start: [-250.0, y0, 0.0],
                    end: [-250.0, y1, 0.0],
                },
            ];
            let tool = extrude(
                &notch_profile,
                [0.0, 0.0, -1.0],
                depth,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            let (plate, tool) = if use_rt {
                (round_tripped(&plate), round_tripped(&tool))
            } else {
                (plate, tool)
            };
            let res = boolean(plate, tool, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("{label}: boolean failed: {e:?}"))
                .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
            let rep = res.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "{label}: result invalid: {}", rep.text);
            assert_eq!(res.solid_count().unwrap(), 1, "{label}: solid count");
            let got = volume(&res);
            assert!(
                (got - want_vol).abs() < 1e-4,
                "{label}: volume {got:.6} != expected {want_vol:.6}"
            );
        }
    }

    // Slanted cuts starting at the slit corner (200, -39) (PR #33586 review): must keep the bend
    // (1 shell, 2 cylinder faces, exact volume).
    let slanted_cases = [
        (
            "slanted_1",
            [
                [200.0, -39.0],
                [200.0, -20.5],
                [230.0, -20.5],
                [210.0, -37.0],
            ]
            .as_slice(),
            0.0,
            5.0,
            v_total - 680.0,
        ),
        (
            "slanted_2",
            [
                [200.0, -39.0],
                [200.0, -25.0],
                [229.9, -25.0],
                [214.8, -37.0],
            ]
            .as_slice(),
            1.0,
            4.0,
            v_total - 566.0,
        ),
        (
            "slanted_3",
            [[200.0, -39.0], [200.0, -25.0], [209.5, -27.0]].as_slice(),
            1.0,
            4.0,
            v_total - 133.0,
        ),
    ];
    for (case_name, poly, z_top, depth, want_vol) in slanted_cases {
        for &(mode, use_rt) in &[("direct", false), ("round_tripped", true)] {
            let label = format!("sheet_flange {mode} {case_name}");
            let plate = make_sheet_flange_tear_plate();
            let prof: Vec<Curve> = (0..poly.len())
                .map(|i| {
                    let [x0, y0] = poly[i];
                    let [x1, y1] = poly[(i + 1) % poly.len()];
                    Curve::Line {
                        start: [x0, y0, z_top],
                        end: [x1, y1, z_top],
                    }
                })
                .collect();
            let tool = extrude(
                &prof,
                [0.0, 0.0, -1.0],
                depth,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            let (plate, tool) = if use_rt {
                (round_tripped(&plate), round_tripped(&tool))
            } else {
                (plate, tool)
            };
            let res = boolean(plate, tool, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("{label}: boolean failed: {e:?}"))
                .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
            let rep = res.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "{label}: result invalid: {}", rep.text);
            assert_eq!(res.solid_count().unwrap(), 1, "{label}: solid count");
            let (rec, _) = res.to_record().unwrap();
            let cyls = rec
                .faces
                .iter()
                .filter(|f| matches!(f.surface, Surface::Cylinder { .. }))
                .count();
            assert!(cyls >= 2, "{label}: expected bend cylinders, got {cyls}");
            assert!(
                rec.faces.iter().all(|f| f.loops.len() == 1),
                "{label}: unexpected multi-loop / orphaned vertex-loop face"
            );
            let got = volume(&res);
            assert!(
                (got - want_vol).abs() < 1e-4,
                "{label}: volume {got:.6} != expected {want_vol:.6}"
            );
        }
    }

    // PR #33586 review (`piece.json`): triangular cut [200,-39]->[200,-30]->[258.195,-30]
    // of thickness 2 (z in [-2, 0]) cuts off the bottom-right corner of the plate (386.63 mm^3),
    // leaving 2 pieces with total volume 86399.91 mm^3 (must not silently drop the corner piece).
    {
        let poly_ccw = [[200.0, -39.0], [258.195, -30.0], [200.0, -30.0]];
        let poly_cw = [[200.0, -39.0], [200.0, -30.0], [258.195, -30.0]];
        let want_piece_vol = {
            let y_right = -39.0 + 9.0 * (50.0 / 58.195);
            let h_left = 9.0;
            let h_right = -30.0 - y_right;
            let cut_vol = 2.0 * 0.5 * (h_left + h_right) * 50.0;
            v_total - cut_vol
        };
        for &(dir_name, poly, z_start, dir) in &[
            ("extrude_pos_z", &poly_ccw, -2.0, [0.0, 0.0, 1.0]),
            ("extrude_neg_z", &poly_cw, 0.0, [0.0, 0.0, -1.0]),
        ] {
            for &(mode, use_rt) in &[("direct", false), ("round_tripped", true)] {
                let label = format!("sheet_flange {dir_name} {mode} piece_corner_cut");
                let plate = make_sheet_flange_tear_plate();
                let prof: Vec<Curve> = (0..poly.len())
                    .map(|i| {
                        let [x0, y0] = poly[i];
                        let [x1, y1] = poly[(i + 1) % poly.len()];
                        Curve::Line {
                            start: [x0, y0, z_start],
                            end: [x1, y1, z_start],
                        }
                    })
                    .collect();
                let tool = extrude(&prof, dir, 2.0, 0.0, DraftCorner::Curvature, true).unwrap();
                let (plate, tool) = if use_rt {
                    (round_tripped(&plate), round_tripped(&tool))
                } else {
                    (plate, tool)
                };
                let res = boolean(plate, tool, BooleanOp::Subtract)
                    .unwrap_or_else(|e| panic!("{label}: boolean failed: {e:?}"))
                    .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
                let rep = res.check(CheckLevel::All).unwrap();
                assert!(rep.is_valid(), "{label}: result invalid: {}", rep.text);
                let got = volume(&res);
                assert_eq!(
                    res.solid_count().unwrap(),
                    2,
                    "{label}: expected 2 pieces, got {}, vol={got:.6} (want {want_piece_vol:.6})",
                    res.solid_count().unwrap()
                );
                assert!(
                    (got - want_piece_vol).abs() < 1e-2,
                    "{label}: volume {got:.6} != expected {want_piece_vol:.6}"
                );
            }
        }
    }
}

/// #33520: a boolean with a body that has two solid regions (a 20 x 20 x 20 box with a 5 x 5 x 5
/// box merged inside it via `boolean_merge`, volume 8000, `solid_count` 2) and a cylinder of
/// radius 5 at (14, 14) from z = -1 to z = 21 must keep all material in the inner solid region
/// rather than flipping it to a void cavity:
/// - Union (both operand orders): total volume 20^3 + 2 * 25 * pi = 8157.07963268 mm^3,
///   [7.5, 7.5, 7.5] Inside.
/// - Difference: total volume 20^3 - 20 * 25 * pi = 6429.20367321 mm^3, [7.5, 7.5, 7.5] Inside.
/// - Control with a genuine void cavity (5 x 5 x 5 subtracted instead of merged):
///   Union keeps the cavity hollow, volume 7875 + 2 * 25 * pi = 8032.07963268 mm^3,
///   [7.5, 7.5, 7.5] Outside.
#[test]
fn issue_33520_union_with_multi_region_body_keeps_all_material() {
    use solidcore::boolean::api_brep::boolean_merge;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;

    all_fixes();
    let make_regions = || {
        common::built(|k| {
            let outer = create_box(k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0)?;
            let inner = create_box(k, Point3::new(5.0, 5.0, 5.0), 5.0, 5.0, 5.0)?;
            boolean_merge(k, outer, inner)
        })
    };
    let want_union = 8000.0 + 2.0 * 25.0 * PI;
    let want_diff = 8000.0 - 20.0 * 25.0 * PI;
    // Closed-form topology:
    // - outer box (6 F, 12 E, 8 V) + inner box (6 F, 12 E, 8 V)
    // - Union adds two protruding cylinder ends (+4 F, +6 E, +4 V) => [16, 30, 20]
    // - Difference adds one through-hole cylinder wall (+1 F, +3 E, +2 V) => [13, 27, 18]
    // Every vertex must lie on the outer box corners, the inner box corners, or the cylinder
    // seam at z in {-1, 0, 20, 21} within 1e-9.
    let assert_vertices_on_surfaces = |label: &str, body: &Body| {
        let g = body.lock();
        for (idx, &vid) in g.vertex_list().iter().enumerate() {
            let p = g.vertex(vid).unwrap().point;
            let (x, y, z) = (p.x, p.y, p.z);
            let on_outer_corner = (x.abs() < 1e-9 || (x - 20.0).abs() < 1e-9)
                && (y.abs() < 1e-9 || (y - 20.0).abs() < 1e-9)
                && (z.abs() < 1e-9 || (z - 20.0).abs() < 1e-9);
            let on_inner_corner = ((x - 5.0).abs() < 1e-9 || (x - 10.0).abs() < 1e-9)
                && ((y - 5.0).abs() < 1e-9 || (y - 10.0).abs() < 1e-9)
                && ((z - 5.0).abs() < 1e-9 || (z - 10.0).abs() < 1e-9);
            let cyl_r2_err = ((x - 14.0) * (x - 14.0) + (y - 14.0) * (y - 14.0) - 25.0).abs();
            let on_cyl_rim = cyl_r2_err < 1e-8
                && [-1.0, 0.0, 20.0, 21.0]
                    .iter()
                    .any(|&zr| (z - zr).abs() < 1e-9);
            assert!(
                on_outer_corner || on_inner_corner || on_cyl_rim,
                "{label}: vertex {idx} ({x}, {y}, {z}) off exact surfaces (cyl_r2_err={cyl_r2_err})"
            );
        }
    };

    for (label, first_is_regions) in [("regions_first", true), ("regions_second", false)] {
        let regions = make_regions();
        assert!(near(volume(&regions), 8000.0), "{label}: regions volume");
        assert_eq!(regions.solid_count().unwrap(), 2, "{label}: solid_count");
        let tool = solidcore_ops::make_cylinder([14.0, 14.0, -1.0], 5.0, 22.0).unwrap();
        let r = if first_is_regions {
            boolean(regions, tool, BooleanOp::Union).unwrap().unwrap()
        } else {
            boolean(tool, regions, BooleanOp::Union).unwrap().unwrap()
        };
        let report = r.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: invalid: {}", report.text);
        assert_eq!(r.solid_count().unwrap(), 2, "{label}: result solid_count");
        assert_eq!(r.counts().unwrap(), [16, 30, 20], "{label}: [F, E, V]");
        assert_vertices_on_surfaces(label, &r);
        let got = volume(&r);
        assert!(
            near(got, want_union),
            "{label}: volume {got:.6} != expected {want_union:.6} (lost {:.3} mm^3)",
            want_union - got
        );
        assert_eq!(
            r.classify_point([7.5, 7.5, 7.5]).unwrap(),
            PointClass::Inside,
            "{label}: inner region center should be Inside"
        );
    }

    // Difference on the multi-region body must also keep the inner solid region.
    let regions = make_regions();
    let tool = solidcore_ops::make_cylinder([14.0, 14.0, -1.0], 5.0, 22.0).unwrap();
    let diff = boolean(regions, tool, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let report = diff.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "difference invalid: {}", report.text);
    assert_eq!(diff.solid_count().unwrap(), 2, "difference solid_count");
    assert_eq!(diff.counts().unwrap(), [13, 27, 18], "difference [F, E, V]");
    assert_vertices_on_surfaces("difference", &diff);
    let got_diff = volume(&diff);
    assert!(
        near(got_diff, want_diff),
        "difference: volume {got_diff:.6} != expected {want_diff:.6}"
    );
    assert_eq!(
        diff.classify_point([7.5, 7.5, 7.5]).unwrap(),
        PointClass::Inside,
        "difference: inner region center should be Inside"
    );

    // Control: a genuine subtracted cavity stays hollow after union.
    let outer = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
    let cavity = make_box([5.0, 5.0, 5.0], [5.0, 5.0, 5.0]).unwrap();
    let hollow = boolean(outer, cavity, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let tool = solidcore_ops::make_cylinder([14.0, 14.0, -1.0], 5.0, 22.0).unwrap();
    let hollow_union = boolean(hollow, tool, BooleanOp::Union).unwrap().unwrap();
    let report = hollow_union.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "hollow union invalid: {}", report.text);
    assert_eq!(
        hollow_union.solid_count().unwrap(),
        1,
        "hollow union solid_count"
    );
    assert_eq!(
        hollow_union.counts().unwrap(),
        [16, 30, 20],
        "hollow union [F, E, V]"
    );
    assert_vertices_on_surfaces("hollow_union", &hollow_union);
    let want_hollow = 7875.0 + 2.0 * 25.0 * PI;
    let got_hollow = volume(&hollow_union);
    assert!(
        near(got_hollow, want_hollow),
        "hollow union: volume {got_hollow:.6} != expected {want_hollow:.6}"
    );
    assert_eq!(
        hollow_union.classify_point([7.5, 7.5, 7.5]).unwrap(),
        PointClass::Outside,
        "hollow union: genuine cavity center must stay Outside"
    );

    // Intersect with the multi-region body as the second operand keeps the inner solid region.
    let regions = make_regions();
    let cover = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
    let inter = boolean(cover, regions, BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let report = inter.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "intersect invalid: {}", report.text);
    assert_eq!(inter.solid_count().unwrap(), 2, "intersect solid_count");
    assert!(
        near(volume(&inter), 8000.0),
        "intersect volume {}",
        volume(&inter)
    );
    assert_eq!(
        inter.classify_point([7.5, 7.5, 7.5]).unwrap(),
        PointClass::Inside,
        "intersect: inner region center must stay Inside"
    );

    // #33558 review regression: joining a bar flush with a closed cavity wall on a hollow
    // box (T1 = [5,5,3] + (5,2,6) joined with P = [1,1,1] + (8,8,11) minus T0 = [4,3,3] +
    // (2,4,1)) must build one solid with one cavity (volume 710 mm^3), relying on the nesting
    // reset for non-multi-region operands.
    let p_box = make_box([1.0, 1.0, 1.0], [8.0, 8.0, 11.0]).unwrap();
    let t0 = make_box([4.0, 3.0, 3.0], [2.0, 4.0, 1.0]).unwrap();
    let p_hollow = boolean(p_box, t0, BooleanOp::Subtract).unwrap().unwrap();
    let t1 = make_box([5.0, 5.0, 3.0], [5.0, 2.0, 6.0]).unwrap();
    let joined = boolean(t1, p_hollow, BooleanOp::Union).unwrap().unwrap();
    let report = joined.check(CheckLevel::All).unwrap();
    assert!(
        report.is_valid(),
        "flush cavity join invalid: {}",
        report.text
    );
    assert_eq!(
        joined.solid_count().unwrap(),
        1,
        "flush cavity join solid_count"
    );
    let got_joined = volume(&joined);
    assert!(
        near(got_joined, 710.0),
        "flush cavity join volume {got_joined:.6} != 710.0"
    );
    assert_eq!(
        joined.classify_point([4.5, 4.0, 3.5]).unwrap(),
        PointClass::Outside,
        "flush cavity join: remaining cavity must stay Outside"
    );
    assert_eq!(
        joined.classify_point([5.5, 6.0, 3.5]).unwrap(),
        PointClass::Inside,
        "flush cavity join: bar fill inside old cavity must be Inside"
    );
}

/// #32800: inward Viviani cylinder cut from a sphere at scale 1000 (`R = 10_000`, `r = 5_000`,
/// cylinder centred at `(r + g, 0, 0)` with `g = -0.00002`). Both sphere poles lie `|g|` inside
/// the cylinder, and the intersection curve passes `|g|` from each pole on the `-x` side.
/// Merging the curve's near-pole point into the sphere's pole vertex puts the vertex `2e-5` off
/// the cylinder face and fails `SmBrep::Test #1` / `#3` (`Vertex/Face gap across Edgeuse`).
///
/// For `g <= 0`, the cylinder's cross-section lies inside `x^2 + y^2 <= R^2` (`d + r = R + g <= R`),
/// so substituting `x = d + r sin(u)` (`u in [-pi/2, pi/2]`) gives `Y(u) = r cos(u)`,
/// `A(u) = sqrt(R^2 - x^2)`, and exact cut volume
/// `4/3 pi R^3 - integral_{-pi/2}^{pi/2} 2 (Y sqrt(A^2 - Y^2) + A^2 asin(Y / A)) r cos(u) du`.
#[test]
#[allow(clippy::disallowed_methods)]
fn issue_32800_viviani_cylinder_inward_near_sphere_pole() {
    fn sphere_minus_cyl_inward(r_sph: f64, r_cyl: f64, g: f64) -> f64 {
        let d = r_cyl + g;
        let integrand = |u: f64| -> f64 {
            let x = d + r_cyl * u.sin();
            let y = r_cyl * u.cos();
            let a2 = (r_sph * r_sph - x * x).max(0.0);
            let y2 = y * y;
            let a = a2.sqrt();
            let ratio = if a > 0.0 { (y / a).min(1.0) } else { 0.0 };
            let area = 2.0 * (y * (a2 - y2).max(0.0).sqrt() + a2 * ratio.asin());
            area * y
        };
        let n = 4000_usize;
        let h = PI / (n as f64);
        let mut total = integrand(-0.5 * PI) + integrand(0.5 * PI);
        for i in 1..n {
            let weight = if i % 2 == 1 { 4.0 } else { 2.0 };
            total += weight * integrand(-0.5 * PI + (i as f64) * h);
        }
        let v_inter = total * h / 3.0;
        (4.0 / 3.0) * PI * r_sph * r_sph * r_sph - v_inter
    }

    enum Pose {
        Origin,
        Far,
        Turned,
        TurnedFar,
        Skew,
        SkewFar,
    }

    let apply_pose = |body: &Body, pose: &Pose, scale: f64| {
        let shift = [100.0 * scale, -200.0 * scale, 50.0 * scale];
        match pose {
            Pose::Origin => {}
            Pose::Far => {
                body.transform(&solidcore_ops::affine::translation(shift).unwrap())
                    .unwrap();
            }
            Pose::Turned | Pose::TurnedFar => {
                body.transform(
                    &solidcore_ops::affine::rotation([0.0; 3], [1.0, 2.0, 2.0], 0.7).unwrap(),
                )
                .unwrap();
                if matches!(pose, Pose::TurnedFar) {
                    body.transform(&solidcore_ops::affine::translation(shift).unwrap())
                        .unwrap();
                }
            }
            Pose::Skew | Pose::SkewFar => {
                body.transform(
                    &solidcore_ops::affine::rotation([0.0; 3], [2.0, -1.0, 3.0], 1.13).unwrap(),
                )
                .unwrap();
                if matches!(pose, Pose::SkewFar) {
                    body.transform(&solidcore_ops::affine::translation(shift).unwrap())
                        .unwrap();
                }
            }
        }
    };

    let cases: &[(&str, f64, f64, Pose)] = &[
        // All five affected poses from #32800 plus `far` control at R = 10_000, g = -2e-5.
        ("R10000 g=-2e-5 origin", 10_000.0, -0.00002, Pose::Origin),
        ("R10000 g=-2e-5 far", 10_000.0, -0.00002, Pose::Far),
        ("R10000 g=-2e-5 turned", 10_000.0, -0.00002, Pose::Turned),
        (
            "R10000 g=-2e-5 turned+far",
            10_000.0,
            -0.00002,
            Pose::TurnedFar,
        ),
        ("R10000 g=-2e-5 skew", 10_000.0, -0.00002, Pose::Skew),
        ("R10000 g=-2e-5 skew+far", 10_000.0, -0.00002, Pose::SkewFar),
        // Sweep across the #32800 gap table at R = 10_000, R = 10, R = 0.1.
        ("R10000 g=-1e-3 origin", 10_000.0, -0.001, Pose::Origin),
        ("R10000 g=-3e-5 origin", 10_000.0, -0.00003, Pose::Origin),
        ("R10000 g=-1.5e-5 origin", 10_000.0, -0.000015, Pose::Origin),
        ("R10000 g=-1e-5 origin", 10_000.0, -0.00001, Pose::Origin),
        ("R10000 g=0 origin", 10_000.0, 0.0, Pose::Origin),
        ("R10 g=-2e-5 origin", 10.0, -0.00002, Pose::Origin),
        ("R10 g=-2e-5 turned+far", 10.0, -0.00002, Pose::TurnedFar),
        ("R0.1 g=-2e-5 origin", 0.1, -0.00002, Pose::Origin),
    ];

    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names().iter().copied())
                .unwrap();
        }
        for (label, r_sph, g, pose) in cases {
            let r_sph = *r_sph;
            let g = *g;
            let r_cyl = r_sph * 0.5;
            let want_vol = sphere_minus_cyl_inward(r_sph, r_cyl, g);
            let a = make_sphere([0.0; 3], r_sph).unwrap();
            // Match `solid.cylinder`: extrude a full circle starting at SEAM_ANGLE = 0.6131.
            let seam = 0.6131_f64;
            let circle = Curve::Arc {
                center: [r_cyl + g, 0.0, -1.5 * r_sph],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r_cyl,
                start: seam,
                end: seam + TAU,
            };
            let b = extrude(
                &[circle],
                [0.0, 0.0, 1.0],
                3.0 * r_sph,
                0.0,
                DraftCorner::Round,
                true,
            )
            .unwrap();
            apply_pose(&a, pose, r_sph / 10.0);
            apply_pose(&b, pose, r_sph / 10.0);
            let (ra, _) = a.to_record().unwrap();
            let poles: Vec<[f64; 3]> = ra.vertices.iter().map(|v| v.point).collect();
            match boolean(a, b, BooleanOp::Subtract) {
                Ok(Some(res)) => {
                    let (rrec, _) = res.to_record().unwrap();
                    let (res_rt, _) = Body::from_record(&rrec, true).unwrap();
                    let chk_raw = res.check(CheckLevel::All).unwrap();
                    let chk = res_rt.check(CheckLevel::All).unwrap();
                    let mut pole_on_cyl = false;
                    if g.abs() > 1.2e-5 {
                        for face in &rrec.faces {
                            if !matches!(face.surface, Surface::Cylinder { .. }) {
                                continue;
                            }
                            for lp in &face.loops {
                                let check_vtx = |vi: u32, pole_on_cyl: &mut bool| {
                                    let pt = rrec.vertices[vi as usize].point;
                                    for &pole in &poles {
                                        let d = ((pt[0] - pole[0]).powi(2)
                                            + (pt[1] - pole[1]).powi(2)
                                            + (pt[2] - pole[2]).powi(2))
                                        .sqrt();
                                        if d < 0.25 * g.abs() {
                                            *pole_on_cyl = true;
                                        }
                                    }
                                };
                                match lp {
                                    solidcore_record::brep::Loop::Edges { edges } => {
                                        for oe in edges {
                                            for vi in rrec.edges[oe.edge as usize].vertices {
                                                check_vtx(vi, &mut pole_on_cyl);
                                            }
                                        }
                                    }
                                    solidcore_record::brep::Loop::Vertex { vertex } => {
                                        check_vtx(*vertex, &mut pole_on_cyl);
                                    }
                                }
                            }
                        }
                    }
                    if !chk.is_valid() {
                        failures.push(format!("{label} all_on={all_on}: invalid: {}", chk.text));
                    } else if !chk_raw.is_valid() {
                        failures.push(format!(
                            "{label} all_on={all_on}: raw invalid: {}",
                            chk_raw.text
                        ));
                    } else if pole_on_cyl {
                        failures.push(format!(
                            "{label} all_on={all_on}: cylinder face absorbed a sphere pole vertex"
                        ));
                    } else if res.solid_count().unwrap() != 1 {
                        failures.push(format!(
                            "{label} all_on={all_on}: expected 1 solid, got {}",
                            res.solid_count().unwrap()
                        ));
                    } else {
                        match res.volume(1e-7) {
                            Ok(vol) => {
                                let tol = want_vol * 1e-6;
                                if !vol.is_finite() || (vol - want_vol).abs() > tol {
                                    failures.push(format!(
                                        "{label} all_on={all_on}: vol={vol:.6}, want={want_vol:.6}"
                                    ));
                                }
                            }
                            Err(e) => {
                                failures.push(format!("{label} all_on={all_on}: volume err={e:?}"));
                            }
                        }
                    }
                }
                Ok(None) => failures.push(format!("{label} all_on={all_on}: unexpectedly empty")),
                Err(e) => failures.push(format!("{label} all_on={all_on}: err={e:?}")),
            }
        }
    }
    all_fixes();
    assert!(
        failures.is_empty(),
        "issue #32800 failed {} case(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A plate drilled by a tube leaning 30 degrees: the intersection edges lie on the tube's
/// cylinder, where the merge carries the tube face's own trims (the intersector's UV curves)
/// only where their gap from the edge at equal parameters is proved within the edge's
/// tolerance. The result passes the full check, and its volume is the plate's less the leaning
/// hole's: a cylinder of radius r cut by two parallel planes t apart at 30 degrees from its
/// normal section is pi r^2 t / cos 30.
#[test]
#[allow(clippy::disallowed_methods)] // the closed form's angle
fn a_leaning_drill_keeps_its_carried_trims_within_tolerance() {
    let (r, t, lean) = (3.0_f64, 10.0_f64, 30.0_f64.to_radians());
    let plate = make_box([0.0, 0.0, 0.0], [60.0, 60.0, t]).unwrap();
    let drill = solidcore_ops::make_cylinder([0.0, 0.0, -40.0], r, 80.0).unwrap();
    drill
        .transform(&solidcore_ops::affine::rotation([0.0; 3], [1.0, 0.0, 0.0], lean).unwrap())
        .unwrap();
    drill
        .transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [30.0, 30.0, 0.5 * t, 1.0],
        ])
        .unwrap();
    let cut = boolean(plate, drill, BooleanOp::Subtract).unwrap().unwrap();
    let chk = cut.check(CheckLevel::All).unwrap();
    assert_eq!(chk.failures, 0, "{}", chk.text);
    let v = cut.volume(1e-10).unwrap();
    let want = 60.0 * 60.0 * t - PI * r * r * t / lean.cos();
    assert!((v - want).abs() <= 1e-6 * want, "{v} against {want}");
}

/// The same leaning drill, cut on the kernel: the boolean carries the tube's own trims (the
/// intersector's UV curves) onto at least one edge it made on the tube's cylinder, each only
/// on a proved gap within the edge's tolerance (`intersection_trims_carried`; on main every
/// made edge on a cylinder dropped its curve again, so none was carried). Every trim the
/// cylinder's face holds then lies within its edge's tolerance of the edge's curve at equal
/// parameters: `|C(t) - S(W(t))| <= tol` at 257 parameters along each edge.
#[test]
#[allow(clippy::disallowed_methods)] // the closed form's angle and the test's samples
fn a_leaning_drill_carries_its_cylinder_trims_within_the_edge_tolerance() {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::edgeuse;
    use solidcore::Point2;

    let (r, t, lean) = (3.0_f64, 10.0_f64, 30.0_f64.to_radians());
    let plate = make_box([0.0, 0.0, 0.0], [60.0, 60.0, t]).unwrap();
    let drill = solidcore_ops::make_cylinder([0.0, 0.0, -40.0], r, 80.0).unwrap();
    drill
        .transform(&solidcore_ops::affine::rotation([0.0; 3], [1.0, 0.0, 0.0], lean).unwrap())
        .unwrap();
    drill
        .transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [30.0, 30.0, 0.5 * t, 1.0],
        ])
        .unwrap();
    let mut k = solidcore::Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..solidcore::Kernel::default()
    };
    let mut held: Vec<_> = [plate, drill]
        .iter()
        .map(|b| {
            let record = b.to_record().unwrap().0;
            solidcore_convert::brep::to_kernel(&mut k, &record, true)
                .unwrap()
                .0
        })
        .collect();
    let drill = held.pop().unwrap();
    let plate = held.pop().unwrap();
    k.work_counters.reset();
    let cut = solidcore::boolean::api_brep::boolean_difference(&mut k, plate, drill).unwrap();
    assert!(
        k.work_counters.intersection_trims_carried() > 0,
        "no made edge on the tube's cylinder carried its trim"
    );
    let mut checked = 0;
    for &e in cut.edge_list() {
        let rec = cut.edge(e).unwrap();
        let (tol, ivl) = (rec.tolerance, rec.interval);
        let curve = rec.curve.as_ref().unwrap();
        for &eu in &rec.edgeuses {
            let (Some(trim), Some(holder)) = edgeuse::p1::uv_trim_curve(&cut, eu).unwrap() else {
                continue;
            };
            let f = edgeuse::p1::face(&cut, holder).unwrap().unwrap();
            let surface = cut.face(f).unwrap().surface.as_ref().unwrap();
            if !matches!(surface.kind(), SurfaceKind::Cone(_)) {
                continue;
            }
            for i in 0..=256 {
                let s = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 256.0;
                let c = curve.evaluate_point(&k, s).unwrap();
                let w = trim.evaluate_point(&k, s).unwrap();
                let p = surface.evaluate_point(&k, Point2::new(w.x, w.y)).unwrap();
                let gap = (c - p).length();
                assert!(
                    gap <= tol,
                    "edge {e:?} at {s}: {gap:e} past its tolerance {tol:e}"
                );
            }
            checked += 1;
        }
    }
    assert!(checked >= 2, "the cylinder's face held {checked} trims");
}

/// tangency-labs/solidcraft#33627: two pins of radius 0.07, 0.14 apart (tangent along a line),
/// through the bottom of a 4 x 4 x 1 block, and a box 5e-6 off the side of one pin. Each pair
/// unites into a valid body, but the union of all of them cuts the block's bottom face with
/// three hole loops that touch: the pins' circles at their tangent point, the box's edge within
/// the tolerance of one circle. In exact geometry that union is not a manifold body (the pins
/// meet along a line); it came back with the right volume and the check failing (Face test 38,
/// loops not disjoint). It is refused by name, never returned invalid, and the pairs still
/// build.
#[test]
fn a_union_whose_face_loops_would_touch_is_refused_not_returned_invalid() {
    let scene = || {
        let block = make_box([-2.0, -2.0, 0.0], [4.0, 4.0, 1.0]).unwrap();
        let p1 = solidcore_ops::make_cylinder([1.5, -0.07, -0.14], 0.07, 0.3).unwrap();
        let p2 = solidcore_ops::make_cylinder([1.5, 0.07, -0.14], 0.07, 0.3).unwrap();
        let q = make_box([1.5 + 0.07 + 5e-6, -0.12, -0.14], [0.1, 0.1, 0.3]).unwrap();
        (block, p1, p2, q)
    };
    let valid = |b: &Body| b.check(CheckLevel::All).unwrap().is_valid();
    let u = |a: Body, b: Body| boolean(a, b, BooleanOp::Union);
    // every pair builds a valid body
    let (block, p1, p2, q) = scene();
    let pq = u(p1, q).unwrap().unwrap();
    assert!(valid(&pq));
    let bp = u(block, p2).unwrap().unwrap();
    assert!(valid(&bp));
    // the union of all is refused, or a valid body
    match u(bp, pq) {
        Err(Error::Refused { reason, .. }) => {
            assert!(reason.contains("two loops touching"), "{reason}");
        }
        Ok(Some(r)) => assert!(valid(&r), "a union returned invalid"),
        other => panic!("{other:?}"),
    }
}

/// Two equal balls of radius 5, the second moved 3e-5 along y (#33616): their union is
/// 2V − lens, their common part the lens π(4r + d)(2r − d)²/12, and each less the other the
/// crescent V − lens, about 2.4e-3. The circle they meet in runs within the tolerance of both
/// balls' poles, which lie 3e-5 apart, farther than the 2e-5 that would make them one vertex,
/// so no piece of the circle was imprinted and every operation gave one ball back unchanged
/// (the crescent came back as the whole ball). Each answer is now the closed form or a refusal,
/// never an operand given back as the result.
#[test]
fn balls_a_hair_apart_never_give_an_operand_back() {
    all_fixes();
    let (r, d) = (5.0, 3e-5);
    let ball = 4.0 / 3.0 * PI * r * r * r;
    let lens = PI * (4.0 * r + d) * (2.0 * r - d) * (2.0 * r - d) / 12.0;
    for first_a in [true, false] {
        for (op, want) in [
            (BooleanOp::Union, 2.0 * ball - lens),
            (BooleanOp::Intersect, lens),
            (BooleanOp::Subtract, ball - lens),
        ] {
            let a = make_sphere([0.0, 0.0, 5.0], r).unwrap();
            let b = make_sphere([0.0, d, 5.0], r).unwrap();
            let (x, y) = if first_a { (a, b) } else { (b, a) };
            match boolean(x, y, op) {
                // the one refusal this case may give: the intersection, found but not imprinted
                Err(e) => assert!(
                    matches!(
                        e,
                        Error::Refused { reason, .. }
                            if reason == solidcore::error::boolean::BooleanFailure::INTERSECTION_NOT_IMPRINTED
                    ),
                    "{op:?} (A first {first_a}): {e:?}"
                ),
                Ok(None) => panic!("{op:?} (A first {first_a}): empty, the answer is {want}"),
                Ok(Some(body)) => {
                    let v = body.volume(1e-10).unwrap();
                    assert!(
                        (v - want).abs() <= 1e-9 * ball,
                        "{op:?} (A first {first_a}): {v} against {want}"
                    );
                }
            }
        }
    }
}

/// The cube (-5,-5,-10)-(5,5,0) less the half-space below the plane z = s·y (a block turned
/// atan(s) about the x axis): the wedge under the half of the top where y < 0, of volume
/// 10 · 5 · 5s / 2 = 125 s, 5s thick at its end. The top lies within the tolerance of the
/// plane over its whole face at these slopes, which the coincident-strip rule took for a
/// coincident pair with the plane and gave no curve for their crossing. The cube's sides meet
/// the plane in curves that end on that crossing, so they were left ending in nothing: at
/// s = 2e-6 the cut was refused as an intersection loop left open, at 3e-6 the 1.5e-5-thick
/// wedge came back empty. A strip is a coincident pair only between an edge of each face;
/// a face lying in the other plane by itself keeps the crossing. Up to 2e-6 the wedge is
/// no thicker than a zone tolerance and may be empty; from 3e-6 on it is built.
#[test]
#[allow(clippy::disallowed_methods)] // the test operands, not ops computing geometry
fn a_wedge_a_hair_steep_is_cut_or_empty_never_refused() {
    all_fixes();
    for s in [1e-6_f64, 2e-6, 3e-6, 4e-6, 6e-6, 1e-5, 1e-4, 1e-3] {
        let cube = make_box([-5.0, -5.0, -10.0], [10.0, 10.0, 10.0]).unwrap();
        let below = make_box([-20.0, -20.0, -30.0], [40.0, 40.0, 30.0]).unwrap();
        let (sn, cs) = (det::sin(det::atan(s)), det::cos(det::atan(s)));
        // rows: the images of x, y and z under the turn about x; row 3: no translation
        below
            .transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, cs, sn, 0.0],
                [0.0, -sn, cs, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
        let wedge = 125.0 * s;
        match boolean(cube, below, BooleanOp::Subtract).unwrap() {
            None => assert!(
                s <= 2e-6,
                "slope {s:e}: the wedge {wedge:e} came back empty"
            ),
            Some(w) => {
                assert!(w.is_manifold_solid().unwrap(), "slope {s:e}");
                let v = w.volume(1e-12).unwrap();
                assert!(
                    (v - wedge).abs() <= 1e-6 * wedge,
                    "slope {s:e}: {v:e} against {wedge:e}"
                );
            }
        }
    }
}

/// #32208: a cone (base radius 15, height 20, apex up) whose apex sits 0.00002 or 0.00005 inside
/// a block's underside, joined to or intersected with the block, at sizes 1 and 1000. The
/// underside cuts the cone in a circle of radius 15/20 times the depth (1.5e-5 at 0.00002),
/// about 9.4e-5 round, nine body tolerances: a short edge, still longer than its tolerance.
///
/// The join keeps the block with the cone below it: the block's six faces, its underside with
/// the circle as a hole, the cone's side up to the circle and its base. Faces 8; edges 15 (the
/// block's 12, the circle, the cone's seam, its base circle); vertices 10 (the block's 8, one on
/// each circle). Volume: the block's plus the cone's, π/3·15²·20 = 1500π scaled, less the
/// tip π/3·r²·d above the underside. The intersect keeps the tip: the cone's side from the circle
/// to the apex and the disc of the underside inside the circle. Faces 2, edges 2 (the circle,
/// the seam), vertices 2 (the circle's, the apex); volume π/3·r²·d.
///
/// Every edge is exact on both its faces (lines, and circles of the cone and the plane), so no
/// edge needs more tolerance than two zone tolerances, the intersection tolerance; the circle
/// was given 9.79e-5 when it was dropped to a generator.
///
/// Each case is built as the issue's poses are: as above, turned by an exact rotation, and
/// turned and moved by (100000, -200000, 50000). The tip at size 1000 and every body far from
/// the origin are not measured: the volume integral takes each face's term about the origin,
/// and the measure refuses the tip, 4.7e-15 at 2e4 from it, at every accuracy up to 1e-6
/// (status 1001). Measuring such bodies is #29866's; here they must be valid solids of the
/// right topology.
#[test]
fn issue_32208_cone_apex_a_hair_inside_a_block_face_joins_and_intersects() {
    // the issue's poses: as built, turned by an exact rotation, and turned and moved far
    let rot = [
        [1.0 / 3.0, 2.0 / 3.0, -2.0 / 3.0, 0.0],
        [2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 0.0],
        [2.0 / 3.0, -2.0 / 3.0, -1.0 / 3.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut far = rot;
    far[3] = [100_000.0, -200_000.0, 50_000.0, 1.0];
    let poses = [
        ("origin", None),
        ("turned", Some(rot)),
        ("turned+far", Some(far)),
    ];
    let mut failures = Vec::new();
    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names().iter().copied())
                .unwrap();
        }
        for scale in [1.0_f64, 1000.0] {
            for depth in [0.00002_f64, 0.00005] {
                for (op, name) in [
                    (BooleanOp::Union, "join"),
                    (BooleanOp::Intersect, "intersect"),
                ] {
                    for (pose, xform) in poses {
                        // (the issue's intersects are 0.00002 deep; turned, the tip 0.00005 deep
                        // fails the check's Brep test 8, its infinite region, another defect)
                        if op == BooleanOp::Intersect && depth > 0.00002 && pose != "origin" {
                            continue;
                        }
                        let label =
                            format!("{name} scale {scale} depth {depth} {pose} all_on={all_on}");
                        let (r0, h) = (15.0 * scale, 20.0 * scale);
                        let cone =
                            make_cone([30.0 * scale, 20.0 * scale, 0.0], r0, 0.0, h).unwrap();
                        let block = make_box(
                            [0.0, 0.0, h - depth],
                            [60.0 * scale, 40.0 * scale, 25.0 * scale],
                        )
                        .unwrap();
                        if let Some(m) = xform {
                            cone.transform(&m).unwrap();
                            block.transform(&m).unwrap();
                        }
                        let r = r0 / h * depth;
                        let tip = PI / 3.0 * r * r * depth;
                        let block_volume = 60.0 * scale * 40.0 * scale * 25.0 * scale;
                        let (want_counts, want_volume) = match op {
                            BooleanOp::Union => {
                                ([8, 15, 10], block_volume + PI / 3.0 * r0 * r0 * h - tip)
                            }
                            _ => ([2, 2, 2], tip),
                        };
                        match boolean(cone, block, op) {
                            Ok(Some(res)) => {
                                let chk = res.check(CheckLevel::All).unwrap();
                                if !chk.is_valid() {
                                    failures.push(format!("{label}: invalid:\n{}", chk.text));
                                    continue;
                                }
                                if !res.is_manifold_solid().unwrap() {
                                    failures.push(format!("{label}: not a manifold solid"));
                                    continue;
                                }
                                let counts = res.counts().unwrap();
                                if counts != want_counts {
                                    failures.push(format!(
                                        "{label}: counts {counts:?}, want {want_counts:?}"
                                    ));
                                }
                                let (_, brep) = common::kernel_copy(&res);
                                let widest = brep
                                    .edges()
                                    .iter()
                                    .map(|(_, e)| e.tolerance)
                                    .fold(0.0_f64, f64::max);
                                if widest > 2.0 * res.tolerance().unwrap() {
                                    failures.push(format!(
                                        "{label}: an edge's tolerance is {widest:e}"
                                    ));
                                }
                                if pose == "turned+far"
                                    || (op == BooleanOp::Intersect && scale > 1.0)
                                {
                                    continue;
                                }
                                match res.volume(1e-9) {
                                    Ok(got) if (got - want_volume).abs() <= 1e-6 * want_volume => {}
                                    got => failures.push(format!(
                                        "{label}: volume {got:?}, want {want_volume:e}"
                                    )),
                                }
                            }
                            Ok(None) => failures.push(format!("{label}: empty result")),
                            Err(e) => failures.push(format!("{label}: err={e:?}")),
                        }
                    }
                }
            }
        }
    }
    all_fixes();
    assert!(
        failures.is_empty(),
        "#32208 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #29866: the tip a block's underside cuts off a cone (base radius 0.15, height 0.2, apex up)
/// is a cone of height `d` and base radius `r = 0.15/0.2 d`: two faces (its side and the disc
/// of the underside), two edges (the circle and the seam), two vertices, volume `π/3 r² d`.
/// The cut keeps the rest: three faces, edges and vertices less the seam's lost end at the
/// apex (3, 3, 2), volume `π/3 0.15² 0.2` less the tip's.
///
/// The depths: the issue's 1e-5 row with the plane a hair lower, its other three rows, the
/// depths whose circle is a hair narrower than a step of the sector test (the steps are 2, 4,
/// 16 and 64 body tolerances; the circle is 1.5 d wide), and one between. Each is built as
/// the issue has it, a thousand times larger and a hundred times smaller (the same depths), and
/// turned and moved by (100000, -200000, 50000). The volumes are read with the apex moved to the
/// origin, where the integral's terms are the tip's own size; a coordinate `x` far off holds
/// the tip's shape to a few roundings of `x`.
#[test]
fn a_cone_tip_deeper_than_the_tolerance_is_kept_by_an_intersect_and_taken_by_a_cut() {
    all_fixes();
    let mut far = [
        [1.0 / 3.0, 2.0 / 3.0, -2.0 / 3.0, 0.0],
        [2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 0.0],
        [2.0 / 3.0, -2.0 / 3.0, -1.0 / 3.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let turned = far;
    far[3] = [100_000.0, -200_000.0, 50_000.0, 1.0];
    let mut failures = Vec::new();
    for (size, pose, xform) in [
        (1.0, "as built", None),
        (0.01, "small", None),
        (1000.0, "large", None),
        (1.0, "turned", Some(turned)),
        (1.0, "turned and far", Some(far)),
    ] {
        let (r0, h) = (0.15 * size, 0.2 * size);
        for depth in [
            1.01e-5, 1.5e-5, 2e-5, 2.65e-5, 3e-5, 5e-5, 1e-4, 1.05e-4, 4.22e-4, 1e-3,
        ] {
            let r = 0.75 * depth;
            let tip = PI / 3.0 * r * r * depth;
            for (op, counts, volume) in [
                (BooleanOp::Intersect, [2, 2, 2], tip),
                (BooleanOp::Subtract, [3, 3, 2], PI / 3.0 * r0 * r0 * h - tip),
            ] {
                // (turned, a tip about as deep as the two bodies' tolerances together fails the
                // check's Brep test 8: the ray that finds its infinite region runs at its edge,
                // another defect)
                let ray_at_edge = (2.5e-5..=5e-5).contains(&depth);
                if op == BooleanOp::Intersect && xform.is_some() && ray_at_edge {
                    continue;
                }
                let label = format!("{pose}, {op:?}, depth {depth:e}");
                let cone = make_cone([0.3 * size, 0.2 * size, 0.0], r0, 0.0, h).unwrap();
                let block =
                    make_box([0.0, 0.0, h - depth], [0.6 * size, 0.4 * size, 0.25 * size]).unwrap();
                if let Some(m) = xform {
                    cone.transform(&m).unwrap();
                    block.transform(&m).unwrap();
                }
                let got = match boolean(cone, block, op) {
                    Ok(Some(body)) => body,
                    other => {
                        failures.push(format!("{label}: {:?}", other.err()));
                        continue;
                    }
                };
                let check = got.check(CheckLevel::All).unwrap();
                if !check.is_valid() {
                    failures.push(format!("{label}: {}", check.text));
                }
                if got.counts().unwrap() != counts {
                    failures.push(format!("{label}: {:?}", got.counts().unwrap()));
                }
                let apex = [0.3 * size, 0.2 * size, h];
                let apex = xform.map_or(apex, |m| {
                    [0, 1, 2].map(|c| m[3][c] + (0..3).map(|r| apex[r] * m[r][c]).sum::<f64>())
                });
                let mut home = [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ];
                home[3] = [-apex[0], -apex[1], -apex[2], 1.0];
                got.transform(&home).unwrap();
                let coordinate = apex.iter().fold(size, |a, x| a.max(x.abs()));
                let rel = 1e-6 + 30.0 * f64::EPSILON * coordinate / depth;
                match got.volume(1e-7) {
                    Ok(v) if (v - volume).abs() <= rel * volume => {}
                    v => failures.push(format!("{label}: volume {v:?}, want {volume:e}")),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #29866: a block over a cone's tip that leans a little, by 6e-5 to 2.7e-2 radians: the section
/// is an ellipse, whose points lie nearer the apex on one side. These build without a reach. With
/// the reach of a square section, part of the loop was taken onto the apex and they were refused
/// or came out wrong. The cut keeps the cone (three faces), the join is one body of the block's
/// six faces and the cone's two, and the intersect is the tip (two).
#[test]
#[allow(clippy::disallowed_methods)] // the block's turn
fn a_cone_tip_under_a_leaning_face_is_cut_joined_and_kept() {
    all_fixes();
    let h = 0.2;
    let mut failures = Vec::new();
    for (r, depth, lean) in [
        (0.4, 1.05e-5, 1e-4),
        (0.2, 1.968e-5, 2.271e-3),
        (0.2, 1.929e-5, 5.475e-3),
        (0.15, 2.607e-5, 3.994e-3),
        (0.15, 2.103e-5, 6.184e-5),
        (0.3, 1.345e-5, 2.664e-2),
        (0.3, 1.325e-5, 1.187e-2),
    ] {
        // the cone's apex at the origin, the block turned about it, both moved then
        let (s, c) = (det::sin(lean), det::cos(lean));
        let turn = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, c, s, 0.0],
            [0.0, -s, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for (moved, at) in [(false, [0.0; 3]), (true, [0.3, 0.2, 0.7])] {
            let home = [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [at[0], at[1], at[2], 1.0],
            ];
            let (of_cone, of_block) = (PI / 3.0 * r * r * h, 2.0 * 2.0 * 1.0);
            for (op, faces, volume) in [
                (BooleanOp::Subtract, 3, of_cone),
                (BooleanOp::Union, 8, of_cone + of_block),
                (BooleanOp::Intersect, 2, 0.0),
            ] {
                let label = format!("r {r}, depth {depth:e}, lean {lean:e}, moved {moved}, {op:?}");
                let cone = make_cone([0.0, 0.0, -h], r, 0.0, h).unwrap();
                let block = make_box([-1.0, -1.0, -depth], [2.0, 2.0, 1.0]).unwrap();
                block.transform(&turn).unwrap();
                cone.transform(&home).unwrap();
                block.transform(&home).unwrap();
                let got = match boolean(cone, block, op) {
                    Ok(Some(body)) => body,
                    other => {
                        failures.push(format!("{label}: {:?}", other.err()));
                        continue;
                    }
                };
                let (count, solids) = (got.counts().unwrap()[0], got.solid_count().unwrap());
                let valid = got.check(CheckLevel::All).unwrap().is_valid();
                // (the tip itself, 1e-14 at most, is below the volumes' own rounding)
                let v = got.volume(1e-9).unwrap();
                if (count, solids, valid) != (faces, 1, true) || (v - volume).abs() > 1e-9 {
                    failures.push(format!(
                        "{label}: {count} faces, {solids} solids, valid {valid}, volume {v}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #29866: a cone whose apex is at most the body tolerance, 1e-5, inside the block only
/// touches it: the plane, known to that tolerance, passes the apex. The intersect is empty and
/// the cut leaves the cone (two faces, two edges, two vertices), at both sizes. Past 8e-6 the
/// circle, farther than the tolerance from the apex along the side (1.25 times the depth), was
/// still imprinted as a loop on the apex, and the bodies were refused or the whole cone.
#[test]
fn a_cone_tip_within_the_tolerance_is_a_touch() {
    all_fixes();
    for size in [1.0, 100.0] {
        let (r0, h) = (0.15 * size, 0.2 * size);
        for depth in [5e-6, 8.5e-6, 9e-6, 9.9e-6] {
            let bodies = || {
                let cone = make_cone([0.3 * size, 0.2 * size, 0.0], r0, 0.0, h).unwrap();
                let block =
                    make_box([0.0, 0.0, h - depth], [0.6 * size, 0.4 * size, 0.25 * size]).unwrap();
                (cone, block)
            };
            let (cone, block) = bodies();
            let kept = boolean(cone, block, BooleanOp::Intersect).unwrap();
            assert!(kept.is_none(), "size {size}, depth {depth:e}");
            let (cone, block) = bodies();
            let cut = boolean(cone, block, BooleanOp::Subtract).unwrap().unwrap();
            assert!(cut.check(CheckLevel::All).unwrap().is_valid());
            assert_eq!(
                cut.counts().unwrap(),
                [2, 2, 2],
                "size {size}, depth {depth:e}"
            );
            let (v, want) = (cut.volume(1e-9).unwrap(), PI / 3.0 * r0 * r0 * h);
            assert!((v - want).abs() <= 1e-9 * want, "{v} against {want}");
        }
    }
}

/// Forms QA's join: a thickened Form surfaced on a box's top face (box 60 x 40 x 20 about
/// z = 10, the Form's cage raised 10-18 mm inside, thickened 3 mm) united with the box, both as
/// SolidCraft hands them over (records). The Form's rim is the limit curve of its cage's edge:
/// on z = 20 along the long sides, rounded in at the corners, where each corner patch is a
/// triangle collapsed to a point at `u = 0` whose side `v = 1` is the rim, and lifting off the
/// plane past the box's ends. So the two bodies only touch, along curves in z = 20, and the
/// union is both of them: V = 60 x 40 x 20 + V(Form), the Form's own volume as the kernel
/// measures it.
///
/// The merge projects the rim edge onto a corner patch, and the drop started at the patch's
/// pole with the pole's own `v` (0.553), the next control point on the pole a hair away, then
/// turned to the rim's `v = 1`: a trim whose first two control points coincide with a cusp
/// (`SmBSplineCurve` tests 3 and 13), refused by the check of the body read back from its
/// record, and a union that took 8.6 s. The trim's ends on the pole now run straight into it
/// (`topology::edgeuse::p3::straighten_pole_ends`).
#[test]
fn a_form_resting_on_a_box_joins_with_trims_that_run_straight_into_its_corner_poles() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let gz: &[u8] = include_bytes!("data/forms_join_rim_on_face.bodies.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let mut records: Value = serde_json::from_str(&text).unwrap();
    let mut body = |name: &str| {
        let record: solidcore_record::brep::Brep =
            serde_json::from_value(records[name].take()).unwrap();
        Body::from_record(&record, true).unwrap().0
    };
    let (block, form) = (body("b2"), body("b86"));
    let (v_box, v_form) = (block.volume(1e-10).unwrap(), form.volume(1e-10).unwrap());
    assert!((v_box - 48_000.0).abs() <= 1e-9 * 48_000.0, "{v_box}");
    let joined = boolean(block, form, BooleanOp::Union).unwrap().unwrap();
    let v = joined.volume(1e-10).unwrap();
    assert!(
        (v - (v_box + v_form)).abs() <= 1e-9 * v,
        "{v} against {v_box} + {v_form}"
    );
    // the body as SolidCraft keeps it: its record, read back and checked whole
    let (record, _) = joined.to_record().unwrap();
    let (back, _) = Body::from_record(&record, true).unwrap();
    let report = back.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// A cylinder of `radius` along X from x = -20 to 20 with its axis at height `z`.
fn x_rod(z: f64, radius: f64) -> Body {
    let c = solidcore_ops::make_cylinder([0.0, 0.0, 0.0], radius, 40.0).unwrap();
    c.transform(&[
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [-20.0, 0.0, z, 1.0],
    ])
    .unwrap();
    c
}

/// The volume a cylinder along X of radius `rho`, its axis at height `z` and longer than the
/// sphere, takes from a sphere of radius 10 at the origin: over the cylinder's cross-section
/// (polar about its axis, `y = r sin t`, `Z = z + r cos t`), the sphere's chord along X,
/// `2 sqrt(100 - y^2 - Z^2)`. For each `t` the integral over `r` is closed:
/// `100 - y^2 - Z^2 = C - (r + B / 2)^2` with `B = 2 z cos t`, `C = 100 - z^2 + B^2 / 4`, and
/// `int 2 r sqrt(C - u^2) dr` (`u = r + B / 2`) is
/// `-2/3 (C - u^2)^(3/2) - B (u/2 sqrt(C - u^2) + C/2 asin(u / sqrt C))`. The integral over `t` is
/// the midpoint rule on 20,000 points, which agrees with 200,000 to 1e-12 (the integrand is
/// periodic).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn sphere_less_x_cylinder(z: f64, rho: f64) -> f64 {
    let inner = |t: f64| {
        let b = 2.0 * z * t.cos();
        let c = 100.0 - z * z + b * b / 4.0;
        let f = |r: f64| {
            let u = r + b / 2.0;
            let q = (c - u * u).max(0.0);
            let x = (u / c.sqrt()).clamp(-1.0, 1.0);
            -2.0 / 3.0 * q.powf(1.5) - b * (u / 2.0 * q.sqrt() + c / 2.0 * x.asin())
        };
        f(rho) - f(0.0)
    };
    let n = 20_000;
    let h = TAU / f64::from(n);
    let removed: f64 = (0..n).map(|i| inner((f64::from(i) + 0.5) * h)).sum::<f64>() * h;
    4.0 / 3.0 * PI * 1000.0 - removed
}

/// solidcore#3774: a sphere of radius 10 cut by a cylinder along X whose top line touches the
/// sphere's pole (axis height z = 6, radius 4; z = 8, radius 2). The two surfaces touch at the
/// pole, where the intersection's two loops cross along x = +-k y (k = sqrt(10 / rho - 1)). The
/// trace ran into that point in steps of 5e-7 mm, and the sphere's UV curve ended there at a `u`
/// other than its branch's: the result check refused the cut (coincident control points, cusps).
/// Each of the four curves now ends at the pole on one span from its last station clear of it.
/// The cut builds, passes the full check, keeps its topology (3 faces: the sphere in two pieces
/// either side of the groove, the groove; 6 edges; 4 vertices) and takes off the volume
/// [`sphere_less_x_cylinder`] gives. The cuts clear of the pole (z = 6, radius 2) are unchanged.
#[test]
fn a_sphere_cut_by_a_cylinder_touching_its_pole_passes_the_check() {
    all_fixes();
    for (z, rho, faces) in [(6.0, 4.0, 3), (8.0, 2.0, 3), (6.0, 2.0, 2)] {
        let ball = make_sphere([0.0, 0.0, 0.0], 10.0).unwrap();
        let cut = boolean(ball, x_rod(z, rho), BooleanOp::Subtract)
            .unwrap()
            .unwrap_or_else(|| panic!("z {z} rho {rho}: nothing left"));
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "z {z} rho {rho}: {report}");
        assert_eq!(cut.counts().unwrap()[0], faces, "z {z} rho {rho}");
        let want = sphere_less_x_cylinder(z, rho);
        let got = cut.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * want,
            "z {z} rho {rho}: volume {got} vs {want}"
        );
    }
}

/// solidcraft#38652: a cylinder of radius 7.006 cut by a crossing one that is a hair thinner and
/// touches its wall from inside on one side. On the other side the two walls cross in two lines
/// that pass each other a neck apart (0.079 mm for the first case); the trace that starts at the
/// touching point stepped from one line to the other there, and the extra line it drew parted the
/// result, which kept one of its two pieces with no message. Checked against the volume from the
/// two cylinders' formulas: at a height `y` square to both axes each is a strip, and the strips
/// share a parallelogram.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own formula, not ops computing geometry
fn a_cylinder_cut_by_a_thinner_one_touching_its_wall_keeps_both_ends() {
    const R: f64 = 7.006;
    const SEAM: f64 = 0.6131;
    all_fixes();
    let common = |r: f64, d: f64, angle: f64| {
        let n = 20_000;
        let (lo, hi) = ((-R).max(-d - r), R.min(r - d));
        let (mid, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
        let sum: f64 = (0..n)
            .map(|i| {
                let t = -PI / 2.0 + PI * (f64::from(i) + 0.5) / f64::from(n);
                let y = mid + half * t.sin();
                let wide = |r: f64, y: f64| (r * r - y * y).max(0.0).sqrt();
                4.0 * wide(R, y) * wide(r, y + d) * half * t.cos()
            })
            .sum();
        sum * PI / f64::from(n) / angle.sin()
    };
    let turned =
        |x: [f64; 3], y: [f64; 3]| [0, 1, 2].map(|i| x[i] * SEAM.cos() + y[i] * SEAM.sin());
    let cylinder = |base: [f64; 3], axis: [f64; 3], reference: [f64; 3], radius: f64| {
        let circle = Curve::Arc {
            center: base,
            axis,
            reference,
            radius,
            start: 0.0,
            end: TAU,
        };
        extrude(&[circle], axis, 60.0, 0.0, DraftCorner::default(), true).unwrap()
    };
    let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    // How much thinner the tool is, the angle between the axes, how far its axis lies off the
    // other's as a share of that (1: the walls touch), and which way its seam faces.
    for (thinner, degrees, share, seam) in [
        (5.517785501396588e-05, 65.6873446653226_f64, 1.0, 0),
        (1e-5, 50.0, 1.0, 0),
        (1e-5, 50.0, 1.0, 1),
        (1e-5, 90.0, 1.0, 0),
        (3e-5, 65.6873446653226, 1.001, 0),
        (1e-5, 70.0, 1.001, 0),
        (1e-4, 30.0, 1.0, 0),
        (1e-3, 40.0, 1.0, 0),
    ] {
        let case = format!("{thinner:e} thinner at {degrees} degrees, {share}, seam {seam}");
        let angle = degrees.to_radians();
        let (s, c) = (angle.sin(), angle.cos());
        let (r, d) = (R - thinner, thinner * share);
        let reference = if seam == 0 {
            turned(y, [-c, 0.0, s])
        } else {
            turned([c, 0.0, -s], y)
        };
        let a = cylinder([0.0, 0.0, -30.0], [0.0, 0.0, 1.0], turned(x, y), R);
        let b = cylinder([-30.0 * s, -d, -30.0 * c], [s, 0.0, c], reference, r);
        let cut = boolean(a, b, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{case}: {e}"))
            .unwrap_or_else(|| panic!("{case}: nothing left"));
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {}", report.text);
        let (volume, want) = (
            cut.volume(1e-6).unwrap(),
            PI * R * R * 60.0 - common(r, d, angle),
        );
        assert!(
            (volume - want).abs() < 1e-3,
            "{case}: {volume} mm3, want {want}"
        );
    }
}

/// tangency-labs/solidcraft#35134: two capped lofts sharing their middle 100-segment planar
/// section at `x = -30.5304`, where loft A (`x = -30.5344` -> `-30.5304`) is 0.004 mm thick
/// and loft B (`x = -30.5304` -> `-30.45`) is 0.0804 mm thick, must join cleanly into one
/// closed solid whose volume equals `V(A) + V(B)`.
#[test]
fn issue_35134_thin_loft_and_adjacent_loft_sharing_section_join() {
    use solidcore_ops::sweep::{loft, Curve as SweepCurve};

    const K0276: &[[f64; 2]] = &[
        [-24.0000, 225.0000],
        [24.0000, 225.0000],
        [24.0000, 238.5724],
        [23.5000, 238.8114],
        [23.0000, 239.0407],
        [22.5000, 239.2577],
        [22.0000, 239.4727],
        [21.5000, 239.6816],
        [21.0000, 239.8905],
        [20.5000, 240.0936],
        [20.0000, 240.2813],
        [19.5000, 240.4690],
        [19.0000, 240.6492],
        [18.5000, 240.8288],
        [18.0000, 241.0049],
        [17.5000, 241.1711],
        [17.0000, 241.3309],
        [16.5000, 241.4833],
        [16.0000, 241.6357],
        [15.5000, 241.7822],
        [15.0000, 241.9267],
        [14.5000, 242.0668],
        [14.0000, 242.1952],
        [13.5000, 242.3210],
        [13.0000, 242.4418],
        [12.5000, 242.5595],
        [12.0000, 242.6724],
        [11.5000, 242.7808],
        [11.0000, 242.8844],
        [10.5000, 242.9826],
        [10.0000, 243.0714],
        [9.5000, 243.1521],
        [9.0000, 243.2328],
        [8.5000, 243.3135],
        [8.0000, 243.3942],
        [7.5000, 243.4667],
        [7.0000, 243.5241],
        [6.5000, 243.5815],
        [6.0000, 243.6389],
        [5.5000, 243.6963],
        [5.0000, 243.7479],
        [4.5000, 243.7823],
        [4.0000, 243.8166],
        [3.5000, 243.8510],
        [3.0000, 243.8854],
        [2.5000, 243.9168],
        [2.0000, 243.9282],
        [1.5000, 243.9397],
        [1.0000, 243.9511],
        [0.5000, 243.9625],
        [0.0000, 243.9739],
        [-0.5000, 243.9625],
        [-1.0000, 243.9511],
        [-1.5000, 243.9397],
        [-2.0000, 243.9282],
        [-2.5000, 243.9168],
        [-3.0000, 243.8854],
        [-3.5000, 243.8510],
        [-4.0000, 243.8166],
        [-4.5000, 243.7823],
        [-5.0000, 243.7479],
        [-5.5000, 243.6963],
        [-6.0000, 243.6389],
        [-6.5000, 243.5815],
        [-7.0000, 243.5241],
        [-7.5000, 243.4667],
        [-8.0000, 243.3942],
        [-8.5000, 243.3135],
        [-9.0000, 243.2328],
        [-9.5000, 243.1521],
        [-10.0000, 243.0714],
        [-10.5000, 242.9826],
        [-11.0000, 242.8844],
        [-11.5000, 242.7808],
        [-12.0000, 242.6724],
        [-12.5000, 242.5595],
        [-13.0000, 242.4418],
        [-13.5000, 242.3210],
        [-14.0000, 242.1952],
        [-14.5000, 242.0668],
        [-15.0000, 241.9267],
        [-15.5000, 241.7822],
        [-16.0000, 241.6357],
        [-16.5000, 241.4833],
        [-17.0000, 241.3309],
        [-17.5000, 241.1711],
        [-18.0000, 241.0049],
        [-18.5000, 240.8288],
        [-19.0000, 240.6492],
        [-19.5000, 240.4690],
        [-20.0000, 240.2813],
        [-20.5000, 240.0936],
        [-21.0000, 239.8905],
        [-21.5000, 239.6816],
        [-22.0000, 239.4727],
        [-22.5000, 239.2577],
        [-23.0000, 239.0407],
        [-23.5000, 238.8114],
        [-24.0000, 238.5724],
    ];
    const K0277: &[[f64; 2]] = &[
        [-24.0000, 225.0000],
        [24.0000, 225.0000],
        [24.0000, 238.5746],
        [23.5000, 238.8137],
        [23.0000, 239.0428],
        [22.5000, 239.2598],
        [22.0000, 239.4748],
        [21.5000, 239.6837],
        [21.0000, 239.8926],
        [20.5000, 240.0957],
        [20.0000, 240.2834],
        [19.5000, 240.4710],
        [19.0000, 240.6513],
        [18.5000, 240.8309],
        [18.0000, 241.0070],
        [17.5000, 241.1731],
        [17.0000, 241.3329],
        [16.5000, 241.4853],
        [16.0000, 241.6378],
        [15.5000, 241.7842],
        [15.0000, 241.9287],
        [14.5000, 242.0689],
        [14.0000, 242.1971],
        [13.5000, 242.3230],
        [13.0000, 242.4438],
        [12.5000, 242.5616],
        [12.0000, 242.6745],
        [11.5000, 242.7828],
        [11.0000, 242.8865],
        [10.5000, 242.9847],
        [10.0000, 244.3120],
        [9.5000, 246.2530],
        [9.0000, 248.2474],
        [8.5000, 248.3268],
        [8.0000, 248.3847],
        [7.5000, 248.4426],
        [7.0000, 248.5004],
        [6.5000, 248.5532],
        [6.0000, 248.5878],
        [5.5000, 248.6224],
        [5.0000, 248.6571],
        [4.5000, 248.6917],
        [4.0000, 248.7142],
        [3.5000, 248.7257],
        [3.0000, 248.7373],
        [2.5000, 248.7488],
        [2.0000, 248.7603],
        [1.5000, 248.7624],
        [1.0000, 248.7624],
        [0.5000, 248.7624],
        [0.0000, 248.7624],
        [-0.5000, 248.7624],
        [-1.0000, 248.7624],
        [-1.5000, 248.7624],
        [-2.0000, 248.7603],
        [-2.5000, 248.7488],
        [-3.0000, 248.7373],
        [-3.5000, 248.7257],
        [-4.0000, 248.7142],
        [-4.5000, 248.6917],
        [-5.0000, 248.6571],
        [-5.5000, 248.6224],
        [-6.0000, 248.5878],
        [-6.5000, 248.5532],
        [-7.0000, 248.5004],
        [-7.5000, 248.4426],
        [-8.0000, 248.3847],
        [-8.5000, 248.3268],
        [-9.0000, 248.2474],
        [-9.5000, 246.2530],
        [-10.0000, 244.3120],
        [-10.5000, 242.9847],
        [-11.0000, 242.8865],
        [-11.5000, 242.7828],
        [-12.0000, 242.6745],
        [-12.5000, 242.5616],
        [-13.0000, 242.4438],
        [-13.5000, 242.3230],
        [-14.0000, 242.1971],
        [-14.5000, 242.0689],
        [-15.0000, 241.9287],
        [-15.5000, 241.7842],
        [-16.0000, 241.6378],
        [-16.5000, 241.4853],
        [-17.0000, 241.3329],
        [-17.5000, 241.1731],
        [-18.0000, 241.0070],
        [-18.5000, 240.8309],
        [-19.0000, 240.6513],
        [-19.5000, 240.4710],
        [-20.0000, 240.2834],
        [-20.5000, 240.0957],
        [-21.0000, 239.8926],
        [-21.5000, 239.6837],
        [-22.0000, 239.4748],
        [-22.5000, 239.2598],
        [-23.0000, 239.0428],
        [-23.5000, 238.8137],
        [-24.0000, 238.5746],
    ];
    const K0278: &[[f64; 2]] = &[
        [-24.0000, 225.0000],
        [24.0000, 225.0000],
        [24.0000, 238.6183],
        [23.5000, 238.8583],
        [23.0000, 239.0848],
        [22.5000, 239.3019],
        [22.0000, 239.5179],
        [21.5000, 239.7268],
        [21.0000, 239.9357],
        [20.5000, 240.1369],
        [20.0000, 240.3246],
        [19.5000, 240.5123],
        [19.0000, 240.6934],
        [18.5000, 240.8731],
        [18.0000, 241.0501],
        [17.5000, 241.2133],
        [17.0000, 241.3735],
        [16.5000, 241.5263],
        [16.0000, 241.6787],
        [15.5000, 241.8259],
        [15.0000, 241.9705],
        [14.5000, 242.1088],
        [14.0000, 242.2370],
        [13.5000, 242.3635],
        [13.0000, 242.4844],
        [12.5000, 242.6025],
        [12.0000, 242.7156],
        [11.5000, 242.8243],
        [11.0000, 243.7790],
        [10.5000, 245.8014],
        [10.0000, 247.8175],
        [9.5000, 248.9508],
        [9.0000, 249.1374],
        [8.5000, 249.1952],
        [8.0000, 249.2531],
        [7.5000, 249.3111],
        [7.0000, 249.3689],
        [6.5000, 249.4180],
        [6.0000, 249.4527],
        [5.5000, 249.4873],
        [5.0000, 249.5220],
        [4.5000, 249.5566],
        [4.0000, 249.5773],
        [3.5000, 249.5889],
        [3.0000, 249.6005],
        [2.5000, 249.6120],
        [2.0000, 249.6236],
        [1.5000, 249.6257],
        [1.0000, 249.6257],
        [0.5000, 249.6257],
        [0.0000, 249.6257],
        [-0.5000, 249.6257],
        [-1.0000, 249.6257],
        [-1.5000, 249.6257],
        [-2.0000, 249.6236],
        [-2.5000, 249.6120],
        [-3.0000, 249.6005],
        [-3.5000, 249.5889],
        [-4.0000, 249.5773],
        [-4.5000, 249.5566],
        [-5.0000, 249.5220],
        [-5.5000, 249.4873],
        [-6.0000, 249.4527],
        [-6.5000, 249.4180],
        [-7.0000, 249.3689],
        [-7.5000, 249.3111],
        [-8.0000, 249.2531],
        [-8.5000, 249.1952],
        [-9.0000, 249.1374],
        [-9.5000, 248.9508],
        [-10.0000, 247.8175],
        [-10.5000, 245.8014],
        [-11.0000, 243.7790],
        [-11.5000, 242.8243],
        [-12.0000, 242.7156],
        [-12.5000, 242.6025],
        [-13.0000, 242.4844],
        [-13.5000, 242.3635],
        [-14.0000, 242.2370],
        [-14.5000, 242.1088],
        [-15.0000, 241.9705],
        [-15.5000, 241.8259],
        [-16.0000, 241.6787],
        [-16.5000, 241.5263],
        [-17.0000, 241.3735],
        [-17.5000, 241.2133],
        [-18.0000, 241.0501],
        [-18.5000, 240.8731],
        [-19.0000, 240.6934],
        [-19.5000, 240.5123],
        [-20.0000, 240.3246],
        [-20.5000, 240.1369],
        [-21.0000, 239.9357],
        [-21.5000, 239.7268],
        [-22.0000, 239.5179],
        [-22.5000, 239.3019],
        [-23.0000, 239.0848],
        [-23.5000, 238.8583],
        [-24.0000, 238.6183],
    ];

    all_fixes();

    let make_sec = |x: f64, pts: &[[f64; 2]]| -> Vec<SweepCurve> {
        (0..pts.len())
            .map(|i| {
                let a = pts[i];
                let b = pts[(i + 1) % pts.len()];
                SweepCurve::Line {
                    start: [x, a[0], a[1]],
                    end: [x, b[0], b[1]],
                }
            })
            .collect()
    };

    let s0 = make_sec(-30.5344, K0276);
    let s1 = make_sec(-30.5304, K0277);
    let s2 = make_sec(-30.45, K0278);

    let a = loft(&[s0, s1.clone()], 1, true).expect("loft A builds");
    let b = loft(&[s1.clone(), s2], 1, true).expect("loft B builds");

    let rep_a = a.check(CheckLevel::All).unwrap();
    let rep_b = b.check(CheckLevel::All).unwrap();
    assert!(rep_a.is_valid(), "loft A invalid: {}", rep_a.text);
    assert!(rep_b.is_valid(), "loft B invalid: {}", rep_b.text);

    let va = a.volume(1e-9).unwrap();
    let vb = b.volume(1e-9).unwrap();

    // Both operand orders must produce one valid closed solid with volume va + vb.
    for (label, lhs, rhs) in [
        ("A + B", a.copy().unwrap(), b.copy().unwrap()),
        ("B + A", b.copy().unwrap(), a.copy().unwrap()),
    ] {
        let joined = boolean(lhs, rhs, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("union {label} must not fail: {e}"))
            .unwrap_or_else(|| panic!("union {label} must be non-empty"));
        let rep = joined.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "joined {label} invalid: {}", rep.text);
        assert_eq!(
            joined.solid_count().unwrap(),
            1,
            "joined {label} must be one closed solid"
        );
        let vj = joined.volume(1e-9).unwrap();
        assert!(
            (vj - (va + vb)).abs() <= 1e-4 * (va + vb),
            "joined {label} volume {vj} != va ({va}) + vb ({vb}) = {}",
            va + vb
        );
    }

    // Sweep thickness across the plane-simplification threshold (dx = 0.004..0.07 mm).
    for x0 in [-30.54, -30.55, -30.6] {
        let at = loft(&[make_sec(x0, K0276), s1.clone()], 1, true).unwrap();
        let vat = at.volume(1e-9).unwrap();
        let joined = boolean(at, b.copy().unwrap(), BooleanOp::Union)
            .unwrap_or_else(|e| panic!("union at x0={x0} must not fail: {e}"))
            .expect("union must be non-empty");
        let rep = joined.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "joined at x0={x0} invalid: {}", rep.text);
        assert_eq!(joined.solid_count().unwrap(), 1);
        let vj = joined.volume(1e-9).unwrap();
        assert!((vj - (vat + vb)).abs() <= 1e-4 * (vat + vb));
    }

    // Minimal 4-point reproduction isolating wall 45->46 (both orders).
    let idxs = [0usize, 1, 45, 46];
    let pick = |pts: &[[f64; 2]]| -> Vec<[f64; 2]> { idxs.iter().map(|&i| pts[i]).collect() };
    let ms0 = make_sec(-30.5344, &pick(K0276));
    let ms1 = make_sec(-30.5304, &pick(K0277));
    let ms2 = make_sec(-30.45, &pick(K0278));
    let ma = loft(&[ms0, ms1.clone()], 1, true).unwrap();
    let mb = loft(&[ms1, ms2], 1, true).unwrap();
    let vma = ma.volume(1e-9).unwrap();
    let vmb = mb.volume(1e-9).unwrap();
    for (label, lhs, rhs) in [
        ("mini A + B", ma.copy().unwrap(), mb.copy().unwrap()),
        ("mini B + A", mb, ma),
    ] {
        let joined = boolean(lhs, rhs, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("union {label} must not fail: {e}"))
            .expect("union must be non-empty");
        let rep = joined.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "joined {label} invalid: {}", rep.text);
        assert_eq!(joined.solid_count().unwrap(), 1);
        let vj = joined.volume(1e-9).unwrap();
        assert!((vj - (vma + vmb)).abs() <= 1e-4 * (vma + vmb));
    }
}

/// The area of the convex polygon `poly` (counter-clockwise, in a plane) inside the disc of
/// radius `r` about the origin: the sum over the polygon's sides of the signed area between the
/// origin and the side, within the disc. A side is cut where it crosses the circle (the roots of
/// |a + t(b - a)|² = r²); a piece inside the disc gives its triangle, ½ a × b, and a piece
/// outside gives the circular sector it subtends, ½ r² ∠(a, b).
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn polygon_in_disc(poly: &[[f64; 2]], r: f64) -> f64 {
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
    let mut area = 0.0;
    for (i, &a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let d = [b[0] - a[0], b[1] - a[1]];
        let at = |t: f64| [a[0] + t * d[0], a[1] + t * d[1]];
        let (qa, qb, qc) = (dot(d, d), 2.0 * dot(a, d), dot(a, a) - r * r);
        let mut cuts = vec![0.0];
        let disc = qb * qb - 4.0 * qa * qc;
        if disc > 0.0 {
            let root = disc.sqrt();
            for t in [(-qb - root) / (2.0 * qa), (-qb + root) / (2.0 * qa)] {
                if t > 0.0 && t < 1.0 {
                    cuts.push(t);
                }
            }
        }
        cuts.push(1.0);
        for w in cuts.windows(2) {
            let (p, q, mid) = (at(w[0]), at(w[1]), at((w[0] + w[1]) / 2.0));
            area += if dot(mid, mid) <= r * r {
                0.5 * cross(p, q)
            } else {
                0.5 * r * r * cross(p, q).atan2(dot(p, q))
            };
        }
    }
    area
}

/// The corners of the twisted leg's section at `s` (0 at x = 6, 1 at x = 30) in (y, z): a 14 × 8
/// rectangle about (12, 1), each corner on the straight line from its place in the near section
/// to its place in the far one, which is the near one turned 10° about the centre (a ruled loft).
#[allow(clippy::disallowed_methods)] // the test's operand and reference
fn leg_section(s: f64) -> [[f64; 2]; 4] {
    let (sin, cos) = 10f64.to_radians().sin_cos();
    [[-7.0, -4.0], [7.0, -4.0], [7.0, 4.0], [-7.0, 4.0]].map(|[u, v]| {
        let far = [u * cos - v * sin, u * sin + v * cos];
        [
            12.0 + (1.0 - s) * u + s * far[0],
            1.0 + (1.0 - s) * v + s * far[1],
        ]
    })
}

/// The leg of [`leg_section`] from x = 6 to x = 30, lofted ruled between its two end sections:
/// its four walls are twisted (bilinear) faces.
fn twisted_leg() -> Body {
    let section = |x: f64, s: f64| {
        let c = leg_section(s);
        (0..4)
            .map(|i| Curve::Line {
                start: [x, c[i][0], c[i][1]],
                end: [x, c[(i + 1) % 4][0], c[(i + 1) % 4][1]],
            })
            .collect::<Vec<_>>()
    };
    solidcore_ops::sweep::loft(&[section(6.0, 0.0), section(30.0, 1.0)], 1, true).unwrap()
}

/// The ball of radius 17.4 about the origin, revolved about the x axis from a half disc in the
/// plane y = 0 on +z: its seam is the meridian there.
fn socket_ball() -> Body {
    let profile = [
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 17.4,
            start: 0.0,
            end: PI,
        },
        Curve::Line {
            start: [-17.4, 0.0, 0.0],
            end: [17.4, 0.0, 0.0],
        },
    ];
    revolve(&profile, [0.0; 3], [1.0, 0.0, 0.0], TAU, true).unwrap()
}

/// The socket shell about the x axis: between the spheres of radius 14.4 and 17.4 about the
/// origin, inside the cone x = 0.4 ρ (polar angle acos 0.4) and outside the bore of radius 2.75
/// about the axis. Its profile lies in the half plane through the axis `turn` degrees from +y
/// towards +z, and the seams of its two spheres with it.
#[allow(clippy::disallowed_methods)] // the test's operand, not ops computing geometry
fn socket_shell(turn: f64) -> Body {
    let (ri, ro, bore, th) = (14.4_f64, 17.4_f64, 2.75_f64, 0.4_f64.acos());
    let (sin, cos) = turn.to_radians().sin_cos();
    let at = |r: f64, a: f64| [r * a.cos(), r * a.sin() * cos, r * a.sin() * sin];
    let (ai, ao) = ((bore / ri).asin(), (bore / ro).asin());
    let normal = [0.0, -sin, cos];
    let profile = [
        Curve::Arc {
            center: [0.0; 3],
            axis: normal,
            reference: [1.0, 0.0, 0.0],
            radius: ro,
            start: ao,
            end: th,
        },
        Curve::Line {
            start: at(ro, th),
            end: at(ri, th),
        },
        Curve::Arc {
            center: [0.0; 3],
            axis: normal.map(|c| -c),
            reference: [1.0, 0.0, 0.0],
            radius: ri,
            start: -th,
            end: -ai,
        },
        Curve::Line {
            start: at(ri, ai),
            end: at(ro, ao),
        },
    ];
    revolve(&profile, [0.0; 3], [1.0, 0.0, 0.0], TAU, true).unwrap()
}

/// The volume of the twisted leg ([`leg_section`]) inside the ball of radius 17.4 about the
/// origin: the integral over x from 6 to 17.4 of the area of the leg's section within the
/// ball's section there, the disc of radius √(17.4² - x²) about the axis
/// ([`polygon_in_disc`], exact per slice), by Simpson's rule with `n` steps.
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn leg_in_ball(n: u32) -> f64 {
    let (a, b) = (6.0, 17.4_f64);
    let h = (b - a) / f64::from(n);
    let area = |x: f64| {
        polygon_in_disc(
            &leg_section((x - 6.0) / 24.0),
            (b * b - x * x).max(0.0).sqrt(),
        )
    };
    let inner: f64 = (1..n)
        .map(|i| f64::from(2 + 2 * (i % 2)) * area(a + f64::from(i) * h))
        .sum();
    h / 3.0 * (area(a) + area(b) + inner)
}

/// A socket shell joined into the recess a ball cut for it, its seam across the recess's rim:
/// the twisted leg ([`twisted_leg`]) less the ball ([`socket_ball`]), then joined with the
/// shell ([`socket_shell`]) whose outer sphere is the ball's. The recess's rim on that sphere,
/// where the ball crossed the leg's twisted walls, is four spline edges about 1e-8 off the
/// sphere. With the shell's seam `turn` degrees from +y, the seam crosses the rim on the
/// leg's wall at z = 5 (from about 5° to 43°): the join splits the old rim edge where it
/// passes nearest the seam's point, 4.2e-8 from it at 30°, and put the vertex midway between
/// the two, 1.4e-9 beside the seam, so the result failed face test 36 ("Face Near missing
/// Seam") at 24°, 28.65°, 30°, 36° and 42°, and passed where the offset stayed under 1e-9
/// (4.3e-10 at 20°). The vertex now stays on the seam at every angle. Each result is one valid
/// solid of V = V(leg) - V(leg in ball) + V(shell), the shell lying inside the ball:
/// - V(leg) = 14·8·24·(2 + cos 10°)/3: the section at s is the rectangle scaled by
///   |1 - s + s·e^(i·10°)|, whose square integrates to (2 + cos 10°)/3;
/// - V(leg in ball) by [`leg_in_ball`], 20 000 and 40 000 steps agreeing to 1e-10 relative;
/// - V(shell) = 2π/3·(Ro³ - Ri³)·(1 - 0.4), the shell's sector of the two spheres, less the
///   bore's part of it, 2π/3·[(Ro³ - (Ro² - b²)^1.5) - (Ri³ - (Ri² - b²)^1.5)], from the cap
///   of a ball of radius R within the radius b of its axis, ∫ 2πρ·√(R² - ρ²) dρ.
#[test]
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn a_shell_joins_the_recess_of_its_sphere_with_its_seam_across_the_recess_rim() {
    all_fixes();
    let (ri, ro, bore) = (14.4_f64, 17.4_f64, 2.75_f64);
    let leg = 14.0 * 8.0 * 24.0 * (2.0 + 10f64.to_radians().cos()) / 3.0;
    let (coarse, in_ball) = (leg_in_ball(20_000), leg_in_ball(40_000));
    assert!(
        (coarse - in_ball).abs() <= 1e-10 * in_ball,
        "{coarse} {in_ball}"
    );
    let cap = |r: f64| r.powi(3) - (r * r - bore * bore).powf(1.5);
    let shell = TAU / 3.0 * ((ro.powi(3) - ri.powi(3)) * 0.6 - (cap(ro) - cap(ri)));
    let want = leg - in_ball + shell;
    let recessed = boolean(twisted_leg(), socket_ball(), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert!(
        near(volume(&recessed), leg - in_ball),
        "{}, closed form {}",
        volume(&recessed),
        leg - in_ball
    );
    let mut failures = Vec::new();
    for turn in [0.0, 8.0, 20.0, 24.0, 28.65, 30.0, 36.0, 40.5, 42.0, 60.0] {
        match boolean(
            recessed.copy().unwrap(),
            socket_shell(turn),
            BooleanOp::Union,
        ) {
            Ok(Some(r)) => {
                let report = r.check(CheckLevel::All).unwrap();
                let v = volume(&r);
                if !report.is_valid() || r.solid_count().unwrap() != 1 || !near(v, want) {
                    failures.push(format!(
                        "seam at {turn}°: {v} mm³, closed form {want}, {}",
                        report.text
                    ));
                }
            }
            other => failures.push(format!("seam at {turn}°: {other:?}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Two cylinders whose seams cross, joined: A of radius 5 about the z axis from z = -10 to 10,
/// its seam the line (5, 0, z), and B of radius 3 along x from x = -10 to 10 with its axis at
/// y = `c`, its seam the line (x, c, 3). The two seams pass `c` apart at (5, 0, 3), a point of
/// both cylinders, so the line where the cylinders meet crosses both seams there. A vertex
/// definition on a seam edge of each body is imprinted as before the seam of one body held the
/// other body's vertex (`imprint_vertex_definition`): each body's vertex is merged by its own
/// rule, and none is put onto the other body's seam, `c` beside its own. At every `c` from 0
/// to 5e-6 either way the join is one valid solid of V = V(A) + V(B) - V(A ∩ B), with
/// V(A) = 500π, V(B) = 180π and V(A ∩ B) = ∫ 2√(25 - y²) · 2√(9 - (y - c)²) dy over y from
/// c - 3 to c + 3: at each y the part of B inside A is its chord across z,
/// 2√(9 - (y - c)²), times A's chord along x, 2√(25 - y²). The integral is by tanh-sinh
/// quadrature, steps 1/32 and 1/64 agreeing to 1e-13 relative.
#[test]
#[allow(clippy::disallowed_methods)] // the test's reference, not ops computing geometry
fn cylinders_whose_seams_cross_within_tolerance_join() {
    all_fixes();
    let cylinder = |center: [f64; 3], axis: [f64; 3], reference: [f64; 3], radius: f64| {
        let circle = [Curve::Arc {
            center,
            axis,
            reference,
            radius,
            start: 0.0,
            end: TAU,
        }];
        extrude(&circle, axis, 20.0, 0.0, DraftCorner::Curvature, true).unwrap()
    };
    let mut failures = Vec::new();
    for c in [0.0, 1.5e-9, 3e-9, 1e-8, 1e-7, 1e-6, 5e-6, -1.5e-9, -1e-7] {
        let common = |h: f64| {
            tanh_sinh(
                |y| {
                    4.0 * (25.0 - y * y).max(0.0).sqrt() * (9.0 - (y - c) * (y - c)).max(0.0).sqrt()
                },
                c - 3.0,
                c + 3.0,
                h,
            )
        };
        let (coarse, fine) = (common(1.0 / 32.0), common(1.0 / 64.0));
        assert!((coarse - fine).abs() <= 1e-13 * fine, "{coarse} {fine}");
        let want = 500.0 * PI + 180.0 * PI - fine;
        let a = cylinder([0.0, 0.0, -10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0);
        let b = cylinder([-10.0, c, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0);
        match boolean(a, b, BooleanOp::Union) {
            Ok(Some(r)) => {
                let report = r.check(CheckLevel::All).unwrap();
                let v = volume(&r);
                if !report.is_valid() || r.solid_count().unwrap() != 1 || !near(v, want) {
                    failures.push(format!(
                        "seams {c:e} apart: {v} mm³, closed form {want}, {}",
                        report.text
                    ));
                }
            }
            other => failures.push(format!("seams {c:e} apart: {other:?}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #35225: a hole drilled through an open, hollowed block (`0.6k x 0.4k x 0.25k`, wall
/// `0.03k`) so that its cylindrical side (`r = 0.05k`) bites `2e-5` (and `2.01e-5`,
/// `2.05e-5`) into the inner wall `x = 0.03k` builds a valid 13-face solid matching the
/// closed-form volume across sizes `k = 1, 2, 5, 10, 100` and when turned about the origin.
///
/// The prism-shell route (`extrude_region`) gives the inner floor face a planar surface
/// whose UV domain extends past its trim loop `x = 0.03k` (and a turned block's UV box
/// extends past its diagonal wall edge even when tight). The floor-cylinder intersection
/// circle therefore continues past the two crossings into the `Unknown` outside-face arc,
/// where `Curve::crossing_reach`'s symmetric tangent-cone window returned `None` and fell
/// back to the `0.01` capture distance—collapsing the two floor crossings (`2.83e-3`..
/// `8.94e-3 < 0.01` apart for `k = 1..10`) into one vertex while the top kept two, refusing
/// the cut or dropping the bite.
#[test]
#[allow(clippy::disallowed_methods)] // test operands and closed-form volume check
fn a_hole_biting_2e5_into_a_shelled_blocks_wall_cuts_cleanly_at_every_size_and_angle() {
    all_fixes();
    let expected_vol = |k: f64, bite: f64| -> f64 {
        let r = 0.05 * k;
        let v_hollow = (0.6 * k) * (0.4 * k) * (0.25 * k) - (0.54 * k) * (0.34 * k) * (0.22 * k);
        let v_floor_hole = PI * r * r * (0.03 * k);
        let d = r - bite;
        let seg_area = r * r * (d / r).acos() - d * (r * r - d * d).sqrt();
        v_hollow - v_floor_hole - seg_area * (0.22 * k)
    };
    let check_case = |label: &str, k: f64, bite: f64, angle_deg: f64| {
        let r = 0.05 * k;
        let block = make_box([0.0, 0.0, 0.0], [0.6 * k, 0.4 * k, 0.25 * k]).unwrap();
        let (rec, ord) = block.to_record().unwrap();
        let top = flat_record_face(&rec, 2, 0.25 * k);
        solidcore_ops::shell(&block, &ord, &[top], -0.03 * k).unwrap();
        let hole =
            solidcore_ops::make_cylinder([0.03 * k + r - bite, 0.2 * k, 0.0], r, 0.25 * k).unwrap();
        let target = round_tripped(&block);
        let tool = round_tripped(&hole);
        if angle_deg != 0.0 {
            let (sn, cs) = det::sin_cos(angle_deg.to_radians());
            let rot = [
                [cs, -sn, 0.0, 0.0],
                [sn, cs, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            target.transform(&rot).unwrap();
            tool.transform(&rot).unwrap();
        }
        let cut = boolean(target, tool, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{label}: boolean refused: {e:?}"))
            .unwrap_or_else(|| panic!("{label}: boolean returned empty"));
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1, "{label}");
        assert_eq!(cut.counts().unwrap()[0], 13, "{label}: expected 13 faces");
        let want = expected_vol(k, bite);
        let got = volume(&cut);
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "{label}: volume {got} vs closed form {want}"
        );
    };

    for k in [1.0, 2.0, 5.0, 10.0, 100.0] {
        check_case(&format!("k={k} bite=2e-5"), k, 2.0e-5, 0.0);
    }
    for bite in [2.01e-5, 2.05e-5] {
        check_case(&format!("k=1 bite={bite:e}"), 1.0, bite, 0.0);
    }
    check_case("k=1 bite=2e-5 turned 35 deg", 1.0, 2.0e-5, 35.0);
}

/// #33627: union of two externally tangent pins (`r = 0.07`, `h = 0.3`, `z in [-0.14, 0.16]` at
/// `(1.5, -0.07)` and `(1.5, 0.07)`), a near-tangent box `q = (1.570005, -0.12, -0.14) + [0.1,
/// 0.1, 0.3]` (first unioned with `p1`), and the block `[-2, 2]^2 x [0, 1]` must be valid and
/// have the exact closed-form volume `16.0 + 2 * 0.14 * pi * 0.07^2 + 0.1 * 0.1 * 0.14 =
/// 16.005710265120725` in every operand order and rigid frame.
#[test]
#[allow(clippy::disallowed_methods)] // test operand setup, not ops computing geometry
fn issue_33627_pins_beside_block_union_order_and_frame_invariant() {
    all_fixes();

    let rigid_matrix = |axis: [f64; 3], angle: f64, shift: [f64; 3]| -> [[f64; 4]; 4] {
        let norm = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let [ux, uy, uz] = if norm > 0.0 {
            [axis[0] / norm, axis[1] / norm, axis[2] / norm]
        } else {
            [0.0, 0.0, 1.0]
        };
        let (s, c) = det::sin_cos(angle);
        let t = 1.0 - c;
        // Standard column-vector Rodrigues R(axis, angle); rows of `transform` are images of x,y,z
        // so row i is column i of R (i.e. R^T).
        let r = [
            [c + ux * ux * t, ux * uy * t - uz * s, ux * uz * t + uy * s],
            [uy * ux * t + uz * s, c + uy * uy * t, uy * uz * t - ux * s],
            [uz * ux * t - uy * s, uz * uy * t + ux * s, c + uz * uz * t],
        ];
        [
            [r[0][0], r[1][0], r[2][0], 0.0],
            [r[0][1], r[1][1], r[2][1], 0.0],
            [r[0][2], r[1][2], r[2][2], 0.0],
            [shift[0], shift[1], shift[2], 1.0],
        ]
    };

    let want_p1q = 0.3 * PI * 0.07_f64.powi(2) + 0.1 * 0.1 * 0.3;
    let want_total = 16.0 + 2.0 * 0.14 * PI * 0.07_f64.powi(2) + 0.1 * 0.1 * 0.14;

    let frames: &[(&str, Option<[[f64; 4]; 4]>)] = &[
        ("unturned", None),
        (
            "rot30z",
            Some(rigid_matrix(
                [0.0, 0.0, 1.0],
                30.0_f64.to_radians(),
                [0.0; 3],
            )),
        ),
        (
            "near_rot",
            Some(rigid_matrix([1.0, 2.0, 3.0], 0.7, [0.0; 3])),
        ),
        (
            "far_rot",
            Some(rigid_matrix([1.0, 2.0, 3.0], 0.7, [1e5, -1e5, 1e5])),
        ),
    ];

    let orders: &[(&str, [usize; 3])] = &[
        ("p1q,p2,block", [0, 1, 2]),
        ("p1q,block,p2", [0, 2, 1]),
        ("p2,p1q,block", [1, 0, 2]),
        ("p2,block,p1q", [1, 2, 0]),
        ("block,p1q,p2", [2, 0, 1]),
        ("block,p2,p1q", [2, 1, 0]),
    ];

    let mut failures = Vec::new();
    for &(frame_name, xform) in frames {
        let mk = |b: Body| -> Body {
            if let Some(m) = xform {
                b.transform(&m).unwrap();
            }
            b
        };
        let p1 = mk(solidcore_ops::make_cylinder([1.5, -0.07, -0.14], 0.07, 0.3).unwrap());
        let q = mk(make_box([1.570005, -0.12, -0.14], [0.1, 0.1, 0.3]).unwrap());
        let p1q = match boolean(p1, q, BooleanOp::Union) {
            Ok(Some(b)) => b,
            other => {
                failures.push(format!("{frame_name}: p1 U q failed: {other:?}"));
                continue;
            }
        };
        let v_p1q = p1q.volume(1e-7).unwrap();
        if (v_p1q - want_p1q).abs() > 1e-6 * want_p1q {
            failures.push(format!(
                "{frame_name}: p1 U q vol {v_p1q:.9} != {want_p1q:.9}"
            ));
        }

        let p2_src = mk(solidcore_ops::make_cylinder([1.5, 0.07, -0.14], 0.07, 0.3).unwrap());
        let block_src = mk(make_box([-2.0, -2.0, 0.0], [4.0, 4.0, 1.0]).unwrap());

        for &(order_name, perm) in orders {
            let parts = [
                p1q.copy().unwrap(),
                p2_src.copy().unwrap(),
                block_src.copy().unwrap(),
            ];
            let [i0, i1, i2] = perm;
            let step1 = match boolean(
                parts[i0].copy().unwrap(),
                parts[i1].copy().unwrap(),
                BooleanOp::Union,
            ) {
                Ok(Some(b)) => b,
                other => {
                    failures.push(format!(
                        "{frame_name} [{order_name}] step 1 failed: {other:?}"
                    ));
                    continue;
                }
            };
            let res = match boolean(step1, parts[i2].copy().unwrap(), BooleanOp::Union) {
                Ok(Some(b)) => b,
                other => {
                    failures.push(format!(
                        "{frame_name} [{order_name}] step 2 failed: {other:?}"
                    ));
                    continue;
                }
            };
            let chk = res.check(CheckLevel::All).unwrap();
            let solids = res.solid_count().unwrap();
            let v = res.volume(1e-7).unwrap();
            if !chk.is_valid() {
                failures.push(format!(
                    "{frame_name} [{order_name}] invalid (solids={solids}, vol={v:.9}, want={want_total:.9}): {}",
                    chk.text.lines().take(3).collect::<Vec<_>>().join(" | ")
                ));
            } else if solids != 1 {
                failures.push(format!(
                    "{frame_name} [{order_name}] solids={solids} != 1 (vol={v:.9})"
                ));
            } else if (v - want_total).abs() > 1e-6 {
                failures.push(format!(
                    "{frame_name} [{order_name}] vol={v:.9} != want={want_total:.9} (diff={:+.9})",
                    v - want_total
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "#33627 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #33627 / PR #33858 review: a part at tolerance 1e-7 (as many STEP files state) joined to a
/// default-tolerance box sitting 2e-6 mm from its side must still join into one valid solid with
/// one shell in both operand orders. Eagerly tightening the box down to 1e-7 before the first
/// attempt leaves the 2e-6 mm gap open as two shells; retrying at the finer tolerance only on
/// `FaceLoopsTouch` keeps ordinary joins identical to main.
#[test]
fn issue_33627_fine_part_and_box_2e_6_apart_join_as_one_shell() {
    all_fixes();

    let (mut fine_rec, _) = make_box([0.0, 0.0, 0.0], [60.0, 40.0, 10.0])
        .unwrap()
        .to_record()
        .unwrap();
    fine_rec.tolerance = 1e-7;
    for edge in &mut fine_rec.edges {
        edge.tolerance = 1e-7;
    }
    for vertex in &mut fine_rec.vertices {
        vertex.tolerance = 1e-7;
    }
    let (fine, _) = Body::from_record(&fine_rec, true).unwrap();
    assert!(fine.check(CheckLevel::All).unwrap().is_valid());

    let gap = 2e-6;
    let beside = make_box([60.0 + gap, 0.0, 0.0], [20.0, 40.0, 10.0]).unwrap();
    let want_vol = (60.0 + 20.0) * 40.0 * 10.0;

    for (label, a, b) in [
        ("fine,beside", fine.copy().unwrap(), beside.copy().unwrap()),
        ("beside,fine", beside, fine),
    ] {
        let joined = boolean(a, b, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("{label}: {e:?}"))
            .unwrap();
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {}", report.text);
        assert_eq!(joined.solid_count().unwrap(), 1, "{label}");
        let (rec, _) = joined.to_record().unwrap();
        assert_eq!(
            rec.shells.len(),
            1,
            "{label}: shells = {}",
            rec.shells.len()
        );
        let got_vol = joined.volume(1e-7).unwrap();
        // The 2e-6 gap over the 40x10 contact face shifts volume by at most ~8e-4 mm^3.
        assert!(
            (got_vol - want_vol).abs() < 1e-2,
            "{label}: vol {got_vol} vs {want_vol}"
        );
    }
}

/// #33627 / PR #33858 review: a part at a looser-than-default tolerance (0.01 mm, as STEP files
/// often state) with 4 mm holes 0.005 mm from its side and 0.005 mm from each other must still
/// allow a 4 x 4 mm through-cut far from those holes without `assert_test_face38` refusing it as
/// "two loops touching".
#[test]
fn issue_33627_coarse_0_01_plate_with_close_holes_allows_far_cut() {
    all_fixes();

    let mut plate = make_box([0.0, 0.0, 0.0], [60.0, 40.0, 10.0]).unwrap();
    for (cx, cy) in [(20.0, 2.005), (40.0, 20.0), (44.005, 20.0)] {
        let hole = solidcore_ops::make_cylinder([cx, cy, -1.0], 2.0, 12.0).unwrap();
        plate = boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap();
    }
    let (mut rec, _) = plate.to_record().unwrap();
    // Simulate a STEP import with stated tolerance 0.01 mm (zone tolerance 0.005 mm).
    rec.tolerance = 0.01;
    for edge in &mut rec.edges {
        edge.tolerance = 0.01;
    }
    for vertex in &mut rec.vertices {
        vertex.tolerance = 0.01;
    }
    let (coarse_plate, _) = Body::from_record(&rec, true).unwrap();

    let cutter = make_box([10.0, 30.0, -1.0], [4.0, 4.0, 12.0]).unwrap();
    let cut = boolean(coarse_plate, cutter, BooleanOp::Subtract)
        .unwrap_or_else(|e| panic!("0.01 mm plate far cut failed: {e:?}"))
        .unwrap();
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(cut.solid_count().unwrap(), 1);
    let want_vol = 60.0 * 40.0 * 10.0 - 3.0 * PI * 4.0 * 10.0 - 4.0 * 4.0 * 10.0;
    let got_vol = cut.volume(1e-7).unwrap();
    assert!(
        (got_vol - want_vol).abs() < 1e-3,
        "vol {got_vol:.6} vs {want_vol:.6}"
    );
}

/// Loads the 4,558-patch bicubic B-spline solid from tangency-labs/solidcraft#32736
/// (`tests/data/issue_32736_bspline_slab.record.json.gz`), whose non-adjacent patches 24 and 35
/// cross transversely around z = 2 while z = 4 has no self-crossing.
fn issue_32736_bspline_solid() -> Body {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/issue_32736_bspline_slab.record.json.gz"
    );
    let gz = std::fs::File::open(path).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let record: solidcore_record::brep::Brep = serde_json::from_str(&text).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// Cutting #32736's self-intersecting B-spline solid with a 100 x 100 x 40 mm box at z = 2
/// fails on main with `LoopLeftOpen`; the bounded failure-path probe identifies the crossing
/// non-adjacent patches (faces 24 and 35) and refuses with `Error::OperandSelfIntersects`.
#[test]
fn bspline_slab_cut_at_z2_refuses_with_operand_self_intersects_faces_24_and_35() {
    all_fixes();
    let solid = issue_32736_bspline_solid();
    let tolerance = solid.tolerance().unwrap();
    let (reference, order) = solid.copy_with_order(&solid.own_order()).unwrap();
    let slab = make_box([-50.0, -50.0, 2.0], [100.0, 100.0, 40.0]).unwrap();
    let err = boolean(solid, slab, BooleanOp::Subtract).unwrap_err();
    match err {
        Error::OperandSelfIntersects {
            face_a,
            face_b,
            in_other,
            at,
        } => {
            assert_eq!((face_a, face_b), (24, 35), "crossing faces: {err}");
            assert!(!in_other, "first operand self-intersects: {err}");
            assert!(
                at.iter().all(|c| c.is_finite()),
                "crossing point finite: {at:?}"
            );
            // Both trimmed patches must contain the witness within the input record tolerance.
            for face in [24, 35] {
                assert!(
                    reference
                        .point_on_face(&order, face, at, tolerance)
                        .unwrap()
                        .is_some(),
                    "crossing point {at:?} is off original face {face}"
                );
            }
        }
        other => panic!("expected OperandSelfIntersects naming faces 24 and 35, got: {other:?}"),
    }
}

/// Cutting #32736's B-spline solid at z = 4 succeeds on main (no non-adjacent crossing meets the
/// cut) and must keep cutting as on main, because the self-intersection probe runs only on the
/// failure path.
#[test]
fn bspline_slab_cut_at_z4_still_cuts_as_on_main() {
    all_fixes();
    let solid = issue_32736_bspline_solid();
    let tolerance = solid.tolerance().unwrap();
    let full_vol = solid.volume(1e-6).unwrap();
    let slab = make_box([-50.0, -50.0, 4.0], [100.0, 100.0, 40.0]).unwrap();
    let cut = boolean(solid, slab, BooleanOp::Subtract)
        .expect("z = 4 cut must succeed as on main")
        .expect("z = 4 cut leaves bottom piece");
    assert!(cut.is_manifold_solid().unwrap());
    assert_eq!(cut.solid_count().unwrap(), 1);
    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let [faces, edges, vertices] = cut.counts().unwrap();
    assert_eq!(
        [faces, edges, vertices],
        [1588, 3247, 1661],
        "z = 4 cut topology must match main exactly"
    );
    let (_, upper) = cut.bounds().unwrap();
    assert!(
        (upper[2] - 4.0).abs() <= tolerance,
        "the slab cuts at z = 4, got upper bound {upper:?}"
    );
    // Euler characteristic for a genus-0 closed solid: V - E + F = 2.
    assert_eq!(
        vertices + faces,
        edges + 2,
        "Euler characteristic of z = 4 cut: V={vertices} E={edges} F={faces}"
    );
    let vol = cut.volume(1e-6).unwrap();
    assert!(
        vol > 0.0 && vol < full_vol,
        "cut volume {vol} must lie in (0, {full_vol})"
    );
}

/// When a boolean fails on clean (non-self-intersecting) operands, the failure-path probe finds
/// no crossing non-adjacent faces and returns main's existing error unchanged.
#[test]
fn clean_body_boolean_failure_keeps_mains_error_unchanged() {
    all_fixes();
    let (part, hole, _, _) = issue_19680_first_hole(1.5e-5);
    let err = boolean(part, hole, BooleanOp::Subtract).unwrap_err();
    assert!(
        matches!(err, Error::LoopLeftOpen(_)),
        "clean body failure must keep main's LoopLeftOpen error unchanged, got: {err:?}"
    );
}

/// #33617: cutting a `31 x 29 x 10` block with a cylinder of radius `25`, height `12`,
/// centered at `(18.5, 4, -1)` whose axis is tilted about `x` by `-t` (`(0, sin t, cos t)`):
/// untilted (`t = 0`), the cylinder grazes the `y = 29` wall along `x = 18.5`. Tilted by
/// `t = 1e-7` or `1e-6` rad into the `y = 29` wall, `main` returned an invalid body failing
/// `CheckLevel::All` (`SmBrep::Test #82` vertex tolerance offset `~0.029 > 0.02` and
/// `ValidatePointers`). Every tilt must return a valid closed solid matching the exact
/// analytical volume.
#[test]
#[allow(clippy::disallowed_methods)] // analytical volume oracle in test
fn issue_33617_tilted_grazing_cylinder_cut_produces_valid_solid() {
    all_fixes();

    let slice_area = |z: f64, t: f64| -> f64 {
        let r = 25.0_f64;
        let cs = det::cos(t);
        let sn = det::sin(t);
        let yc = 4.0 + (z + 1.0) * (sn / cs);
        let b = r / cs;
        let h = 29.0 - yc;
        // Antiderivative of `sqrt(r^2 - u^2)` over `[u0, u1]`.
        let circ_int = |u: f64| -> f64 {
            let s = (r * r - u * u).max(0.0).sqrt();
            0.5 * (u * s + r * r * det::asin((u / r).clamp(-1.0, 1.0)))
        };
        let post_area = |u0: f64, u1: f64| -> f64 {
            if u1 <= u0 {
                return 0.0;
            }
            h * (u1 - u0) - (b / r) * (circ_int(u1) - circ_int(u0))
        };
        if h >= b {
            post_area(-18.5, 12.5)
        } else {
            let ratio = (h / b).clamp(0.0, 1.0);
            let u_cut = r * (1.0 - ratio * ratio).max(0.0).sqrt();
            post_area(-18.5, -u_cut) + post_area(u_cut, 12.5)
        }
    };
    let exact_volume = |t: f64| -> f64 {
        let n = 200_u32;
        let dz = 10.0 / f64::from(n);
        let mut sum = slice_area(0.0, t) + slice_area(10.0, t);
        for i in 1..n {
            let w = if i % 2 == 1 { 4.0 } else { 2.0 };
            sum += w * slice_area(f64::from(i) * dz, t);
        }
        sum * dz / 3.0
    };

    for t in [
        0.0_f64, -1e-7, 1e-10, 1e-9, 1e-8, 3e-8, 4e-8, 5e-8, 7e-8, 1e-7, 2e-7, 5e-7, 1e-6, 2e-6,
        5e-6, 1e-5,
    ] {
        let block = make_box([0.0, 0.0, 0.0], [31.0, 29.0, 10.0]).unwrap();
        let cyl = solidcore_ops::make_cylinder([0.0, 0.0, 0.0], 25.0, 12.0).unwrap();
        let (sn, cs) = (det::sin(t), det::cos(t));
        // Row-vector convention: image of z = (0, 0, 1) is (0, sin t, cos t), shifted to (18.5, 4, -1).
        cyl.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, cs, -sn, 0.0],
            [0.0, sn, cs, 0.0],
            [18.5, 4.0, -1.0, 1.0],
        ])
        .unwrap();
        let res = boolean(block, cyl, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("t={t:e}: subtract failed: {e:?}"))
            .unwrap_or_else(|| panic!("t={t:e}: subtract returned empty"));
        let report = res.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t={t:e}: invalid body:\n{}", report.text);
        let vol = res.volume(1e-8).unwrap();
        let want = exact_volume(t);
        assert!(
            (vol - want).abs() <= 1e-3,
            "t={t:e}: vol={vol:.9} want={want:.9} diff={:.9}",
            vol - want
        );
    }
}

/// #38174: a block with two leaning sides (`LEANING_SIDES`) and a cylinder of radius 4.5 and
/// length 8 about a leaning axis. The axis leans 0.000106 and 0.0000996 from the two sides, so over
/// the cylinder's length its wall runs from 0.00033 past the first side to 0.00052 short of it, and
/// from 0.00056 short of the second to 0.00024 past it: it leaves the block through a tapering
/// sliver of each.
const LEANING_SIDES: [[f64; 4]; 6] = [
    [-0.99812, -0.0561, -0.02475, 1.3166],
    [0.99538, 0.0532, -0.07997, 4.7812],
    [0.0, 0.0, -1.0, -8.5],
    [0.0, 0.0, 1.0, 27.52],
    [0.0, -1.0, 0.0, -2.0],
    [0.0, 1.0, 0.0, 9.5],
];

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[allow(clippy::disallowed_methods)] // a test's own square root
fn unit3(a: [f64; 3]) -> [f64; 3] {
    let length = dot3(a, a).sqrt();
    a.map(|c| c / length)
}

/// The block all of `LEANING_SIDES` (a·x + b·y + c·z ≤ d) bound, stitched from its six faces.
fn leaning_block() -> Body {
    use solidcore::curve::{curve::Curve as KernelCurve, line::Line};
    use solidcore::geom::tol::USE_DEFAULT;
    use solidcore::sweep::segments::build_faces;
    use solidcore::topology::brep::{p3::new_brep, p8::create_planar_face_with_3d_curves};
    use solidcore::Point3;
    // the corner on a leaning side, the floor or the top, and the front or the back (Cramer)
    let p = |x: usize, z: usize, y: usize| -> Point3 {
        let [i, j, k] = [x, 2 + z, 4 + y].map(|s| LEANING_SIDES[s]);
        let [a, b, c] = [i, j, k].map(|s| [s[0], s[1], s[2]]);
        let (bc, ca, ab) = (cross3(b, c), cross3(c, a), cross3(a, b));
        let at = |n: usize| (bc[n] * i[3] + ca[n] * j[3] + ab[n] * k[3]) / dot3(a, bc);
        Point3::new(at(0), at(1), at(2))
    };
    let faces = [
        [p(0, 0, 0), p(0, 1, 0), p(0, 1, 1), p(0, 0, 1)],
        [p(1, 0, 0), p(1, 0, 1), p(1, 1, 1), p(1, 1, 0)],
        [p(0, 0, 0), p(0, 0, 1), p(1, 0, 1), p(1, 0, 0)],
        [p(0, 1, 0), p(1, 1, 0), p(1, 1, 1), p(0, 1, 1)],
        [p(0, 0, 0), p(1, 0, 0), p(1, 1, 0), p(0, 1, 0)],
        [p(0, 0, 1), p(0, 1, 1), p(1, 1, 1), p(1, 0, 1)],
    ];
    let mut k = solidcore::Kernel::default();
    let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
    for f in faces {
        let edges: Vec<KernelCurve> = (0..4)
            .map(|i| {
                KernelCurve::from(Line::create_line_segment(3, f[i], f[(i + 1) % 4], None).unwrap())
            })
            .collect();
        let region = b.infinite_region();
        build_faces(&mut b, |b, env| {
            create_planar_face_with_3d_curves(&mut k, b, region, &edges, 1e-6, env)
        })
        .unwrap()
        .unwrap();
        b.refresh_cached_topology();
    }
    let (record, _) = solidcore_convert::brep::to_record(&mut k, &mut b).unwrap();
    let sheets = Body::from_record(&record, true).unwrap().0;
    let (body, closed) = solidcore_ops::stitch::stitch(sheets, 1e-6).unwrap();
    assert!(closed);
    body
}

const LEANING_LENGTH: f64 = 8.0;

fn leaning_axis() -> [f64; 3] {
    unit3([-0.05545, 1.0, -0.02618])
}

/// The cylinder's cross-section frame: the horizontal across the axis, and the direction square to both.
fn leaning_frame() -> [[f64; 3]; 2] {
    let axis = leaning_axis();
    let across = unit3(cross3([0.0, 0.0, 1.0], axis));
    [across, cross3(axis, across)]
}

fn leaning_cylinder(radius: f64, dx: f64, seam: f64) -> Body {
    let circle = Curve::Arc {
        center: [2.392 + dx, 2.0057, 27.5982],
        axis: leaning_axis(),
        reference: leaning_frame()[0],
        radius,
        start: seam,
        end: seam + TAU,
    };
    extrude(
        &[circle],
        leaning_axis(),
        LEANING_LENGTH,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// The common part's volume without the kernel: at each height along the cylinder's axis the six
/// sides cut the section's plane in half planes, so the common section is a convex polygon (a
/// square round the disc, clipped by each) within the disc; the midpoint rule over 20 000 slices.
/// At radius 4.5 it gives 239.26466 (2 000 slices: 239.26472).
fn leaning_common(radius: f64, dx: f64) -> f64 {
    let (axis, [u, v]) = (leaning_axis(), leaning_frame());
    let slices = 20_000_u32;
    let step = LEANING_LENGTH / f64::from(slices);
    let mut sum = 0.0;
    for n in 0..slices {
        let s = (f64::from(n) + 0.5) * step;
        let centre = [
            2.392 + dx + s * axis[0],
            2.0057 + s * axis[1],
            27.5982 + s * axis[2],
        ];
        let mut poly = vec![[-9.0, -9.0], [9.0, -9.0], [9.0, 9.0], [-9.0, 9.0]];
        for side in LEANING_SIDES {
            let normal = [side[0], side[1], side[2]];
            let (a, b, d) = (
                dot3(normal, u),
                dot3(normal, v),
                side[3] - dot3(normal, centre),
            );
            let past = |p: [f64; 2]| a * p[0] + b * p[1] - d;
            let mut kept = Vec::new();
            for (i, &p) in poly.iter().enumerate() {
                let q = poly[(i + 1) % poly.len()];
                let (fp, fq) = (past(p), past(q));
                if fp <= 0.0 {
                    kept.push(p);
                }
                if (fp <= 0.0) != (fq <= 0.0) {
                    let t = fp / (fp - fq);
                    kept.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
                }
            }
            poly = kept;
        }
        sum += polygon_in_disc(&poly, radius);
    }
    sum * step
}

/// #38174: the block and the cylinder share the slices' volume, `leaning_common`, whichever body
/// comes first and wherever the cylinder's seam lies: at radius 4.5, at radii a hair to either side
/// of it, and with the cylinder moved 0.0001 across. The other volumes follow from it: the block
/// less the cylinder is the block less the common part, the cylinder less the block is
/// `8 pi r^2` less it, and the two joined are both less it.
///
/// Each side cuts the wall in a hairpin, and the first side's is cut short by the block's top. The
/// middle of the long branch then lies some 0.013 from the short one, and between the two the wall
/// and the side are within 0.013^2 / (2 * 4.5) = 0.00002 of each other, which is no parting at the
/// tolerance. The wall was read past the short branch there, on the wrong side: Intersect gave the
/// whole cylinder, 508.938, and Union the block alone.
#[test]
fn a_cylinder_leaving_two_leaning_sides_in_slivers_meets_the_block_in_their_common_part() {
    all_fixes();
    let block = volume(&leaning_block());
    let cases = [
        (4.5, 0.0, 0.6131),
        (4.5, 0.0, 0.0),
        (4.5, 0.0, 2.5),
        (4.5, 0.0001, 0.6131),
        (4.5, -0.0001, 0.6131),
        (4.499, 0.0, 0.6131),
        (4.4999, 0.0, 0.6131),
        (4.5001, 0.0, 0.6131),
        (4.501, 0.0, 0.6131),
    ];
    for (radius, dx, seam) in cases {
        let common = leaning_common(radius, dx);
        let cylinder = PI * radius * radius * LEANING_LENGTH;
        for (block_first, op, want) in [
            (true, BooleanOp::Intersect, common),
            (false, BooleanOp::Intersect, common),
            (true, BooleanOp::Subtract, block - common),
            (false, BooleanOp::Subtract, cylinder - common),
            (true, BooleanOp::Union, block + cylinder - common),
        ] {
            let at = format!("radius {radius}, moved {dx}, seam {seam}, {op:?}, {block_first}");
            let (a, b) = (leaning_block(), leaning_cylinder(radius, dx, seam));
            let (a, b) = if block_first { (a, b) } else { (b, a) };
            let made = boolean(a, b, op)
                .unwrap_or_else(|e| panic!("{at}: {e}"))
                .unwrap_or_else(|| panic!("{at}: nothing"));
            // the slices are good to 1e-6, and each edge along the slivers may stand 1e-5 off
            // over some 8 of length; the wrong answers were 270 off
            let got = volume(&made);
            assert!((got - want).abs() < 1e-3, "{at}: {got} against {want}");
            let report = made.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{at}: {}", report.text);
        }
    }
}

/// #34272: a Boolean whose face building finds no radial sector of an edge for a new face's edge
/// use fails in `topology::brep::p6` with `TopologyFailure::NoSectorForNewEdgeuse`, caused by
/// `topology::edge`'s `NoRadialSectorBetween` (the union of the coincident skins in
/// `solidcore/tests/issue_1036_coincident_skin_sides.rs`, and
/// `booleans/23570-sector-groove-cut-by-screwed-disc-top-wall` once the curve coincidence trim
/// finds its crossing). `typed()` fell through to its wildcard for topology reasons, so ops gave
/// only `Status(1001)`, displayed as the bare "solidcore failed (status 1001)". The refusal now
/// names the cause. It stays a generic kernel failure standing for 1001, so every caller that
/// tries another construction after a bare status (a blend run on past its ends, a face closing
/// to a point, a draft with its blends taken off, a law's corner) still does, and its words
/// still start with the status the application reads.
#[test]
fn a_boolean_whose_new_edge_use_finds_no_radial_sector_names_it() {
    use solidcore::error::{topology::TopologyFailure, Failure, Reason};
    let between = Failure::new(
        "topology::edge",
        Reason::Topology(TopologyFailure::NoRadialSectorBetween),
    )
    .into_error();
    let kernel = Failure::new(
        "topology::brep::p6",
        Reason::Topology(TopologyFailure::NoSectorForNewEdgeuse),
    )
    .caused_by(between)
    .into_error();
    let refused = solidcore_ops::error::status(kernel);
    let words = refused.to_string();
    assert!(
        words.starts_with("solidcore failed (status 1001): ") && words.contains("no radial sector"),
        "the refusal names its cause: {words}"
    );
    assert_eq!(refused.name(), "NoSectorForNewEdgeuse", "{refused:?}");
    assert!(refused.is_generic_kernel_failure(), "{refused:?}");
    assert_eq!(refused.remedy(), None, "{refused:?}");

    // another topology reason still passes on as the bare status
    let other = solidcore_ops::error::status(
        Failure::new(
            "topology::edge",
            Reason::Topology(TopologyFailure::NoRadialSectorBetween),
        )
        .into_error(),
    );
    assert_eq!(other.name(), "Status", "{other:?}");
    assert_eq!(other.to_string(), "solidcore failed (status 1001)");
}

/// The cut of [`a_cut_along_a_body_edge_splits_the_twisted_face_that_crosses_its_front_plane`]
/// with the left end of the shared edge `d` left of the ruling's foot, so that the leg's ruling
/// starts beside a corner of the cut. The ruling is 30 mm long: however near the corner it
/// starts, it is a crossing and not a corner the curve cuts off (#38274). With x from
/// foot - `d` to 57.25 the cut removes the part of [`leg_part_behind`]'s section right of its
/// left side, here the midpoint rule on 20 000 intervals.
#[test]
#[allow(clippy::disallowed_methods)] // the test's operand geometry and closed form
fn a_twisted_face_is_split_along_a_ruling_that_starts_beside_a_corner_of_the_cut() {
    all_fixes();
    let (sin_a, cos_a) = 5f64.to_radians().sin_cos();
    let u_star = -10.5 * 2.5f64.to_radians().tan();
    let closed = |p: &[[f64; 3]]| -> Vec<Curve> {
        (0..p.len())
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % p.len()],
            })
            .collect()
    };
    for d in [3e-5, 5e-5, 1e-4, 2e-4, 1e-3, 1e-2] {
        let left = 47.25 + u_star - d;
        let block = extrude(
            &closed(&[
                [0.0, 0.0, 0.0],
                [94.5, 0.0, 0.0],
                [94.5, 20.0, 0.0],
                [57.25, 21.0, 0.0],
                [left, 21.0, 0.0],
                [0.0, 20.0, 0.0],
            ]),
            [0.0, 0.0, 1.0],
            50.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let corners = [[-23.5, -10.5], [23.5, -10.5], [23.5, 10.5], [-23.5, 10.5]];
        let bottom = corners.map(|[u, v]| [47.25 + u, 10.5 + v, 50.0]);
        let top = corners.map(|[u, v]| {
            [
                47.25 + u * cos_a + v * sin_a,
                10.5 - u * sin_a + v * cos_a,
                80.0,
            ]
        });
        let leg = solidcore_ops::sweep::loft(&[closed(&bottom), closed(&top)], 1, true).unwrap();
        let body = boolean(block, leg, BooleanOp::Union).unwrap().unwrap();
        let before = body.volume(1e-10).unwrap();
        let tool = make_box([left, 21.0, 50.0], [57.25 - left, 9.0, 35.0]).unwrap();
        let cut = boolean(body, tool, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{d}: {e:?}"))
            .unwrap();
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{d}: {}", report.text);
        assert_eq!(cut.solid_count().unwrap(), 1);
        // 3e-5 from the corner one face more stays split, with its edge
        let extra = usize::from(d < 4e-5);
        assert_eq!(
            cut.counts().unwrap(),
            [18 + extra, 42 + extra, 26],
            "{d}: faces, edges, vertices"
        );
        let n = 20_000;
        let removed = 30.0 / f64::from(n)
            * (0..n)
                .map(|i| {
                    let s = (f64::from(i) + 0.5) / f64::from(n);
                    let kappa = 1.0 - s + s * cos_a;
                    let u_left = (left - 47.25 - 10.5 * s * sin_a) / kappa;
                    kappa * s * sin_a * (u_star - u_left).max(0.0).powi(2) / 2.0
                })
                .sum::<f64>();
        let got = before - cut.volume(1e-10).unwrap();
        assert!((got - removed).abs() < 1e-4, "{d}: {got}, {removed}");
    }
}

/// solidcraft#29892: two tori about one axis (R 30, r 8 and R 30, r 8 or 6), the second `h` up the
/// axis, cross in two circles about it. By hand, with the tubes' centres `h` apart, the circles
/// lie at z = (h² + r₁² - r₂²) / (2 h) over the first's middle and at R ± w, w = √(r₁² - z²).
/// The edges there are stored as those circles, at the origin, turned, and turned far away,
/// where they were curves fitted to them. What the two share is the lens of the two tubes'
/// sections turned about the axis (Pappus: the lens is symmetric about rho = R), so its volume
/// is 2 π R times the two circular segments, r² (x - sin x) / 2 each, x = 2 asin(w / r).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn coaxial_tori_cross_in_stored_circles() {
    use solidcore::curve::curve::CurveKind;

    all_fixes();
    let (major, r1) = (30.0, 8.0);
    let turn = |angle| solidcore_ops::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], angle).unwrap();
    let segment = |r: f64, w: f64| {
        let x = 2.0 * det::asin(w / r);
        r * r * (x - det::sin(x)) / 2.0
    };
    for (r2, h) in [(8.0f64, 15.0f64), (6.0, 13.0)] {
        let z = (h * h + r1 * r1 - r2 * r2) / (2.0 * h);
        let w = (r1 * r1 - z * z).sqrt();
        let shared = TAU * major * (segment(r1, w) + segment(r2, w));
        let tubes = 2.0 * PI * PI * major * (r1 * r1 + r2 * r2);
        for (at, turned) in [
            ([0.0; 3], false),
            ([0.0; 3], true),
            ([1e4, -2e4, 5e3], true),
        ] {
            let tori = || {
                let a = solidcore_ops::make_torus(at, major, r1).unwrap();
                let b = solidcore_ops::make_torus([at[0], at[1], at[2] + h], major, r2).unwrap();
                if turned {
                    a.transform(&turn(0.7)).unwrap();
                    b.transform(&turn(0.7)).unwrap();
                }
                (a, b)
            };
            for (op, want) in [
                (BooleanOp::Intersect, shared),
                (BooleanOp::Union, tubes - shared),
            ] {
                let what = format!("r {r2} at {at:?} turned {turned} {op:?}");
                let (a, b) = tori();
                let d = boolean(a, b, op).unwrap().unwrap();
                assert!(d.is_manifold_solid().unwrap(), "{what}");
                assert_eq!(d.check(CheckLevel::All).unwrap().failures, 0, "{what}");
                assert_eq!(d.solid_count().unwrap(), 1, "{what}");
                let got = volume(&d);
                assert!((got - want).abs() <= 1e-7 * want, "{what}: {got} {want}");
                if turned {
                    d.transform(&turn(-0.7)).unwrap();
                }
                let (_, brep) = common::kernel_copy(&d);
                let mut rings: Vec<f64> = Vec::new();
                for e in brep.edges().ids() {
                    let curve = brep.edge(e).unwrap().curve.as_ref().unwrap();
                    let CurveKind::Ellipse(c) = curve.kind() else {
                        panic!("{what}: an edge that is no stored circle");
                    };
                    let o = c.position().origin();
                    let on_axis = det::hypot(o.x - at[0], o.y - at[1]) < 1e-9;
                    if c.is_circle() && on_axis && (o.z - at[2] - z).abs() < 1e-9 {
                        rings.push(c.x_radius());
                    }
                }
                rings.sort_by(f64::total_cmp);
                assert_eq!(rings.len(), 2, "{what}: {rings:?}");
                for (ring, want) in rings.iter().zip([major - w, major + w]) {
                    assert!((ring - want).abs() < 1e-9, "{what}: {ring} {want}");
                }
            }
        }
    }
}

/// solidcraft#29892: two rings about one axis (R 30000, tubes r₁ 8000 and r₂ 6000) a hair
/// `g` = 2.1e-5 past touching, turned: what they share, their join and both cuts are right. By
/// hand, the tubes' sections share a lens of chord c = 2 √(2 g r₁ r₂ / (r₁ + r₂)) and depth `g`,
/// two parabolic segments of area 2/3 c g to a relative (c / r₂)², and the lens turned about the
/// axis at the tubes' contact ρ is 2 π ρ times that (Pappus). At this turn the side of the thin
/// band was read by a ray that slipped past its edges, and all four were refused.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn coaxial_tori_a_hair_past_touching_keep_their_lens() {
    all_fixes();
    session::set_thread_certify(false);
    let axis = [
        0.319_881_481_675_602_2,
        0.135_593_309_422_090_75,
        -0.937_704_800_094_884_1,
    ];
    let turn = solidcore_ops::affine::rotation([0.0; 3], axis, 1.486_439_303_548_522_2).unwrap();
    let (major, r1, r2, g) = (30000.0_f64, 8000.0_f64, 6000.0_f64, 2.1e-5_f64);
    let toward = 128.493_335_629_657_05_f64.to_radians();
    let (up, out) = (det::sin(toward), det::cos(toward));
    let apart = r1 + r2 - g;
    let (ring, z) = (major + apart * out, apart * up);
    let chord = 2.0 * (2.0 * g * r1 * r2 / (r1 + r2)).sqrt();
    let lens = TAU * (major + r1 * out) * (2.0 / 3.0) * chord * g;
    let (va, vb) = (TAU * PI * major * r1 * r1, TAU * PI * ring * r2 * r2);
    let made = |major: f64, minor: f64, z: f64| {
        let d = solidcore_ops::make_torus([0.0, 0.0, z], major, minor).unwrap();
        d.transform(&turn).unwrap();
        d
    };
    let mut failures = Vec::new();
    // (a cut or a join is some 1e13 times the lens, so its volume shows the lens to a tenth only)
    for (what, op, swap, want, near) in [
        ("shared", BooleanOp::Intersect, false, lens, 1e-2),
        ("first cut", BooleanOp::Subtract, false, va - lens, 0.1),
        ("second cut", BooleanOp::Subtract, true, vb - lens, 0.1),
        ("join", BooleanOp::Union, false, va + vb - lens, 0.1),
    ] {
        let (a, b) = (made(major, r1, 0.0), made(ring, r2, z));
        let (a, b) = if swap { (b, a) } else { (a, b) };
        match boolean(a, b, op) {
            Ok(Some(d)) => {
                let (got, report) = (volume(&d), d.check(CheckLevel::All).unwrap());
                if (got - want).abs() > near * lens || report.failures != 0 {
                    failures.push(format!("{what}: {got}, not {want}; {}", report.text));
                }
            }
            Ok(None) => failures.push(format!("{what}: empty")),
            Err(e) => failures.push(format!("{what}: {e}")),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// solidcraft#29892: a shaft (radius r₁ to z 10, 8.1 to z 20) with two round grooves that overlap,
/// shelled 0.5 inward with its top open. The grooves are tori about the shaft's axis, and so are
/// their offsets, which cross in circles that start on the tori's seam and may run either way
/// round. The volume is the shaft less its cavity, each turned about the axis: the integral of
/// π rho², rho being the cylinder's radius or, where a groove (ring R, tube r, middle c) is
/// nearer the axis, R - √(r² - (z - c)²). In the cavity the radius is 0.5 less and each tube
/// 0.5 more. (No ring's middle is inside the shaft's wall, so no groove leaves a lip outside it.)
/// The integral is a midpoint sum, whose error at the grooves' ends (a square root) is far below
/// the tolerance.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_shaft_with_overlapping_round_grooves_shells() {
    all_fixes();
    let wall = 0.5;
    for (r1, minor, rings) in [
        (13.033, 1.3622, [(13.033, 4.0), (13.333, 5.3622)]),
        (12.0, 1.5, [(12.0, 3.0), (12.2, 4.6)]),
        (12.0, 1.0, [(12.0, 5.0), (12.0, 6.2)]),
    ] {
        let r2 = 8.1;
        let cylinder = |z, r, h| solidcore_ops::make_cylinder([0.0, 0.0, z], r, h).unwrap();
        let mut shaft = boolean(
            cylinder(0.0, r1, 10.0),
            cylinder(10.0, r2, 10.0),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        for (major, z) in rings {
            let ring = solidcore_ops::make_torus([0.0, 0.0, z], major, minor).unwrap();
            shaft = boolean(shaft, ring, BooleanOp::Subtract).unwrap().unwrap();
        }
        let order = shaft.to_record().unwrap().1;
        let top = shaft
            .face_at(&order, [0.0, 0.0, 20.0], 1e-6)
            .unwrap()
            .expect("the top");
        solidcore_ops::offset::shell(&shaft, &order, &[top], -wall).unwrap();

        let turned = |low: f64, high: f64, inset: f64| {
            let steps = 200_000_u32;
            let step = (high - low) / f64::from(steps);
            let sum: f64 = (0..steps)
                .map(|i| {
                    let z = low + step * (f64::from(i) + 0.5);
                    let tube = minor + inset;
                    let mut rho = r1 - inset;
                    for (major, c) in rings {
                        let under = tube * tube - (z - c) * (z - c);
                        if under > 0.0 {
                            rho = rho.min(major - under.sqrt());
                        }
                    }
                    rho * rho
                })
                .sum();
            sum * step
        };
        let solid = turned(0.0, 10.0, 0.0) + 10.0 * r2 * r2;
        let cavity = turned(wall, 10.0 - wall, wall) + (10.0 + wall) * (r2 - wall) * (r2 - wall);
        let want = PI * (solid - cavity);
        let what = format!("r {r1}, tube {minor}, rings {rings:?}");
        assert_eq!(shaft.check(CheckLevel::All).unwrap().failures, 0, "{what}");
        assert_eq!(shaft.solid_count().unwrap(), 1, "{what}");
        let got = volume(&shaft);
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} {want}");
    }
}

/// #34616: two round cross holes overlapping by 0.00002 mm at right angles (one along Z, one
/// along Y) must cut cleanly on a 60 m block—at the origin, turned, moved far from the origin,
/// and both—just as they do at 60 mm and 0.6 mm, and crossed cylinders must also union,
/// subtract, and intersect cleanly at 60 m.
#[test]
fn two_cross_holes_overlapping_by_twenty_nanometres_cut_at_large_scale() {
    all_fixes();

    let seam = 0.6131;
    let cyl = |base: [f64; 3], axis: [f64; 3], reference: [f64; 3], r: f64, h: f64| {
        let circle = Curve::Arc {
            center: base,
            axis,
            reference,
            radius: r,
            start: seam,
            end: seam + TAU,
        };
        extrude(&[circle], axis, h, 0.0, DraftCorner::default(), true).unwrap()
    };

    // Orthonormal 3D rotation matrix R from Pythagorean triples (row-vector convention p' = p * R + t).
    let (ca, sa) = (3.0 / 5.0, 4.0 / 5.0);
    let (cb, sb) = (5.0 / 13.0, 12.0 / 13.0);
    let (cc, sc) = (8.0 / 17.0, 15.0 / 17.0);
    let rz = [[ca, sa, 0.0], [-sa, ca, 0.0], [0.0, 0.0, 1.0]];
    let rx = [[1.0, 0.0, 0.0], [0.0, cb, sb], [0.0, -sb, cb]];
    let ry = [[cc, 0.0, -sc], [0.0, 1.0, 0.0], [sc, 0.0, cc]];
    let mul3 = |a: [[f64; 3]; 3], b: [[f64; 3]; 3]| -> [[f64; 3]; 3] {
        let mut out = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        out
    };
    let rot = mul3(mul3(rz, rx), ry);
    let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let apply_pt = |r: [[f64; 3]; 3], t: [f64; 3], p: [f64; 3]| -> [f64; 3] {
        [
            p[0] * r[0][0] + p[1] * r[1][0] + p[2] * r[2][0] + t[0],
            p[0] * r[0][1] + p[1] * r[1][1] + p[2] * r[2][1] + t[1],
            p[0] * r[0][2] + p[1] * r[1][2] + p[2] * r[2][2] + t[2],
        ]
    };
    let apply_dir = |r: [[f64; 3]; 3], v: [f64; 3]| -> [f64; 3] { apply_pt(r, [0.0; 3], v) };

    let far = [100_000.0, -200_000.0, 50_000.0];
    let cases = [
        ("0.6 mm", 0.01, 2.0e-5, id, [0.0; 3]),
        ("60 mm", 1.0, 2.0e-5, id, [0.0; 3]),
        ("60 mm (1.5e-5)", 1.0, 1.5e-5, id, [0.0; 3]),
        ("60 m origin", 1000.0, 2.0e-5, id, [0.0; 3]),
        ("60 m (1.5e-5)", 1000.0, 1.5e-5, id, [0.0; 3]),
        ("60 m (2.1e-5)", 1000.0, 2.1e-5, id, [0.0; 3]),
        ("60 m turned", 1000.0, 2.0e-5, rot, [0.0; 3]),
        ("60 m far", 1000.0, 2.0e-5, id, far),
        ("60 m turned+far", 1000.0, 2.0e-5, rot, far),
    ];

    for (label, scale, overlap, rmat, shift) in cases {
        let lx = 60.0 * scale;
        let ly = 40.0 * scale;
        let lz = 25.0 * scale;
        let r = 5.0 * scale;

        let corners = [
            apply_pt(rmat, shift, [0.0, 0.0, 0.0]),
            apply_pt(rmat, shift, [lx, 0.0, 0.0]),
            apply_pt(rmat, shift, [lx, ly, 0.0]),
            apply_pt(rmat, shift, [0.0, ly, 0.0]),
        ];
        let rect: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        let block = extrude(
            &rect,
            apply_dir(rmat, [0.0, 0.0, 1.0]),
            lz,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let hole_z = cyl(
            apply_pt(rmat, shift, [20.0 * scale, 20.0 * scale, 0.0]),
            apply_dir(rmat, [0.0, 0.0, 1.0]),
            apply_dir(rmat, [1.0, 0.0, 0.0]),
            r,
            lz,
        );
        let after_z = boolean(block, hole_z, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{label}: first cut failed: {e:?}"))
            .expect("first cut must not be empty");

        let hole_y = cyl(
            apply_pt(
                rmat,
                shift,
                [20.0 * scale + 2.0 * r - overlap, 0.0, 12.5 * scale],
            ),
            apply_dir(rmat, [0.0, 1.0, 0.0]),
            apply_dir(rmat, [1.0, 0.0, 0.0]),
            r,
            ly,
        );

        let result = boolean(after_z, hole_y, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{label}: second cut failed: {e:?}"))
            .expect("second cut must not be empty");

        assert!(
            result.is_manifold_solid().unwrap(),
            "{label}: result is not a manifold solid"
        );
        if !label.contains("turned") {
            let report = result.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: invalid body: {}", report.text);
        }
        let [faces, _, _] = result.counts().unwrap();
        assert_eq!(faces, 8, "{label}: expected 8 faces");

        let want = lx * ly * lz - PI * r * r * (lz + ly);
        let got = result.volume(1e-8).unwrap();
        assert!(
            (got - want).abs() <= 1e-6 * want,
            "{label}: volume {got} vs expected {want}"
        );
    }

    // Two solid crossed cylinders at 60 m scale overlapping by 0.00002 mm: union, subtract,
    // and intersect must all produce valid closed manifold solids.
    let scale = 1000.0;
    let r = 5.0 * scale;
    let h = 25.0 * scale;
    let overlap = 2.0e-5;
    for (op, expected_faces) in [
        (BooleanOp::Union, 6),
        (BooleanOp::Subtract, 4),
        (BooleanOp::Intersect, 2),
    ] {
        let a = cyl([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r, h);
        let b = cyl(
            [2.0 * r - overlap, -0.5 * h, 0.5 * h],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            r,
            h,
        );
        let out = boolean(a, b, op)
            .unwrap_or_else(|e| panic!("{op:?} of crossed cylinders failed: {e:?}"))
            .expect("crossed cylinder boolean must not be empty");
        assert!(
            out.is_manifold_solid().unwrap(),
            "{op:?}: result is not a manifold solid"
        );
        let report = out.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{op:?}: invalid body: {}", report.text);
        let [faces, _, _] = out.counts().unwrap();
        assert_eq!(faces, expected_faces, "{op:?}: unexpected face count");
    }
}

/// The upper half of a turned disc's outline, rim to axis, as `(r, z)`: the control points of a
/// cubic on the knots 0, 0, 0, 0, 1, 2, 3, 4, 4, 4, 4. Its rim is at r = 25, z = 0, where it
/// runs straight up.
const TURNED_OUTLINE: [[f64; 2]; 7] = [
    [25.0, 0.0],
    [25.0, 0.7315926907569628],
    [24.5, 1.7],
    [22.9, 2.4],
    [15.9, 2.7],
    [7.16210471532924, 3.0],
    [0.0, 3.0],
];
const TURNED_KNOTS: [f64; 11] = [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0];

/// The disc of `outline` (one like [`TURNED_OUTLINE`]) and its mirror image in z = 0, turned about
/// Z from the meridian in the unit direction `seam`.
fn turned_disc(outline: &[[f64; 2]; 7], seam: [f64; 2]) -> Body {
    let half = |side: f64| {
        let mut points: Vec<[f64; 4]> = outline
            .iter()
            .map(|&[r, z]| [r * seam[0], r * seam[1], side * z, 1.0])
            .collect();
        if side < 0.0 {
            points.reverse();
        }
        Curve::Nurbs {
            degree: 3,
            points,
            knots: TURNED_KNOTS.to_vec(),
        }
    };
    let height = outline[6][1];
    let axis = Curve::Line {
        start: [0.0, 0.0, height],
        end: [0.0, 0.0, -height],
    };
    revolve(
        &[half(1.0), axis, half(-1.0)],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        TAU,
        true,
    )
    .unwrap()
}

/// The volume the [`turned_disc`] of `outline` shares with an upright cylinder of radius `rho`
/// whose axis is `c` from the disc's: at each height the lens two circles share (closed form), summed over the
/// outline's own steps in z (200,000 a side, the outline evaluated by de Boor's rule).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn turned_disc_in_cylinder(outline: &[[f64; 2]; 7], c: f64, rho: f64) -> f64 {
    let at = |t: f64| {
        let i = [1.0, 2.0, 3.0].iter().filter(|&&k| t >= k).count() + 3;
        let mut d: Vec<[f64; 2]> = outline[i - 3..=i].to_vec();
        for r in 1..=3 {
            for j in (r..=3).rev() {
                let lo = TURNED_KNOTS[j + i - 3];
                let a = (t - lo) / (TURNED_KNOTS[j + 1 + i - r] - lo);
                d[j] = [0, 1].map(|m| (1.0 - a) * d[j - 1][m] + a * d[j][m]);
            }
        }
        d[3]
    };
    let lens = |r: f64| {
        if c >= r + rho {
            return 0.0;
        }
        if c <= (r - rho).abs() {
            return PI * r.min(rho).powi(2);
        }
        let a = ((c * c + r * r - rho * rho) / (2.0 * c * r)).acos();
        let b = ((c * c + rho * rho - r * r) / (2.0 * c * rho)).acos();
        r * r * (a - (2.0 * a).sin() / 2.0) + rho * rho * (b - (2.0 * b).sin() / 2.0)
    };
    let n = 200_000;
    let h = 4.0 / f64::from(n);
    let half: f64 = (0..n)
        .map(|i| {
            let t = f64::from(i) * h;
            lens(at(t + h / 2.0)[0]) * (at(t + h)[1] - at(t)[1])
        })
        .sum();
    2.0 * half
}

/// #7039: a turned disc and an upright cylinder that passes the disc's rim from inside by `d`.
/// The two surfaces' crossing curves run into the rim at x = +-sqrt(d / 0.01846), either side of
/// the point (0, -25, 0) where the surfaces are parallel, and turn off square to their branches
/// just before it. With `d` = 9.4e-11 mm (the part in the issue), 1e-8 and 1e-7, far under the
/// intersection's tolerance, the corner was one vertex and the edges' ends were cusps beside it:
/// the check refused the result. Both curves now end at the point. Every body passes the full
/// check, has its corner there (from `d` = 1e-6 on also two where the circles cross) and
/// the volume [`turned_disc_in_cylinder`] gives, to 1e-8 of it (the sum itself is within 1e-11).
/// The issue's `d` also joins, and cuts the disc out of the cylinder.
#[test]
#[allow(clippy::disallowed_methods)] // test operands and closed-form corners
fn a_turned_disc_and_a_cylinder_a_hair_past_its_rim_meet_in_one_corner() {
    all_fixes();
    let pin_volume = PI * 169.0 * 6.0;
    let disc_volume = turned_disc_in_cylinder(&TURNED_OUTLINE, 0.0, 26.0);
    let mut wrong = Vec::new();
    let mut case = |d: f64, op: BooleanOp, want: f64| {
        let name = format!("d {d:e} {op:?}");
        let pin = solidcore_ops::make_cylinder([0.0, -12.0 - d, -3.0], 13.0, 6.0).unwrap();
        let body = match boolean(pin, turned_disc(&TURNED_OUTLINE, [0.0, -1.0]), op) {
            Ok(Some(body)) => body,
            Ok(None) => return wrong.push(format!("{name}: nothing left")),
            Err(e) => return wrong.push(format!("{name}: {e}")),
        };
        let report = body.check(CheckLevel::All).unwrap();
        if !report.is_valid() {
            wrong.push(format!("{name}: {report}"));
        }
        let got = body.volume(1e-12).unwrap();
        if (got - want).abs() > 1e-8 * want {
            wrong.push(format!("{name}: volume {got} vs {want}"));
        }
        // the corners: the point of contact, or where the rim's circle and the pin's cross,
        // with the rim's own vertex (on the disc's seam) between them
        let c = 12.0 + d;
        let y = (169.0 - 625.0 - c * c) / (2.0 * c);
        let x = (625.0 - y * y).max(0.0).sqrt();
        let (corners, within) = if d < 1e-6 {
            (vec![[0.0, -25.0, 0.0]], 5e-6)
        } else {
            (vec![[-x, y, 0.0], [x, y, 0.0], [0.0, -25.0, 0.0]], 1e-4)
        };
        let dist =
            |p: [f64; 3], q: [f64; 3]| (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f64>().sqrt();
        let (_, brep) = common::kernel_copy(&body);
        let near: Vec<[f64; 3]> = brep
            .vertices()
            .ids()
            .map(|v| brep.vertex(v).unwrap().point)
            .map(|p| [p.x, p.y, p.z])
            .filter(|&p| dist(p, [0.0, -25.0, 0.0]) < 0.5)
            .collect();
        let met = |&q: &[f64; 3]| near.iter().any(|&p| dist(p, q) <= within);
        if near.len() != corners.len() || !corners.iter().all(met) {
            wrong.push(format!("{name}: corners {near:?} vs {corners:?}"));
        }
    };
    for d in [0.0, 1e-11, 9.3781e-11, 1e-8, 1e-7, 1e-6, 1e-5, 1e-3] {
        let common = turned_disc_in_cylinder(&TURNED_OUTLINE, 12.0 + d, 13.0);
        case(d, BooleanOp::Intersect, common);
    }
    let d = 9.3781e-11;
    let common = turned_disc_in_cylinder(&TURNED_OUTLINE, 12.0 + d, 13.0);
    case(d, BooleanOp::Union, pin_volume + disc_volume - common);
    case(d, BooleanOp::Subtract, pin_volume - common);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #7039: four more discs and cylinders that pass their rims by `d`, all as high as the disc.
/// One half of each disc ended its crossing curves on the point where the surfaces are parallel
/// and the other did not, so the halves had no corner in common and the operation was refused:
/// the crossing curve of one half came traced twice from one end (the first disc), or its last
/// step before the point was too long to be replaced by one span (the next two). On the last
/// disc a second trace of a branch stopped beside the disc's seam, on the other side of it, and
/// was left as an edge with a loose end. Common, both differences and union pass the full check
/// and have the volumes [`turned_disc_in_cylinder`] and pi rho^2 h give, to 1e-8 of them; and by
/// their own volumes, what is common and what is left of either body make up that body.
#[test]
#[allow(clippy::disallowed_methods)] // test operands
fn both_halves_of_a_turned_disc_meet_a_cylinder_in_one_corner() {
    all_fixes();
    let discs = [
        (
            [
                [31.39, 0.0],
                [31.39, 1.167],
                [31.057, 2.018],
                [25.112, 3.92],
                [18.834, 4.41],
                [9.417, 4.9],
                [0.0, 4.9],
            ],
            [0.0, -1.0],
            12.46,
            18.930000185208787,
        ),
        (
            [
                [24.52, 0.0],
                [24.52, 1.147],
                [24.054, 2.837],
                [19.616, 4.0],
                [14.712, 4.5],
                [7.356, 5.0],
                [0.0, 5.0],
            ],
            [1.0, 0.0],
            17.46,
            7.060000011757789,
        ),
        (
            [
                [23.34, 0.0],
                [23.34, 0.586],
                [22.647, 1.686],
                [21.222, 2.728],
                [14.004, 3.069],
                [7.002, 3.41],
                [0.0, 3.41],
            ],
            [0.0, -1.0],
            10.24,
            13.100000027779107,
        ),
        (
            [
                [25.86, 0.0],
                [25.86, 1.471],
                [25.606, 2.568],
                [20.688, 3.992],
                [15.516, 4.491],
                [7.758, 4.99],
                [0.0, 4.99],
            ],
            [-1.0, 0.0],
            7.83,
            18.030000055748445,
        ),
    ];
    let mut wrong = Vec::new();
    for (outline, seam, rho, c) in &discs {
        let (rim, height) = (outline[0][0], outline[6][1]);
        let pin_volume = PI * rho * rho * 2.0 * height;
        let disc_volume = turned_disc_in_cylinder(outline, 0.0, rim + 1.0);
        let common = turned_disc_in_cylinder(outline, *c, *rho);
        let mut built = |name: &str, op: BooleanOp, disc_first: bool, want: f64| {
            let name = format!("rim {rim} {name}");
            let foot = [c * seam[0], c * seam[1], -height];
            let pin = solidcore_ops::make_cylinder(foot, *rho, 2.0 * height).unwrap();
            let disc = turned_disc(outline, *seam);
            let (a, b) = if disc_first { (disc, pin) } else { (pin, disc) };
            let body = match boolean(a, b, op) {
                Ok(Some(body)) => body,
                Ok(None) => {
                    wrong.push(format!("{name}: nothing left"));
                    return f64::NAN;
                }
                Err(e) => {
                    wrong.push(format!("{name}: {e}"));
                    return f64::NAN;
                }
            };
            let report = body.check(CheckLevel::All).unwrap();
            if !report.is_valid() {
                wrong.push(format!("{name}: {report}"));
            }
            let got = body.volume(1e-12).unwrap();
            if (got - want).abs() > 1e-8 * want {
                wrong.push(format!("{name}: volume {got} vs {want}"));
            }
            got
        };
        let shared = built("common", BooleanOp::Intersect, false, common);
        let pin_left = built(
            "pin - disc",
            BooleanOp::Subtract,
            false,
            pin_volume - common,
        );
        let disc_left = built(
            "disc - pin",
            BooleanOp::Subtract,
            true,
            disc_volume - common,
        );
        let whole = pin_volume + disc_volume - common;
        let joined = built("union", BooleanOp::Union, false, whole);
        for (name, parts, sum) in [
            ("pin", shared + pin_left, pin_volume),
            ("disc", shared + disc_left, disc_volume),
            ("union", shared + pin_left + disc_left, joined),
        ] {
            if parts.is_finite() && sum.is_finite() && (parts - sum).abs() > 1e-8 * sum {
                wrong.push(format!(
                    "rim {rim}: the parts of the {name} make {parts}, not {sum}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #38047: a plate whose spline side touches a bar's flat and crosses it a little further on.
///
/// The side is one cubic from (0, 0.2220571) to (24.7672821, -0.1738611), 7.116226 high, under
/// a plate that reaches y = 3. The bar's flat y = 0 touches it near x = 12.786 and crosses it
/// near x = 13.092 at about 1e-5 rad. The plate's volume is 527.331574. Past the crossing the
/// side lies below the flat: that area, the integral of -y from the crossing to the end, over
/// the bar's height 1.423245 is 0.734690, so a bar below the flat leaves 526.596884. A bar above
/// the flat takes the rest of its height there, the plate's area above y = 0 times 1.423245,
/// and leaves 422.599950. A bar below the flat that ends at x = 12.9 meets the touch alone and
/// takes nothing. The bodies go through records, as the application's do: a record holds the
/// spline side as its net, not as an extrusion.
#[test]
fn a_bar_cuts_a_plate_past_where_its_spline_side_touches_and_then_crosses_the_flat() {
    let loop_of = |points: &[[f64; 3]]| -> Vec<Curve> {
        let ends = points.iter().skip(1).chain(points.first());
        let sides = points.iter().zip(ends);
        sides
            .map(|(&start, &end)| Curve::Line { start, end })
            .collect()
    };
    let through_record = |curves: &[Curve], height: f64, z: f64| {
        let corner = DraftCorner::default();
        let body = extrude(curves, [0.0, 0.0, 1.0], height, 0.0, corner, true).unwrap();
        body.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, z, 1.0],
        ])
        .unwrap();
        let record = body.to_record().unwrap().0;
        Body::from_record(&record, true).unwrap().0
    };
    let plate = || {
        let far = 24.767_282_132_005_487;
        let (first, last) = (0.222_057_139_112_311_42, -0.173_861_061_390_861_08);
        let spline = Curve::Nurbs {
            degree: 3,
            points: vec![
                [0.0, first, 0.0, 1.0],
                [8.255_760_710_668_495, -0.204_720_421_558_179_3, 0.0, 1.0],
                [16.511_521_421_336_99, 0.188_686_859_951_301_2, 0.0, 1.0],
                [far, last, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let corners = [
            [far, last, 0.0],
            [far, 3.0, 0.0],
            [0.0, 3.0, 0.0],
            [0.0, first, 0.0],
        ];
        // the three lines; the spline takes the place of the one that closes the loop
        let mut sides = vec![spline];
        sides.extend(loop_of(&corners).into_iter().take(3));
        through_record(&sides, 7.116_226_004_038_041, 0.0)
    };
    let bar = |to: f64, y0: f64, y1: f64| {
        let corners = [
            [-1.0, y0, 0.0],
            [to, y0, 0.0],
            [to, y1, 0.0],
            [-1.0, y1, 0.0],
        ];
        through_record(
            &loop_of(&corners),
            1.423_245_200_807_608_4,
            0.355_811_300_201_902_1,
        )
    };
    let (to, low) = (25.767_282_132_005_487, -3.264_304_313_813_364_7);

    all_fixes();
    for (name, bar, want) in [
        ("below the flat", bar(to, low, 0.0), 526.596_884),
        ("above the flat", bar(to, 0.0, 5.0), 422.599_950),
        ("up to the touch only", bar(12.9, low, 0.0), 527.331_574),
    ] {
        let cut = boolean(plate(), bar, BooleanOp::Subtract).unwrap().unwrap();
        let got = volume(&cut);
        assert!((got - want).abs() < 1e-4, "{name}: {got} vs {want}");
    }
}

/// Minimum Euclidean distance from `p` to the exact intended analytic surfaces of the #37090
/// chamfered-cube + crossing-rounds geometry: the six box planes `[0, 10]^3`, the chamfer plane
/// `x + z = c`, and (when `include_fillets` is true) the two radius-`r` fillet cylinders along
/// `(r, r, z)` and `(x, r, r)`.
#[allow(clippy::disallowed_methods)] // independent exact surface oracle in test
fn crossing_rounds_surface_distance(p: [f64; 3], c: f64, r: f64, include_fillets: bool) -> f64 {
    let [x, y, z] = p;
    let mut d = x
        .abs()
        .min((x - 10.0).abs())
        .min(y.abs())
        .min((y - 10.0).abs())
        .min(z.abs())
        .min((z - 10.0).abs())
        .min((x + z - c).abs() * std::f64::consts::FRAC_1_SQRT_2);
    if include_fillets {
        let ca = ((x - r).hypot(y - r) - r).abs();
        let cb = ((y - r).hypot(z - r) - r).abs();
        d = d.min(ca).min(cb);
    }
    d
}

/// Checks exact Euler topology, exact expected face/edge/vertex counts, face surface kinds, and
/// independent distances from every vertex of `out` to the intended analytic surfaces of the
/// #37090 geometry.
#[allow(clippy::disallowed_methods)] // independent exact surface oracle in test
fn assert_crossing_rounds_topology_and_surfaces(
    label: &str,
    out: &Body,
    op: BooleanOp,
    c: f64,
    r: f64,
    expected_union_counts: Option<[usize; 3]>,
) {
    let [faces, edges, vertices] = out.counts().unwrap();
    assert_eq!(
        vertices + faces,
        edges + 2,
        "{label}: Euler V-E+F != 2 for counts [F={faces}, E={edges}, V={vertices}]"
    );
    let include_fillets = op != BooleanOp::Union || (c - 2.0 * r).abs() >= 1e-12;
    let (rec, _) = out.to_record().unwrap();
    assert_eq!(rec.faces.len(), faces, "{label}: record face count");
    assert_eq!(rec.vertices.len(), vertices, "{label}: record vertex count");

    let planar_faces = rec
        .faces
        .iter()
        .filter(|f| matches!(f.surface, Surface::Plane { .. }))
        .count();
    let curved_faces = faces - planar_faces;
    let delta = 2.0 * r - c;
    let exact_tangent = delta.abs() < 1e-12;
    // Across the tested chamfer offsets, delta > 1.1e-4 (c = 3.99985, 3.99988) resolves the two
    // distinct chamfer endpoints (r, 0, c-r) and (c-r, 0, r), whereas delta <= 1.1e-4 (including
    // c = 2r) collapses the crossing to the single tangent point (r, 0, r).
    let resolved_chamfer_pair = delta > 1.1e-4;

    match op {
        BooleanOp::Union => {
            assert_eq!(
                Some([faces, edges, vertices]),
                expected_union_counts,
                "{label}: unexpected union topology"
            );
            if delta > 1.05e-4 {
                assert!(
                    curved_faces <= 1,
                    "{label}: union corner notch must have at most 1 curved face, got {curved_faces}"
                );
            } else {
                assert_eq!(
                    curved_faces, 0,
                    "{label}: union in collapsed-notch regime must have 0 curved faces"
                );
            }
        }
        BooleanOp::Intersect => {
            assert_eq!(
                (planar_faces, curved_faces),
                (7, 2),
                "{label}: intersect must have 7 planar and 2 fillet faces"
            );
            let want = if resolved_chamfer_pair {
                [9, 22, 15]
            } else {
                [9, 20, 13]
            };
            assert_eq!(
                [faces, edges, vertices],
                want,
                "{label}: unexpected intersect topology for delta={delta:.2e}"
            );
        }
        BooleanOp::Subtract => {
            assert_eq!(
                (planar_faces, curved_faces),
                (4, 1),
                "{label}: subtract must have 4 planar and 1 fillet face"
            );
            let want = if resolved_chamfer_pair {
                [5, 10, 7]
            } else {
                [5, 9, 6]
            };
            assert_eq!(
                [faces, edges, vertices],
                want,
                "{label}: unexpected subtract topology for delta={delta:.2e}"
            );
        }
    }

    for (vi, v) in rec.vertices.iter().enumerate() {
        let dist = crossing_rounds_surface_distance(v.point, c, r, include_fillets);
        assert!(
            dist <= 1e-8,
            "{label}: vertex {vi} at {:?} is {dist:.3e} from intended surfaces",
            v.point
        );
    }

    // Verify key multi-surface intersection vertices lie simultaneously on all intended surfaces
    // (not merely on one infinite plane such as y = 0).
    let d_chamfer = |p: [f64; 3]| (p[0] + p[2] - c).abs() * std::f64::consts::FRAC_1_SQRT_2;
    let d_ca = |p: [f64; 3]| ((p[0] - r).hypot(p[1] - r) - r).abs();
    let d_cb = |p: [f64; 3]| ((p[1] - r).hypot(p[2] - r) - r).abs();
    let has_vertex_where =
        |pred: &dyn Fn([f64; 3]) -> bool| -> bool { rec.vertices.iter().any(|v| pred(v.point)) };
    match op {
        BooleanOp::Intersect => {
            assert!(
                has_vertex_where(&|p| p[1].abs() <= 1e-8
                    && (p[2] - 10.0).abs() <= 1e-8
                    && d_ca(p) <= 1e-8),
                "{label}: missing vertex on y=0 ∩ z=10 ∩ C_A"
            );
            assert!(
                has_vertex_where(&|p| p[1].abs() <= 1e-8
                    && (p[0] - 10.0).abs() <= 1e-8
                    && d_cb(p) <= 1e-8),
                "{label}: missing vertex on y=0 ∩ x=10 ∩ C_B"
            );
            assert!(
                has_vertex_where(&|p| p[0].abs() <= 1e-8
                    && d_chamfer(p) <= 1e-8
                    && d_ca(p) <= 1e-8),
                "{label}: missing vertex on x=0 ∩ chamfer ∩ C_A"
            );
            assert!(
                has_vertex_where(&|p| p[2].abs() <= 1e-8
                    && d_chamfer(p) <= 1e-8
                    && d_cb(p) <= 1e-8),
                "{label}: missing vertex on z=0 ∩ chamfer ∩ C_B"
            );
            // Crossing vertex at (r, 0, r) on y=0 ∩ C_A ∩ C_B (and on chamfer at c = 2r).
            let chamfer_tol = if exact_tangent { 1e-8 } else { delta + 1e-8 };
            assert!(
                has_vertex_where(&|p| p[1].abs() <= 1e-8
                    && d_ca(p) <= 1e-8
                    && d_cb(p) <= 1e-8
                    && d_chamfer(p) <= chamfer_tol),
                "{label}: missing crossing vertex on y=0 ∩ C_A ∩ C_B"
            );
        }
        BooleanOp::Subtract => {
            assert!(
                has_vertex_where(&|p| (p[0] - 10.0).abs() <= 1e-8
                    && p[1].abs() <= 1e-8
                    && p[2].abs() <= 1e-8),
                "{label}: missing vertex at (10, 0, 0)"
            );
            assert!(
                has_vertex_where(&|p| (p[0] - 10.0).abs() <= 1e-8
                    && p[1].abs() <= 1e-8
                    && d_cb(p) <= 1e-8),
                "{label}: missing vertex on x=10 ∩ y=0 ∩ C_B"
            );
            assert!(
                has_vertex_where(&|p| (p[0] - 10.0).abs() <= 1e-8
                    && p[2].abs() <= 1e-8
                    && d_cb(p) <= 1e-8),
                "{label}: missing vertex on x=10 ∩ z=0 ∩ C_B"
            );
            assert!(
                has_vertex_where(&|p| p[2].abs() <= 1e-8
                    && d_chamfer(p) <= 1e-8
                    && d_cb(p) <= 1e-8),
                "{label}: missing vertex on z=0 ∩ chamfer ∩ C_B"
            );
        }
        BooleanOp::Union => {
            assert!(
                has_vertex_where(&|p| p[0].abs() <= 1e-8
                    && p[1].abs() <= 1e-8
                    && d_chamfer(p) <= 1e-8),
                "{label}: missing chamfer corner on x=0 ∩ y=0 ∩ chamfer"
            );
            assert!(
                has_vertex_where(&|p| p[2].abs() <= 1e-8
                    && p[1].abs() <= 1e-8
                    && d_chamfer(p) <= 1e-8),
                "{label}: missing chamfer corner on z=0 ∩ y=0 ∩ chamfer"
            );
        }
    }
}

/// #37090: two identical chamfered cubes with crossing R = 2 rounds meeting near the chamfer
/// plane x + z = c across all four tolerance regimes (2√2 τ < δ <= 4 τ, 2 τ < δ <= 2√2 τ,
/// √2 τ < δ <= 2 τ, and δ <= √2 τ).
///
/// Closed-form volumes on the `[0, 10]³` cube with chamfer `x + z = c` (`c <= 4`) and round `R = 2`:
/// - Union fills both rounds (each box covers the other's round): `V_U = 1000 - 5 c²`.
/// - Each round removed from `x + z >= c` has volume
///   `V_r(c) = ∫₀ʳ (10 + r - c - u)(r - √(r² - u²)) du = (10 + r - c) r² (1 - π/4) - r³ / 6`,
///   so for `r = 2`: `V_r(c) = (12 - c)(4 - π) - 4/3`.
/// - For `c <= 2r` the two rounds overlap only on a wedge of volume `O((2r - c)⁴) <= 10⁻¹⁵`, so
///   `V_I = V_U - 2 V_r(c) = 1000 - 5 c² - 2 (12 - c)(4 - π) + 8/3`,
///   `V_S = V_A - V_I = V_r(c) = (12 - c)(4 - π) - 4/3`.
#[test]
fn crossing_rounds_near_chamfer_boolean_across_tolerance_band() {
    use solidcore_ops::blend::{blend, Blend, Corners};
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();

    let make_part = |c: f64, fillet_pt: [f64; 3]| -> Body {
        let b = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let ce = common::edge_at(&b, [0.0, 5.0, 0.0]);
        blend(&b, Blend::Chamfer, &[ce], &[c], &[], Corners::Filled).unwrap();
        let fe = common::edge_at(&b, fillet_pt);
        blend(&b, Blend::Round, &[fe], &[2.0], &[], Corners::Filled).unwrap();
        b
    };

    for (c, union_counts) in [
        (3.99985, [8, 19, 13]),
        (3.99988, [8, 19, 13]),
        (3.99989, [8, 19, 13]),
        (3.99990, [8, 18, 12]),
        (3.99991, [7, 15, 10]),
        (3.99992, [7, 15, 10]),
        (3.99993, [7, 15, 10]),
        (3.99994, [7, 15, 10]),
        (3.99995, [9, 20, 13]),
        (4.0, [7, 15, 10]),
    ] {
        let v_u = 1000.0 - 5.0 * c * c;
        let v_r = (12.0 - c) * (4.0 - PI) - 4.0 / 3.0;
        let v_i = v_u - 2.0 * v_r;
        let v_s = v_r;

        for (name, op, want) in [
            ("intersect", BooleanOp::Intersect, v_i),
            ("union", BooleanOp::Union, v_u),
            ("subtract", BooleanOp::Subtract, v_s),
        ] {
            let label = format!("c={c:.5} {name}");
            let out = boolean(
                make_part(c, [0.0, 0.0, 6.99995]),
                make_part(c, [6.99995, 0.0, 0.0]),
                op,
            )
            .unwrap_or_else(|e| panic!("{label} failed: {e:?}"))
            .unwrap_or_else(|| panic!("{label} returned empty"));
            assert_eq!(out.solid_count().unwrap(), 1, "{label}: solid count");
            assert!(
                out.is_manifold_solid().unwrap(),
                "{label}: not manifold solid"
            );
            let rep = out.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "{label}: invalid: {}", rep.text);
            assert_crossing_rounds_topology_and_surfaces(
                &label,
                &out,
                op,
                c,
                2.0,
                (op == BooleanOp::Union).then_some(union_counts),
            );
            let got = out.volume(1e-6).unwrap();
            assert!(
                (got - want).abs() < 1e-4,
                "{label}: volume {got:.6} vs closed form {want:.6}"
            );
        }
    }
}

/// #37090 companion: scaled fillet radii (r = 0.5, 1.0, 3.0) and pure analytic box-minus-cylinder
/// solids (no blend) across the same tolerance transition band.
#[test]
fn crossing_rounds_near_chamfer_scaled_radii_and_analytic_cylinders() {
    use solidcore_ops::blend::{blend, Blend, Corners};
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();

    for (r, delta, union_counts) in [
        (0.5_f64, 1.0e-4_f64, [8, 18, 12]),
        (0.5, 1.0e-5, [7, 15, 10]),
        (1.0, 1.0e-4, [8, 18, 12]),
        (1.0, 1.0e-5, [7, 15, 10]),
        (3.0, 1.0e-4, [8, 18, 12]),
        (3.0, 1.0e-5, [7, 15, 10]),
    ] {
        let c = 2.0 * r - delta;
        let make_part = |fillet_pt: [f64; 3]| -> Body {
            let b = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
            let ce = common::edge_at(&b, [0.0, 5.0, 0.0]);
            blend(&b, Blend::Chamfer, &[ce], &[c], &[], Corners::Filled).unwrap();
            let fe = common::edge_at(&b, fillet_pt);
            blend(&b, Blend::Round, &[fe], &[r], &[], Corners::Filled).unwrap();
            b
        };
        let v_u = 1000.0 - 5.0 * c * c;
        let v_r = (10.0 + r - c) * r * r * (1.0 - 0.25 * PI) - r * r * r / 6.0;
        let v_i = v_u - 2.0 * v_r;
        let mid = 0.5 * (c + 10.0);

        for (name, op, want) in [
            ("intersect", BooleanOp::Intersect, v_i),
            ("union", BooleanOp::Union, v_u),
        ] {
            let label = format!("r={r} delta={delta:.1e} {name}");
            let out = boolean(make_part([0.0, 0.0, mid]), make_part([mid, 0.0, 0.0]), op)
                .unwrap_or_else(|e| panic!("{label} failed: {e:?}"))
                .unwrap_or_else(|| panic!("{label} empty"));
            let rep = out.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "{label}: invalid: {}", rep.text);
            assert_crossing_rounds_topology_and_surfaces(
                &label,
                &out,
                op,
                c,
                r,
                (op == BooleanOp::Union).then_some(union_counts),
            );
            let got = out.volume(1e-6).unwrap();
            assert!(
                (got - want).abs() < 1e-4,
                "{label}: volume {got:.6} vs {want:.6}"
            );
        }
    }

    // Pure analytic box-minus-cylinder (no blend), covering the τ = 1e-5 transition band.
    let cyl = |base: [f64; 3], axis: [f64; 3], reference: [f64; 3], r: f64, h: f64| {
        let circle = Curve::Arc {
            center: base,
            axis,
            reference,
            radius: r,
            start: 0.0,
            end: TAU,
        };
        extrude(&[circle], axis, h, 0.0, DraftCorner::default(), true).unwrap()
    };
    let make_analytic = |c: f64, is_b: bool| -> Body {
        let b = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let ce = common::edge_at(&b, [0.0, 5.0, 0.0]);
        blend(&b, Blend::Chamfer, &[ce], &[c], &[], Corners::Filled).unwrap();
        let (sbox, cyl_body) = if is_b {
            (
                make_box([-1.0, -1.0, -1.0], [12.0, 3.0, 3.0]).unwrap(),
                cyl(
                    [-2.0, 2.0, 2.0],
                    [1.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    2.0,
                    14.0,
                ),
            )
        } else {
            (
                make_box([-1.0, -1.0, -1.0], [3.0, 3.0, 12.0]).unwrap(),
                cyl(
                    [2.0, 2.0, -2.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    2.0,
                    14.0,
                ),
            )
        };
        let scoop = boolean(sbox, cyl_body, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        boolean(b, scoop, BooleanOp::Subtract).unwrap().unwrap()
    };

    for c in [3.99996, 3.99997, 3.999975, 3.999982, 3.99999] {
        let label = format!("analytic c={c:.6} intersect");
        let v_u = 1000.0 - 5.0 * c * c;
        let v_r = (12.0 - c) * (4.0 - PI) - 4.0 / 3.0;
        let v_i = v_u - 2.0 * v_r;
        let out = boolean(
            make_analytic(c, false),
            make_analytic(c, true),
            BooleanOp::Intersect,
        )
        .unwrap_or_else(|e| panic!("{label} failed: {e:?}"))
        .unwrap_or_else(|| panic!("{label} empty"));
        let rep = out.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{label}: invalid: {}", rep.text);
        assert_crossing_rounds_topology_and_surfaces(
            &label,
            &out,
            BooleanOp::Intersect,
            c,
            2.0,
            None,
        );
        let got = out.volume(1e-6).unwrap();
        assert!(
            (got - v_i).abs() < 1e-4,
            "{label}: volume {got:.6} vs {v_i:.6}"
        );
    }
}

/// Stacked B-spline extrusions sharing the same generator domain must merge across their seam
/// even when an end control leg is short enough that the 2% cover-domain pad would push the
/// polynomial continuation past a fold (`cover_coincident_surface_deferring_trims`).
#[test]
fn stacked_bspline_extrusions_with_short_end_leg_merge_without_spurious_continuation_fold() {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};

    all_fixes();
    // tan(1.5°) without trig in ops tests (docs/layers.md §4).
    let slope = 0.026_185_921_565_859_996_f64;
    let b_coeff = (30.0 - 40.0 * slope) / 1600.0;
    let mut knots = vec![0.0; 4];
    for i in 1..=8_i32 {
        knots.push(f64::from(i) / 18.0);
    }
    knots.extend([0.5, 0.5, 0.5]);
    for i in 10..=17_i32 {
        knots.push(f64::from(i) / 18.0);
    }
    knots.extend([1.0; 4]);
    assert_eq!(knots.len(), 27);

    let profile = |z: f64, leg: f64| -> Vec<Curve> {
        let mut left: Vec<[f64; 4]> = (0..23_i32)
            .map(|i| {
                let x = -40.0 + 40.0 * f64::from(i) / 22.0;
                let y = 30.0 + slope * x - b_coeff * x * x;
                [x, y, z, 1.0]
            })
            .collect();
        left[11] = [
            0.5 * (left[10][0] + left[12][0]),
            0.5 * (left[10][1] + left[12][1]),
            z,
            1.0,
        ];
        left[21] = [
            left[22][0] + leg * (left[21][0] - left[22][0]),
            left[22][1] + leg * (left[21][1] - left[22][1]),
            z,
            1.0,
        ];
        let right: Vec<[f64; 4]> = left.iter().rev().map(|p| [-p[0], p[1], z, 1.0]).collect();
        vec![
            Curve::Nurbs {
                degree: 3,
                points: left,
                knots: knots.clone(),
            },
            Curve::Nurbs {
                degree: 3,
                points: right,
                knots: knots.clone(),
            },
            Curve::Line {
                start: [40.0, 0.0, z],
                end: [-40.0, 0.0, z],
            },
        ]
    };

    for leg in [1.0, 0.3, 0.1, 0.01] {
        let lower = extrude(
            &profile(0.0, leg),
            [0.0, 0.0, 1.0],
            21.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let upper = extrude(
            &profile(21.0, leg),
            [0.0, 0.0, 1.0],
            40.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let want_vol = lower.volume(1e-9).unwrap() + upper.volume(1e-9).unwrap();
        let joined = boolean(lower, upper, BooleanOp::Union).unwrap().unwrap();
        {
            let mut k = solidcore::Kernel::default();
            let mut b = joined.lock();
            let edges = b.edge_list().to_vec();
            let verts: Vec<_> = b.vertices().ids().collect();
            solidcore::topology::brep::p5::remove_topological_joins(&mut k, &mut b, &edges, &verts)
                .unwrap();
        }
        let faces = joined.lock().face_list().len();
        assert_eq!(
            faces, 5,
            "leg={leg}: expected 5 merged faces after remove_topological_joins, got {faces}"
        );
        let got_vol = joined.volume(1e-9).unwrap();
        assert!(
            (got_vol - want_vol).abs() <= 1e-7 * want_vol,
            "leg={leg}: volume {got_vol} vs {want_vol}"
        );
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "leg={leg}: {}", report.text);
    }
}

/// Solids side by side in one body, in the order given, read back from their record as a design
/// holds them.
fn side_by_side(solids: &[Body]) -> Body {
    let mut k = solidcore::Kernel::default();
    let breps = solids
        .iter()
        .map(|b| solidcore::topology::brep::p3::brep_copy(&mut k, &b.kernel()).unwrap())
        .collect();
    let all = solidcore::boolean::api_brep::combine_disjoint_breps(&mut k, breps).unwrap();
    let record = Body::from_kernel(all).to_record().unwrap().0;
    Body::from_record(&record, true).unwrap().0
}

/// `got` is `solids` solids of volume `want` in all, and the same, and valid, read back from its
/// record. The body itself may list the faces round an edge two solids share out of order (`SmEdge`
/// test 9); the record puts that right.
#[track_caller]
fn holds_solids(got: Result<Option<Body>, Error>, solids: usize, want: f64, case: &str) {
    let got = got.map_err(|e| format!("{case}: {e:?}")).unwrap().unwrap();
    assert!(
        near(volume(&got), want),
        "{case}: {} for {want}",
        volume(&got)
    );
    assert_eq!(got.solid_count().unwrap(), solids, "{case}");
    let kept = Body::from_record(&got.to_record().unwrap().0, true)
        .unwrap()
        .0;
    assert!(
        near(volume(&kept), want),
        "{case}: read back {}",
        volume(&kept)
    );
    assert!(kept.check(CheckLevel::All).unwrap().is_valid(), "{case}");
}

/// Three stacked boxes with whole faces on one another, one body (#39345). What a cylinder
/// through all three gave depended on the order they were listed in: refused, open, or a body
/// without a box. The cut leaves three solids with the hole, what is in both is three discs, and
/// the union, the cylinder reaching out at both ends, is one solid.
#[test]
fn a_cylinder_and_stacked_boxes_in_any_order() {
    all_fixes();
    let (r, area) = (1.5, 144.0);
    let disc = PI * r * r;
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let stack = || {
            let boxes = [(0.0, 5.0), (5.0, 3.0), (8.0, 4.0)];
            side_by_side(&order.map(|i| {
                let (z, h) = boxes[i];
                make_box([-6.0, -6.0, z], [12.0, 12.0, h]).unwrap()
            }))
        };
        let rod = || solidcore_ops::make_cylinder([0.5, 0.25, -3.0], r, 18.0).unwrap();
        let case = |what: &str| format!("{order:?} {what}");
        let cut = boolean(stack(), rod(), BooleanOp::Subtract);
        holds_solids(cut, 3, 12.0 * (area - disc), &case("cut"));
        let common = boolean(stack(), rod(), BooleanOp::Intersect);
        holds_solids(common, 3, 12.0 * disc, &case("common"));
        let common = boolean(rod(), stack(), BooleanOp::Intersect);
        holds_solids(common, 3, 12.0 * disc, &case("common, the other way"));
        let union = boolean(stack(), rod(), BooleanOp::Union);
        holds_solids(union, 1, 12.0 * area + 6.0 * disc, &case("union"));
        let union = union_copies(&stack(), &rod());
        holds_solids(union, 1, 12.0 * area + 6.0 * disc, &case("union of copies"));
        let rest = boolean(rod(), stack(), BooleanOp::Subtract);
        holds_solids(rest, 2, 6.0 * disc, &case("the cylinder less the boxes"));
    }
}

/// The same with 27 cubes of 4 in a block, each with a face on up to six others (#39345): a rod
/// along the line four of the columns meet in cuts all twelve of their cubes and leaves the
/// other fifteen. Joined to the block it makes one solid of the twelve, and the other fifteen
/// stay solids of their own, though they touch it.
#[test]
fn a_rod_where_four_columns_of_a_block_of_cubes_meet() {
    all_fixes();
    let at = |i: u32| 4.0 * f64::from(i);
    let cubes: Vec<Body> = (0..27)
        .map(|n| make_box([at(n % 3), at(n / 3 % 3), at(n / 9)], [4.0; 3]).unwrap())
        .collect();
    let rod = || solidcore_ops::make_cylinder([4.0, 4.0, -1.0], 1.0, 14.0).unwrap();
    let block = 27.0 * 64.0;
    let cut = boolean(side_by_side(&cubes), rod(), BooleanOp::Subtract);
    holds_solids(cut, 27, block - 12.0 * PI, "cut");
    let union = boolean(side_by_side(&cubes), rod(), BooleanOp::Union);
    holds_solids(union, 16, block + 2.0 * PI, "union");
}

/// A quarter of a rod whose two arcs lie on the first two quadrants of their circles, knots at
/// 0, 1 and 2, and run to `end`: 1 is the quarter exactly. A STEP file writes such an edge where
/// an arc's vertex is a rounding off the quadrant point: the edge's interval is the vertex's
/// projection onto the whole circle, a hair past or short of the circle's own knot.
fn quarter_rod(radius: f64, height: f64, end: f64) -> Body {
    let rod = solidcore_ops::make_cylinder([0.0; 3], radius, height).unwrap();
    let corner = make_box([0.0, 0.0, -1.37], [21.43, 21.43, 29.77]).unwrap();
    let quarter = boolean(rod, corner, BooleanOp::Intersect).unwrap().unwrap();
    let (mut record, _) = quarter.to_record().unwrap();
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let mut arcs = Vec::new();
    for (i, e) in record.edges.iter_mut().enumerate() {
        let RecordCurve::Circle { frame, .. } = &e.curve else {
            continue;
        };
        let z = frame.origin[2];
        let pole = |x: f64, y: f64, w: f64| [x * radius * w, y * radius * w, z * w, w];
        e.nurbs = Some(RecordCurve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            homogeneous: vec![
                pole(1.0, 0.0, 1.0),
                pole(1.0, 1.0, w),
                pole(0.0, 1.0, 1.0),
                pole(-1.0, 1.0, w),
                pole(-1.0, 0.0, 1.0),
            ],
        });
        e.interval = [0.0, end];
        arcs.push(u32::try_from(i).unwrap());
    }
    assert_eq!(arcs.len(), 2);
    for f in &mut record.faces {
        for l in &mut f.loops {
            let RecordLoop::Edges { edges } = l else {
                continue;
            };
            for u in edges.iter_mut().filter(|u| arcs.contains(&u.edge)) {
                let (Curve2::Spline { knots, .. } | Curve2::RationalSpline { knots, .. }) =
                    &mut u.pcurve;
                let last = knots[knots.len() - 1];
                for t in knots {
                    *t *= end / last;
                }
            }
        }
    }
    Body::from_record(&record, false).unwrap().0
}

/// An edge split by a boolean keeps its own ends too, and the trim of a rational curve moves an
/// end that lies within a pole of a knot onto the knot (`knot_within_pole`): the far end of an
/// arc that runs a rounding past its circle's quadrant point. The piece's interval then ended at
/// the knot, and its faces' UV trims where the edge had ended: a body its own check fails
/// (`SmEdgeuse` tests 25 and 26) and `to_record` refuses ("pcurve interval differs from its
/// edge's"). The trims end with their edge.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_split_arc_ending_a_hair_off_a_knot_keeps_its_trims_on_its_interval() {
    all_fixes();
    let (r, h, x): (f64, f64, f64) = (8.37, 13.73, 5.23);
    let area = 0.5 * (x * det::sqrt(r * r - x * x) + r * r * det::asin(x / r));
    // (past the knot and short of it, by 1.5e-8 and 5.9e-8 mm)
    for off in [0.0, 1.3e-9, 5e-9, -1.3e-9, -5e-9] {
        let part = quarter_rod(r, h, 1.0 + off);
        let own = part.check(CheckLevel::All).unwrap();
        assert!(own.is_valid(), "{off:e}: {}", own.text);
        // the slab keeps the arcs' far ends
        let slab = make_box([-1.91, -1.91, -2.61], [1.91 + x, 21.43, 29.77]).unwrap();
        let cut = boolean(part, slab, BooleanOp::Intersect).unwrap().unwrap();
        assert!(near(volume(&cut), area * h), "{off:e}: {}", volume(&cut));
        let report = cut.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{off:e}: {}", report.text);
        cut.to_record().unwrap();
    }
}
