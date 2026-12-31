//! #3142: the edge-continuity check and edge combs through ops, on record order, against closed
//! forms: a box's edges are G0 right angles; a round of radius r between two of its faces meets
//! each tangentially (G1), its curvature jumping by 1 / r; a cylinder's circles have teeth of
//! length 1 / R pointing at the axis. Separate sheets: where their boundary edges meet, each
//! seam measured as the same pair sewn into one body measures it; sheets apart have none; a seam
//! over part of an edge runs over that part only; a seam along a whole closed curve is one seam.
//! Sheets that do not touch (solidcraft#40197): the gap between their edges, wherever it lies,
//! and what the seam leaves over of the longer edge.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::edge_at;
use solidcore_ops::continuity::{
    sheet_seams, sheet_seams_along, ContinuityTolerances, G1AllAlong, SeamReport, SheetSeams,
    TOO_MANY_STATIONS,
};
use solidcore_ops::stitch::sew;
use solidcore_ops::sweep::{loft, planar_faces, Curve};
use solidcore_ops::{blend, make_box, make_cylinder, Blend, Body, Corners, Error, Order};
use solidcore_record::brep::Surface;

/// SolidCraft's tolerances, the caller's: a micron, a degree, 1/100 mm and a tenth of that
/// again per millimetre twice.
fn tolerances() -> ContinuityTolerances {
    ContinuityTolerances {
        gap_mm: 1e-3,
        angle_rad: std::f64::consts::PI / 180.0,
        curvature_per_mm: 1e-2,
        curvature_change_per_mm2: 1e-3,
        curvature_change_rate_per_mm3: 1e-4,
    }
}

#[test]
fn a_box_s_edges_are_right_angles_and_g0_only() {
    let b = make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
    let (_, order) = b.to_record().unwrap();
    let r = b.continuity_report(&order, &[], 9, tolerances()).unwrap();
    assert_eq!(r.seams.len(), 12);
    assert!(r.unmeasured.is_empty());
    for s in &r.seams {
        assert_eq!(s.stations.len(), 9, "edge {}", s.edge);
        for st in &s.stations {
            assert!(st.gap_mm <= 1e-12, "{st:?}");
            assert!((st.normal_angle_deg - 90.0).abs() <= 1e-9, "{st:?}");
        }
        assert_eq!(s.order_at_stations, Some(0), "a crease: G0 only");
        assert_eq!(s.g1_all_along, G1AllAlong::NotTangent, "edge {}", s.edge);
    }
}

#[test]
fn a_round_s_rails_are_tangent_with_a_curvature_jump_of_its_inverse_radius() {
    let b = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap();
    let r = 4.0;
    let e = edge_at(&b, [20.0, 30.0, 20.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let (_, order) = b.to_record().unwrap();
    let report = b.continuity_report(&order, &[], 9, tolerances()).unwrap();
    let tangent: Vec<_> = report
        .seams
        .iter()
        .filter(|s| s.order_at_stations == Some(1))
        .collect();
    assert_eq!(tangent.len(), 2, "the round's two rails: {report:?}");
    for s in tangent {
        assert_eq!(
            s.g1_all_along,
            G1AllAlong::Tangent,
            "a rail, proved all along"
        );
        for st in &s.stations {
            assert!(st.normal_angle_deg <= 1e-4, "{st:?}");
            assert!((st.curvature_jump_per_mm - 1.0 / r).abs() <= 1e-6, "{st:?}");
        }
    }
    // every other seam is a crease
    assert!(report
        .seams
        .iter()
        .all(|s| s.order_at_stations == Some(1) || s.order_at_stations == Some(0)));
}

#[test]
fn a_cylinder_s_circles_comb_towards_the_axis() {
    let radius = 7.0;
    let b = make_cylinder([0.0, 0.0, 0.0], radius, 12.0).unwrap();
    let (_, order) = b.to_record().unwrap();
    let mut circles = 0;
    for edge in 0..order.edges.len() {
        let teeth = b.edge_comb(&order, edge, 17).unwrap();
        let bent: Vec<_> = teeth
            .iter()
            .filter(|t| t.curvature.iter().any(|c| c.abs() > 1e-12))
            .collect();
        if bent.is_empty() {
            continue;
        }
        circles += 1;
        assert_eq!(
            bent.len(),
            17,
            "a closed circle: 17 teeth, its end its start once"
        );
        for t in bent {
            let [x, y, z] = t.curvature;
            let len2 = x * x + y * y + z * z;
            assert!((len2 * radius * radius - 1.0).abs() <= 1e-12, "{t:?}");
            // towards the axis: the tooth's xy points against the point's
            let dot = x * t.at[0] + y * t.at[1];
            assert!((dot + 1.0).abs() <= 1e-9, "{t:?}");
        }
    }
    assert_eq!(circles, 2, "the top and bottom circles");
}

/// The sheet skinned through lines along x from `x[0]` to `x[1]`, one at each `(y, z)`.
fn skinned(x: [f64; 2], sections: &[(f64, f64)]) -> (Body, Order) {
    let lines: Vec<Vec<Curve>> = sections
        .iter()
        .map(|&(y, z)| {
            vec![Curve::Line {
                start: [x[0], y, z],
                end: [x[1], y, z],
            }]
        })
        .collect();
    let body = loft(&lines, 2, false).unwrap();
    let (_, order) = body.to_record().unwrap();
    (body, order)
}

/// [`skinned`] over the square from x = 0 to 10 and y = 0 to 10 at z = 0, its face held as the
/// spline whose first two rows of points lie on y = 0: its derivative across that edge is 0 all
/// along it, so it has no tangent plane there.
fn without_derivatives_at_its_edge() -> (Body, Order) {
    let (flat, _) = skinned([0.0, 10.0], &[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0)]);
    let (mut record, _) = flat.to_record().unwrap();
    let row = |y: f64| vec![[0.0, y, 0.0], [10.0, y, 0.0]];
    let [face] = &mut record.faces[..] else {
        panic!("one face")
    };
    face.surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![row(0.0), row(0.0), row(10.0)],
    };
    face.domain = [[0.0, 1.0], [0.0, 1.0]];
    face.nurbs = None;
    Body::from_record(&record, true).unwrap()
}

/// Where a face has no derivatives all along the edge, the seam is found and not measured, over the
/// part it runs: the edge beside it is not open there. Of an edge of 12 beside one of 10 the 2 past
/// its end stay open.
#[test]
fn a_seam_no_station_of_which_measures_is_not_open() {
    let (still, order) = without_derivatives_at_its_edge();
    for (length, open) in [(10.0, 0), (12.0, 1)] {
        let flat = skinned([0.0, length], &[(-20.0, 0.0), (-10.0, 0.0), (0.0, 0.0)]);
        let r = sheet_seams(
            &[(&flat.0, &flat.1), (&still, &order)],
            ZONE,
            9,
            tolerances(),
        )
        .unwrap();
        assert!(r.seams.is_empty() && r.unproved.is_empty(), "{r:?}");
        let [seam] = r.unmeasured[..] else {
            panic!("one seam: {r:?}")
        };
        assert_eq!(seam.meet.sheets, [0, 1]);
        let [[low, high], theirs] = seam.along;
        assert!(((high - low) * length - 10.0).abs() < 1e-9, "{seam:?}");
        assert_eq!(theirs, [0.0, 1.0]);
        assert_eq!(r.open.len(), open, "{r:?}");
        for piece in &r.open {
            assert!(piece.sheet == 0 && (piece.length_mm - 2.0).abs() < 1e-9);
        }
    }
}

/// The largest of each order's measures over a seam's stations.
fn worst(s: &SeamReport) -> [f64; 3] {
    let mut w = [0.0_f64; 3];
    for st in &s.stations {
        w[0] = w[0].max(st.gap_mm);
        w[1] = w[1].max(st.normal_angle_rad);
        w[2] = w[2].max(st.curvature_jump_per_mm);
    }
    w
}

/// The zone within which boundary edges count as meeting: a hundredth of a millimetre.
const ZONE: f64 = 1e-2;

/// A flat sheet up to y = 0 and a sheet bending up from it (z = 0, 1, 4 at y = 0, 10, 20),
/// skinned to share the line y = z = 0 from x = 0 to 10, the second either way across: one
/// seam, G0, measured as the same two sewn into one body measure it.
#[test]
fn two_sheets_sharing_an_edge_meet_in_one_seam_measured_as_when_sewn() {
    let flat = skinned([0.0, 10.0], &[(-20.0, 0.0), (-10.0, 0.0), (0.0, 0.0)]);
    let up = [(0.0, 0.0), (10.0, 1.0), (20.0, 4.0)];
    let reversed: Vec<_> = up.iter().rev().copied().collect();
    for sections in [up.to_vec(), reversed] {
        let bent = skinned([0.0, 10.0], &sections);
        let r = sheet_seams(
            &[(&flat.0, &flat.1), (&bent.0, &bent.1)],
            ZONE,
            9,
            tolerances(),
        )
        .unwrap();
        assert_eq!(r.seams.len(), 1, "{r:?}");
        assert!(r.unproved.is_empty() && r.unmeasured.is_empty(), "{r:?}");
        let seam = &r.seams[0];
        assert_eq!(seam.sheets, [0, 1]);
        assert_eq!(seam.report.edge, seam.edges[0]);
        assert_eq!(seam.along, [[0.0, 1.0]; 2], "the whole of both edges");
        assert_eq!(seam.report.stations.len(), 9);
        for st in &seam.report.stations {
            assert!(
                st.point[1].abs() <= 1e-12 && st.point[2].abs() <= 1e-12,
                "{st:?}"
            );
            assert!(st.gap_mm <= 1e-12, "{st:?}");
        }
        assert!(seam.report.order_at_stations >= Some(0), "G0: {seam:?}");

        let sewn = sew(&[&flat.0, &bent.0], ZONE).unwrap();
        let (_, order) = sewn.body.to_record().unwrap();
        let whole = sewn
            .body
            .continuity_report(&order, &[], 9, tolerances())
            .unwrap();
        assert_eq!(whole.seams.len(), 1, "{whole:?}");
        let joined = &whole.seams[0];
        assert_eq!(seam.report.order_at_stations, joined.order_at_stations);
        let (w, j) = (worst(&seam.report), worst(joined));
        for o in 0..3 {
            assert!((w[o] - j[o]).abs() <= 1e-9, "G{o}: {w:?} apart, {j:?} sewn");
        }
        // the proof of G1 all along runs on one edge between two face uses
        assert!(
            matches!(seam.report.g1_all_along, G1AllAlong::NotDecided(_)),
            "{seam:?}"
        );
    }
}

/// Two sheets whose nearest edges are half a millimetre apart do not meet at a hundredth.
#[test]
fn sheets_half_a_millimetre_apart_have_no_seam() {
    let a = skinned([0.0, 10.0], &[(-20.0, 0.0), (-10.0, 0.0), (0.0, 0.0)]);
    let b = skinned([0.0, 10.0], &[(0.5, 0.0), (10.0, 0.0), (20.0, 0.0)]);
    let r = sheet_seams(&[(&a.0, &a.1), (&b.0, &b.1)], ZONE, 9, tolerances()).unwrap();
    assert!(r.seams.is_empty() && r.unproved.is_empty(), "{r:?}");
}

/// A sheet along y = 0 from x = 0 to 10 and one from x = 5 to 15 share x = 5 to 10: one seam
/// over that half of each edge, its stations from x = 5 to 10; the corners where the other
/// edges touch the shared line are points, not seams.
#[test]
fn sheets_sharing_half_an_edge_meet_over_that_half() {
    let a = skinned([0.0, 10.0], &[(-20.0, 0.0), (-10.0, 0.0), (0.0, 0.0)]);
    let b = skinned([5.0, 15.0], &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]);
    let r = sheet_seams(&[(&a.0, &a.1), (&b.0, &b.1)], ZONE, 9, tolerances()).unwrap();
    assert_eq!(r.seams.len(), 1, "{r:?}");
    assert!(r.unproved.is_empty() && r.unmeasured.is_empty(), "{r:?}");
    let seam = &r.seams[0];
    let half = |[s, e]: [f64; 2]| {
        let (lo, hi) = (s.min(e), s.max(e));
        ((lo - 0.5).abs() <= 1e-12 && (hi - 1.0).abs() <= 1e-12)
            || (lo.abs() <= 1e-12 && (hi - 0.5).abs() <= 1e-12)
    };
    assert!(half(seam.along[0]) && half(seam.along[1]), "{seam:?}");
    let xs: Vec<f64> = seam.report.stations.iter().map(|st| st.point[0]).collect();
    assert_eq!(xs.len(), 9);
    let (lo, hi) = xs
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &x| {
            (l.min(x), h.max(x))
        });
    assert!(
        (lo - 5.0).abs() <= 1e-9 && (hi - 10.0).abs() <= 1e-9,
        "{xs:?}"
    );
    for st in &seam.report.stations {
        assert!(st.point[1].abs() <= 1e-12, "{st:?}");
        assert!(st.gap_mm <= 1e-12 && st.normal_angle_rad <= 1e-12, "{st:?}");
    }
    assert_eq!(
        seam.report.order_at_stations,
        Some(4),
        "one plane: {seam:?}"
    );
}

/// A circle of radius 5 about the z axis at height `z`, angle 0 (its seam) along `reference`.
fn circle(z: f64, reference: [f64; 3]) -> Curve {
    Curve::Arc {
        center: [0.0, 0.0, z],
        axis: [0.0, 0.0, 1.0],
        reference,
        radius: 5.0,
        start: 0.0,
        end: std::f64::consts::TAU,
    }
}

/// A disc of radius 5 in z = 0 capping a tube of radius 5 from z = 0 to 10 (#18163): they meet
/// along the whole circle, the disc's only edge and the tube's lower one, whether the tube's
/// seam falls on the disc's (both along x) or a quarter turn round (along y). One seam over the
/// whole of both edges (its stations on the circle are the kernel's test, `continuity_measure`),
/// the faces square across it (G0, 90 degrees), measured as the same pair sewn into one body
/// measures it (along both of its edges where sewing keeps two vertices on the circle).
#[test]
fn a_disc_capping_a_tube_meets_it_in_one_seam_round_the_whole_circle() {
    let disc = planar_faces(&[circle(0.0, [1.0, 0.0, 0.0])]).unwrap();
    let (_, disc_order) = disc.to_record().unwrap();
    for reference in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        let tube = loft(
            &[vec![circle(0.0, reference)], vec![circle(10.0, reference)]],
            1,
            false,
        )
        .unwrap();
        let (_, tube_order) = tube.to_record().unwrap();
        let r = sheet_seams(
            &[(&disc, &disc_order), (&tube, &tube_order)],
            ZONE,
            9,
            tolerances(),
        )
        .unwrap();
        assert_eq!(r.seams.len(), 1, "{reference:?}: {r:?}");
        assert!(
            r.unproved.is_empty() && r.unmeasured.is_empty(),
            "{reference:?}: {r:?}"
        );
        let seam = &r.seams[0];
        assert_eq!(seam.sheets, [0, 1]);
        assert_eq!(seam.along, [[0.0, 1.0]; 2], "the whole of both edges");
        assert_eq!(seam.report.stations.len(), 9);
        for st in &seam.report.stations {
            assert!(st.gap_mm <= 1e-9, "{st:?}");
            assert!((st.normal_angle_deg - 90.0).abs() <= 1e-6, "{st:?}");
        }
        assert_eq!(seam.report.order_at_stations, Some(0), "G0: {seam:?}");

        let sewn = sew(&[&disc, &tube], ZONE).unwrap();
        let (_, order) = sewn.body.to_record().unwrap();
        let whole = sewn
            .body
            .continuity_report(&order, &[], 9, tolerances())
            .unwrap();
        // the circle the two were sewn along (the tube's own seam rises from it): sewing keeps
        // both sheets' vertices on it, so it is one edge where the seams fall together and two
        // where they do not
        let joined: Vec<_> = whole
            .seams
            .iter()
            .filter(|s| s.stations.iter().all(|st| st.point[2].abs() <= 1e-9))
            .collect();
        let edges = if reference == [1.0, 0.0, 0.0] { 1 } else { 2 };
        assert_eq!(joined.len(), edges, "{reference:?}: {whole:?}");
        let mut j = [0.0_f64; 3];
        for s in &joined {
            assert_eq!(seam.report.order_at_stations, s.order_at_stations);
            for (m, e) in j.iter_mut().zip(worst(s)) {
                *m = m.max(e);
            }
        }
        let w = worst(&seam.report);
        for o in 0..3 {
            assert!(
                (w[o] - j[o]).abs() <= 1e-9,
                "{reference:?} G{o}: {w:?} apart, {j:?} sewn"
            );
        }
    }
}

/// The sheet `profile(z)` sweeps from z = 0 to `height`: ruled between its two ends.
fn ruled(height: f64, profile: impl Fn(f64) -> Curve) -> (Body, Order) {
    let body = loft(&[vec![profile(0.0)], vec![profile(height)]], 1, false).unwrap();
    let (_, order) = body.to_record().unwrap();
    (body, order)
}

/// The sheet over the line from `a` to `b` in the xy plane, `height` high.
fn wall(height: f64, a: [f64; 2], b: [f64; 2]) -> (Body, Order) {
    ruled(height, |z| Curve::Line {
        start: [a[0], a[1], z],
        end: [b[0], b[1], z],
    })
}

/// The seams of `a` and `b` found within half a millimetre.
fn between(a: &(Body, Order), b: &(Body, Order)) -> SheetSeams {
    sheet_seams(&[(&a.0, &a.1), (&b.0, &b.1)], 0.5, 9, tolerances()).unwrap()
}

/// solidcraft#40197: the wall over (0, 0) to (20, 0), 8 high, and one that starts at its end
/// x = 20: straight on; 0.02 to its side; turned 1.5 degrees about the seam; round a tangent
/// arc of radius 10; straight on but 5 high. Each seam reads the offset, the turn, 1 / 10 and
/// nothing else, over 8 (over 5 with 3 left open), and the same with the two walls exchanged.
#[test]
#[allow(clippy::disallowed_methods)] // where the turned wall is placed, not ops computing geometry
fn walls_that_meet_at_an_edge_read_their_offset_turn_and_curvature() {
    let first = wall(8.0, [0.0, 0.0], [20.0, 0.0]);
    let turn = 1.5_f64.to_radians();
    let arc = ruled(8.0, |z| Curve::Arc {
        center: [20.0, 10.0, z],
        axis: [0.0, 0.0, 1.0],
        reference: [0.0, -1.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
    });
    let rows = [
        (
            "straight on",
            wall(8.0, [20.0, 0.0], [32.0, 0.0]),
            [0.0; 3],
            Some(4),
            8.0,
        ),
        (
            "beside",
            wall(8.0, [20.0, 0.02], [32.0, 0.02]),
            [0.02, 0.0, 0.0],
            None,
            8.0,
        ),
        (
            "turned",
            wall(
                8.0,
                [20.0, 0.0],
                [20.0 + 12.0 * turn.cos(), 12.0 * turn.sin()],
            ),
            [0.0, turn, 0.0],
            Some(0),
            8.0,
        ),
        ("round", arc, [0.0, 0.0, 0.1], Some(1), 8.0),
        (
            "lower",
            wall(5.0, [20.0, 0.0], [32.0, 0.0]),
            [0.0; 3],
            Some(4),
            5.0,
        ),
    ];
    for (name, second, expected, order, length) in &rows {
        for (swapped, r) in [
            (false, between(&first, second)),
            (true, between(second, &first)),
        ] {
            assert_eq!(r.seams.len(), 1, "{name}: {r:?}");
            assert!(
                r.unproved.is_empty() && r.unmeasured.is_empty(),
                "{name}: {r:?}"
            );
            let seam = &r.seams[0];
            assert!((seam.length_mm - length).abs() <= 1e-9, "{name}: {seam:?}");
            assert_eq!(seam.report.order_at_stations, *order, "{name}: {seam:?}");
            assert_eq!(seam.report.stations.len(), 9, "{name}: {seam:?}");
            for (o, (w, e)) in worst(&seam.report).iter().zip(expected).enumerate() {
                assert!(
                    (w - e).abs() <= 1e-9,
                    "{name} G{o}: {w} against {e}, swapped {swapped}"
                );
            }
            // the walls' own outline: three edges of each, less the first's where part is open
            assert_eq!(r.alone, 6, "{name}: {r:?}");
            if *length == 8.0 {
                assert!(r.open.is_empty(), "{name}: {r:?}");
                continue;
            }
            let [open] = &r.open[..] else {
                panic!("{name}: {r:?}");
            };
            assert_eq!(open.sheet, usize::from(swapped), "the higher wall's edge");
            assert_eq!(open.edge, seam.edges[usize::from(swapped)]);
            assert!((open.length_mm - 3.0).abs() <= 1e-9, "{open:?}");
            assert_eq!(open.points.len(), 9);
            for p in &open.points {
                assert!(
                    (p[0] - 20.0).abs() <= 1e-9 && p[1].abs() <= 1e-9,
                    "{open:?}"
                );
                assert!(p[2] >= 5.0 - 1e-9 && p[2] <= 8.0 + 1e-9, "{open:?}");
            }
        }
    }
}

/// Two walls of one plane with a slit of 0.02 between them: their surfaces are one plane, which
/// goes on over the slit, and their edges are 0.02 apart. The seam reads the slit.
#[test]
fn a_slit_between_two_walls_of_one_plane_is_a_gap() {
    let first = wall(8.0, [0.0, 0.0], [20.0, 0.0]);
    let second = wall(8.0, [20.02, 0.0], [32.0, 0.0]);
    let r = between(&first, &second);
    assert_eq!(r.seams.len(), 1, "{r:?}");
    for st in &r.seams[0].report.stations {
        assert!((st.gap_mm - 0.02).abs() <= 1e-9, "{st:?}");
        assert!(st.normal_angle_rad <= 1e-9, "{st:?}");
    }
    assert_eq!(r.seams[0].report.order_at_stations, None, "not even G0");
}

/// A wall that ends 0.3 below the other's top leaves 0.3 of its edge open, though that is less
/// than the half millimetre the edges are sought within: the shorter edge's end bounds the
/// seam. Two walls whose edges cross at one point, and two that share a corner only, have no seam.
#[test]
fn a_seam_ends_where_the_shorter_edge_ends_and_a_crossing_is_none() {
    let first = wall(8.0, [0.0, 0.0], [20.0, 0.0]);
    let r = between(&first, &wall(7.7, [20.0, 0.0], [32.0, 0.0]));
    assert_eq!((r.seams.len(), r.open.len()), (1, 1), "{r:?}");
    assert!((r.seams[0].length_mm - 7.7).abs() <= 1e-9, "{r:?}");
    assert!((r.open[0].length_mm - 0.3).abs() <= 1e-9, "{r:?}");

    // its edge at z = 4 runs from x = 20, y = -5 to 5, across the first's at (20, 0, 4)
    let across = skinned_from([[20.0, -5.0, 4.0], [20.0, 5.0, 4.0]], [12.0, 0.0, 0.0]);
    // its edge runs from the first's top corner on along y
    let corner = skinned_from([[20.0, 0.0, 8.0], [20.0, 9.0, 8.0]], [12.0, 0.0, 0.0]);
    // 0.7 long across the first's: both of its ends are within the half millimetre
    let short = skinned_from([[20.0, -0.35, 4.0], [20.0, 0.35, 4.0]], [12.0, 0.0, 0.0]);
    for (name, second) in [("across", across), ("corner", corner), ("short", short)] {
        for r in [between(&first, &second), between(&second, &first)] {
            assert!(r.seams.is_empty() && r.open.is_empty(), "{name}: {r:?}");
            assert!(
                r.unproved.is_empty() && r.unmeasured.is_empty(),
                "{name}: {r:?}"
            );
        }
    }
}

/// The lengths of the open pieces of `r`, in the order given.
fn open_lengths(r: &SheetSeams) -> Vec<f64> {
    r.open.iter().map(|o| o.length_mm).collect()
}

/// Whether `r` holds one seam, `seam` long, and the open pieces `open`.
fn is_one_seam_with(r: &SheetSeams, seam: f64, open: &[f64]) -> bool {
    let found = open_lengths(r);
    r.seams.len() == 1
        && (r.seams[0].length_mm - seam).abs() <= 1e-9
        && r.unproved.is_empty()
        && r.unmeasured.is_empty()
        && found.len() == open.len()
        && found.iter().zip(open).all(|(l, e)| (l - e).abs() <= 1e-9)
}

/// The gap between two edges is no measure of what one leaves over (solidcraft#40234): walls 8 and
/// 7.7 high whose edges run parallel 0.4 apart leave 0.3 open, though 0.3 is less than the 0.4
/// between them. In the middle of an edge too: beside the wall 8 high, one from z = 0 to 4 and one
/// from 4.3 to 8, both 0.4 off, leave its edge open from z = 4 to 4.3.
#[test]
fn what_an_edge_leaves_over_is_open_however_far_off_the_other_runs() {
    let first = wall(8.0, [0.0, 0.0], [20.0, 0.0]);
    let lower = wall(7.7, [20.0, 0.4], [32.0, 0.4]);
    for (sheet, r) in [(0, between(&first, &lower)), (1, between(&lower, &first))] {
        assert!(is_one_seam_with(&r, 7.7, &[0.3]), "{r:?}");
        assert_eq!(r.open[0].sheet, sheet, "the higher wall's edge");
    }

    let low = wall(4.0, [20.0, 0.4], [32.0, 0.4]);
    let high = skinned_from([[20.0, 0.4, 4.3], [32.0, 0.4, 4.3]], [0.0, 0.0, 3.7]);
    let r = sheet_seams(
        &[(&first.0, &first.1), (&low.0, &low.1), (&high.0, &high.1)],
        0.5,
        9,
        tolerances(),
    )
    .unwrap();
    let of_first: Vec<_> = r.open.iter().filter(|o| o.sheet == 0).collect();
    let [open] = of_first[..] else {
        panic!("{r:?}");
    };
    let (from, to) = open
        .points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p[2]), hi.max(p[2]))
        });
    assert!(
        (from - 4.0).abs() <= 1e-9 && (to - 4.3).abs() <= 1e-9,
        "{open:?}"
    );
    assert!((open.length_mm - 0.3).abs() <= 1e-9, "{open:?}");
}

/// Edges that lean from each other and end side by side leave nothing open: from (20, 0.1, 0) to
/// (20, 0.4, 8) beside a wall 8 high the foot of the wall's corner lies 0.12 / sqrt(64.09) =
/// 0.0150 short of the leaning edge's end, which is level with that corner. Beside a wall 7.7 high
/// the same edge goes on past the corner: from its foot, (8 * 7.7 - 0.3 * 0.1) / sqrt(64.09) along,
/// 2.52 / sqrt(64.09) = 0.3148 are open. The same whichever way the leaning edge is drawn and
/// whichever wall is first.
#[test]
#[allow(clippy::disallowed_methods)] // the leaning edge's length, not ops computing geometry
fn edges_that_lean_and_end_side_by_side_leave_nothing_open() {
    let length = 64.09_f64.sqrt();
    let (bottom, top) = ([20.0, 0.1, 0.0], [20.0, 0.4, 8.0]);
    for line in [[bottom, top], [top, bottom]] {
        let leaning = skinned_from(line, [12.0, 0.0, 0.0]);
        for (height, open) in [(8.0, None), (7.7, Some(2.52 / length))] {
            let upright = wall(height, [0.0, 0.0], [20.0, 0.0]);
            for (at, r) in [
                (1, between(&upright, &leaning)),
                (0, between(&leaning, &upright)),
            ] {
                assert_eq!(r.seams.len(), 1, "{height}, {line:?}: {r:?}");
                let found = open_lengths(&r);
                let as_expected = match open {
                    None => found.is_empty(),
                    Some(l) => {
                        found.len() == 1 && (found[0] - l).abs() <= 1e-9 && r.open[0].sheet == at
                    }
                };
                assert!(as_expected, "{height}, {line:?}: {r:?}");
            }
        }
    }
}

/// The parts of a curved edge beside the other's end are measured on the curve, not on its tangent
/// (solidcraft#40234). Beside an edge from (0, 0.49) to p = (0, 1), arcs from y = 0.49 up, whose foot
/// `q` of p has p - q along (-2, 1), towards their centre or from it, so that their tangent there
/// leans by atan(1 / 2):
/// - of radius 3.2 through q = (0.4, 0.8), turning up: to y = 1 it is
///   `3.2 (atan(1 / 2) - asin((c_y - 1) / 3.2))` = 0.2200 long, less than the 0.2236 of the tangent.
///   Trimmed at y = 1.002, all it has past q is 0.2222, shorter than the tangent's part, and it goes
///   0.0022 past p, more than a micron: open. Trimmed level with p, it is not.
/// - of radius 1 through q = (0.3, 0.85), turning away: to y = 1 it is
///   `asin(1 - c_y) - atan(1 / 2)` = 0.1764 long, 0.0087 more than the tangent. Trimmed level with p
///   nothing is open; trimmed at y = 1.002, the piece past q is.
///
/// The same whichever sheet is first.
#[test]
#[allow(clippy::disallowed_methods)] // the arcs' angles, not ops computing geometry
fn a_curved_edge_is_open_where_it_goes_past_the_others_end() {
    let straight = skinned_from([[0.0, 0.49, 0.0], [0.0, 1.0, 0.0]], [0.0, 0.0, -5.0]);
    let lean = 0.5_f64.atan();
    for (name, q, r, side) in [
        ("up", [0.4, 0.8], 3.2, -1.0),
        ("away", [0.3, 0.85], 1.0, 1.0),
    ] {
        let to_centre = side * r / 5.0_f64.sqrt();
        let c = [q[0] + 2.0 * to_centre, q[1] - to_centre];
        // the angle about the centre at `y`: to the right of a centre on the left, else to its left
        let angle = |y: f64| {
            let a = ((y - c[1]) / r).asin();
            if side < 0.0 {
                a
            } else {
                std::f64::consts::PI - a
            }
        };
        for (top, is_open) in [(1.0, false), (1.002, true)] {
            let (a, b) = (angle(0.49), angle(top));
            let curved = ruled(5.0, |z| Curve::Arc {
                center: [c[0], c[1], z],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r,
                start: a.min(b),
                end: a.max(b),
            });
            let past = r * (((top - c[1]) / r).asin() + side * -lean).abs();
            for (at, result) in [
                (1, between(&straight, &curved)),
                (0, between(&curved, &straight)),
            ] {
                assert_eq!(result.seams.len(), 1, "{name}, {top}: {result:?}");
                let found = open_lengths(&result);
                let as_expected = if is_open {
                    found.len() == 1
                        && (found[0] - past).abs() <= 1e-9
                        && result.open[0].sheet == at
                } else {
                    found.is_empty()
                };
                assert!(as_expected, "{name}, {top}, {past}: {result:?}");
            }
        }
    }
}

/// The caller's limit counts the stations taken, 9 for each seam and each open piece: a wall 8
/// high beside one 5 high is one seam and one open piece, 18, however many edges there are. One
/// fewer allowed is refused, with a kind of its own, at the open piece as at the seam.
#[test]
fn a_limit_on_the_stations_counts_seams_and_open_pieces() {
    let first = wall(8.0, [0.0, 0.0], [20.0, 0.0]);
    let second = wall(5.0, [20.0, 0.0], [32.0, 0.0]);
    let both = [(&first.0, &first.1), (&second.0, &second.1)];
    let within = |most| sheet_seams_along(&both, &[], 0.5, 9, most, tolerances());
    let r = within(18).unwrap();
    assert!(is_one_seam_with(&r, 5.0, &[3.0]), "{r:?}");
    for most in [17, 8, 0] {
        let refused = within(most).unwrap_err();
        assert!(
            matches!(&refused, Error::Declined { kind, .. } if *kind == TOO_MANY_STATIONS),
            "{most}: {refused:?}"
        );
    }
}

/// The sheet the line `line` sweeps along `by`.
fn skinned_from(line: [[f64; 3]; 2], by: [f64; 3]) -> (Body, Order) {
    let at = |t: f64| {
        let [start, end] = line.map(|p| std::array::from_fn(|i| p[i] + t * by[i]));
        vec![Curve::Line { start, end }]
    };
    let body = loft(&[at(0.0), at(1.0)], 1, false).unwrap();
    let (_, order) = body.to_record().unwrap();
    (body, order)
}

/// Only the edges named are looked at: the two along the seam give the seam; one of the first
/// wall's outline has no partner and is open over its whole length; an edge that is not a
/// boundary edge, and lists for another number of sheets, are refused.
#[test]
fn named_edges_are_measured_alone_and_open_where_they_meet_nothing() {
    let first = wall(8.0, [0.0, 0.0], [20.0, 0.0]);
    let second = wall(5.0, [20.0, 0.0], [32.0, 0.0]);
    let both = [(&first.0, &first.1), (&second.0, &second.1)];
    let [a, b] = between(&first, &second).seams[0].edges;
    let named =
        |edges: &[&[usize]]| sheet_seams_along(&both, edges, 0.5, 9, usize::MAX, tolerances());
    let r = named(&[&[a], &[b]]).unwrap();
    assert_eq!((r.seams.len(), r.open.len(), r.alone), (1, 1, 0), "{r:?}");
    let other = (0..4).find(|e| *e != a).unwrap();
    let r = named(&[&[other], &[b]]).unwrap();
    assert!(r.seams.is_empty(), "{r:?}");
    let lengths: Vec<f64> = r.open.iter().map(|o| o.length_mm).collect();
    assert_eq!(r.open.len(), 2, "both whole edges: {r:?}");
    assert!(r.open.iter().all(|o| o.along == [0.0, 1.0]), "{r:?}");
    assert!((lengths[1] - 5.0).abs() <= 1e-9, "{r:?}");
    for bad in [&[&[4_usize][..], &[b][..]][..], &[&[a][..]][..]] {
        assert_eq!(named(bad).unwrap_err(), Error::Argument, "{bad:?}");
    }
}

/// Hostile input is refused: a zone or a tolerance not finite and positive, a station count
/// out of range, fewer than two sheets, a sheet given twice.
#[test]
fn hostile_sheet_seam_input_is_refused() {
    let a = skinned([0.0, 10.0], &[(-20.0, 0.0), (-10.0, 0.0), (0.0, 0.0)]);
    let b = skinned([0.0, 10.0], &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]);
    let both = [(&a.0, &a.1), (&b.0, &b.1)];
    for zone in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            sheet_seams(&both, zone, 9, tolerances()).unwrap_err(),
            Error::Argument,
            "{zone}"
        );
    }
    for stations in [0, 2, 258, usize::MAX] {
        assert_eq!(
            sheet_seams(&both, ZONE, stations, tolerances()).unwrap_err(),
            Error::Argument
        );
    }
    let mut bad = tolerances();
    bad.curvature_per_mm = f64::NAN;
    assert_eq!(
        sheet_seams(&both, ZONE, 9, bad).unwrap_err(),
        Error::Argument
    );
    bad = tolerances();
    bad.gap_mm = -1.0;
    assert_eq!(
        sheet_seams(&both, ZONE, 9, bad).unwrap_err(),
        Error::Argument
    );
    assert_eq!(
        sheet_seams(&both[..1], ZONE, 9, tolerances()).unwrap_err(),
        Error::Argument
    );
    assert_eq!(
        sheet_seams(&[], ZONE, 9, tolerances()).unwrap_err(),
        Error::Argument
    );
    assert_eq!(
        sheet_seams(&[(&a.0, &a.1), (&a.0, &a.1)], ZONE, 9, tolerances()).unwrap_err(),
        Error::Argument
    );
    // an order of another body: an answer or a refusal, never a panic
    let boxed = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let (_, box_order) = boxed.to_record().unwrap();
    let _ = sheet_seams(&[(&a.0, &box_order), (&b.0, &b.1)], ZONE, 9, tolerances());
}
