//! The stitch and merge family on boxes.
#![allow(clippy::unwrap_used)]

use solidcore_ops::boolean::union_all;
use solidcore_ops::stitch::{gather, open_edges, sew, stitch};
use solidcore_ops::sweep::{extrude, planar_faces, Curve, DraftCorner};
use solidcore_ops::{make_box, session, Body, Error};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

#[test]
fn a_closed_box_stitches_to_itself_closed() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let (s, closed) = stitch(b, 1e-6).unwrap();
    assert!(closed);
    assert_eq!(s.counts().unwrap(), [6, 12, 8]);
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        assert_eq!(stitch(b, t).unwrap_err(), Error::Argument, "{t}");
    }
}

/// The planar sheet bounded by the closed polygon through `corners`.
fn sheet(corners: &[[f64; 3]]) -> Body {
    let next = corners.iter().cycle().skip(1);
    let sides: Vec<Curve> = corners
        .iter()
        .zip(next)
        .map(|(&start, &end)| Curve::Line { start, end })
        .collect();
    planar_faces(&sides).unwrap()
}

/// The square of side `side` in z = 0 whose lower x is `x0`.
fn square(x0: f64, side: f64) -> Body {
    let x1 = x0 + side;
    sheet(&[
        [x0, 0.0, 0.0],
        [x1, 0.0, 0.0],
        [x1, side, 0.0],
        [x0, side, 0.0],
    ])
}

/// The record edges of `body` one face uses once, from its record (each edge's uses), and the
/// record edges whose both ends have x in `[lo, hi]`.
fn record_edges(body: &Body, lo: f64, hi: f64) -> (Vec<usize>, Vec<usize>) {
    let (rec, _) = body.to_record().unwrap();
    let x = |v: u32| rec.vertices.get(v as usize).unwrap().point[0];
    let edges = rec.edges.iter().enumerate();
    let one_use = edges
        .clone()
        .filter(|(_, e)| e.uses.len() == 1)
        .map(|(i, _)| i)
        .collect();
    let across = edges
        .filter(|(_, e)| e.vertices.iter().all(|&v| (lo..=hi).contains(&x(v))))
        .map(|(i, _)| i)
        .collect();
    (one_use, across)
}

#[test]
fn two_squares_sharing_an_edge_sew_into_one_open_sheet() {
    all_fixes();
    let (a, b) = (square(0.0, 1.0), square(1.0, 1.0));
    let gathered = gather(&[&a, &b]).unwrap();
    assert_eq!(gathered.counts().unwrap()[..2], [2, 8]);
    assert_eq!(open_edges(&gathered).unwrap(), (0..8).collect::<Vec<_>>());
    let sewn = sew(&[&a, &b], 1e-6).unwrap();
    assert!(!sewn.closed);
    assert_eq!(sewn.body.counts().unwrap()[..2], [2, 7]);
    let (one_use, shared) = record_edges(&sewn.body, 1.0, 1.0);
    assert_eq!(sewn.open_edges.len(), 6);
    assert_eq!(sewn.open_edges, one_use);
    assert_eq!(shared.len(), 1);
    assert!(shared.iter().all(|e| !sewn.open_edges.contains(e)));
    // the inputs are unchanged, and a body given twice is taken once
    assert_eq!(a.counts().unwrap()[..2], [1, 4]);
    assert_eq!(gather(&[&a, &a]).unwrap().counts().unwrap()[..2], [1, 4]);
    assert_eq!(gather(&[]).unwrap_err(), Error::Argument);
}

/// Identify sheets by their outer corners, independent of record order. Record
/// each shared stretch with the sheet traversing it upwards first. This also
/// catches flipping the entire result when the orientation vote ties.
fn directed_seams(body: &Body, levels: &[f64], outer: &[(f64, f64)]) -> Vec<(usize, usize, usize)> {
    let (record, _) = body.to_record().unwrap();
    let point = |v: u32| record.vertices.get(v as usize).unwrap().point;
    let mut sheet = std::collections::BTreeMap::new();
    for edge in &record.edges {
        for v in edge.vertices {
            let [x, y, _] = point(v);
            // Extruding an oblique line can round its far endpoint.
            if let Some(id) = outer
                .iter()
                .position(|&(u, v)| (x - u).abs() < 1e-9 && (y - v).abs() < 1e-9)
            {
                sheet.insert(edge.uses.first().unwrap().face, id);
            }
        }
    }
    assert_eq!(sheet.len(), outer.len(), "{sheet:?}");
    let mut seams = Vec::new();
    for edge in &record.edges {
        if let [a, b] = edge.uses.as_slice() {
            assert_ne!(a.upper, b.upper);
            let [z0, z1] = edge.vertices.map(|v| {
                let [x, y, z] = point(v);
                assert_eq!([x, y], [0., 0.]);
                z
            });
            let span = levels
                .iter()
                .zip(levels.iter().skip(1))
                .position(|(&lo, &hi)| {
                    (z0.min(z1) - lo).abs() < 1e-9 && (z0.max(z1) - hi).abs() < 1e-9
                })
                .unwrap();
            let (up, down) = if a.upper == (z0 > z1) { (a, b) } else { (b, a) };
            seams.push((
                span,
                *sheet.get(&up.face).unwrap(),
                *sheet.get(&down.face).unwrap(),
            ));
        }
    }
    seams.sort_unstable();
    seams
}

/// The sheets run along +x, +y, -x, -y. Each split on the axis needs one
/// edge per pair of sheets plus one for an unpaired sheet. On the first
/// example that gives 2 + 2 + 1 + 1 edges, plus three outer edges per sheet.
/// The five axis vertices and the eight outer corners make thirteen.
#[test]
fn four_sheets_on_one_line_sew_in_every_order() {
    all_fixes();
    let outer = [(30., 0.), (0., 30.), (-30., 0.), (0., -30.)];
    let common = &[0., 11., 14., 20., 24.][..];
    for (starts, heights, counts, area, levels) in [
        ([0.; 4], [20., 14., 24., 11.], [4, 18, 13], 2070., common),
        ([0.; 4], [24., 20., 14., 11.], [4, 18, 13], 2070., common),
        // Both ends of the common line impose a pair (A-D and B-D).
        (
            [0., 10., 5., 0.],
            [20., 20., 20., 30.],
            [4, 20, 14],
            2700.,
            &[0., 5., 10., 20., 25., 30.],
        ),
    ] {
        let sheets = std::array::from_fn::<_, 4, _>(|i| {
            let (x, y) = outer[i];
            let z = starts[i];
            extrude(
                &[Curve::Line {
                    start: [0., 0., z],
                    end: [x, y, z],
                }],
                [0., 0., 1.],
                heights[i],
                0.,
                DraftCorner::Curvature,
                false,
            )
            .unwrap()
        });
        // Rotate each sheet into first place, then each remaining sheet
        // into second place, then take both orders of the last two.
        let mut order = [0, 1, 2, 3];
        let mut reference = None;
        for _ in 0..4 {
            for _ in 0..3 {
                for _ in 0..2 {
                    let sewn = sew(&order.map(|i| &sheets[i]), 1e-6).unwrap();
                    let body = sewn.body;
                    assert!(!sewn.closed);
                    assert_eq!(body.counts().unwrap(), counts, "{order:?}");
                    let measured = body.area(1e-9).unwrap();
                    assert!((measured - area).abs() < 1e-9, "{order:?}: {measured}");
                    let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
                    assert!(check.is_valid(), "{order:?}: {}", check.text);

                    let seams = directed_seams(&body, levels, &outer);
                    assert_eq!(seams.len(), if levels.len() == 5 { 4 } else { 6 });
                    assert_eq!(reference.get_or_insert_with(|| seams.clone()), &seams);
                    order.swap(2, 3);
                }
                order[1..].rotate_left(1);
            }
            order.rotate_left(1);
        }
    }
}

/// B and D both join E at the ends. They therefore traverse the axis
/// alike. On [3, 4] C must oppose them, forcing A to oppose E on [1, 2].
#[test]
fn stitch_preserves_both_even_fans_in_every_order() {
    all_fixes();
    let outer = [
        (30., 0.),
        (10., 30.),
        (-30., 20.),
        (-30., -20.),
        (10., -30.),
    ];
    let sheets = std::array::from_fn::<_, 5, _>(|i| {
        let (x, y) = outer[i];
        let (lo, hi) = [(1., 3.), (0., 4.), (1., 4.), (2., 5.), (0., 5.)][i];
        extrude(
            &[Curve::Line {
                start: [0., 0., lo],
                end: [x, y, lo],
            }],
            [0., 0., 1.],
            hi - lo,
            0.,
            DraftCorner::Curvature,
            false,
        )
        .unwrap()
    });
    let mut reference = None;
    let mut order = [0, 1, 2, 3, 4];
    for _ in 0..5 {
        for _ in 0..4 {
            for _ in 0..3 {
                for _ in 0..2 {
                    let sewn = sew(&order.map(|i| &sheets[i]), 1e-6).unwrap();
                    let body = sewn.body;
                    assert!(!sewn.closed);
                    let seams = directed_seams(&body, &[0., 1., 2., 3., 4., 5.], &outer);
                    let spans: Vec<_> = seams.iter().map(|s| s.0).collect();
                    assert_eq!(spans, [0, 1, 1, 2, 2, 3, 3, 4], "{order:?}: {seams:?}");
                    assert_eq!(reference.get_or_insert_with(|| seams.clone()), &seams);
                    let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
                    assert!(check.is_valid(), "{order:?}: {}", check.text);
                    order.swap(3, 4);
                }
                order[2..].rotate_left(1);
            }
            order[1..].rotate_left(1);
        }
        order.rotate_left(1);
    }
}

/// Coupled four-sheet fans with tied sheet degrees and interleaved discovery fans produce
/// identical seam pairings regardless of input body order or sheet extrusion direction.
#[test]
fn coupled_fans_keep_identical_seams_across_vertex_orders() {
    all_fixes();
    let outer = [
        (30., 0.),
        (10., 30.),
        (-30., 20.),
        (-30., -20.),
        (10., -30.),
        (30., -10.),
    ];
    // Six sheets across three stretches [0,1], [1,2], [2,3]:
    // F0 = [0,1]: {0, 1, 2, 3}
    // F1 = [1,2]: {0, 2, 4, 5}
    // F2 = [2,3]: {1, 3, 4, 5}
    // Every sheet participates in two four-sheet fans (equal degree 2), with interleaved discovery.
    let intervals = [
        (0., 2., 1.),
        (0., 1., -1.),
        (0., 2., -1.),
        (0., 1., 1.),
        (1., 3., 1.),
        (1., 3., -1.),
    ];
    let sheets = std::array::from_fn::<_, 6, _>(|i| {
        let (x, y) = outer[i];
        let (lo, hi, dir) = intervals[i];
        let z0 = if dir > 0. { lo } else { hi };
        extrude(
            &[Curve::Line {
                start: [0., 0., z0],
                end: [x, y, z0],
            }],
            [0., 0., dir],
            hi - lo,
            0.,
            DraftCorner::Curvature,
            false,
        )
        .unwrap()
    });
    let orders = [
        [0, 1, 2, 3, 4, 5],
        [5, 4, 3, 2, 1, 0],
        [4, 0, 5, 2, 1, 3],
        [3, 5, 1, 4, 2, 0],
        [2, 4, 0, 5, 3, 1],
    ];
    let mut reference = None;
    for order in orders {
        let sewn = sew(&order.map(|i| &sheets[i]), 1e-6).unwrap();
        let body = sewn.body;
        let seams = directed_seams(&body, &[0., 1., 2., 3.], &outer);
        assert_eq!(
            reference.get_or_insert_with(|| seams.clone()),
            &seams,
            "{order:?}"
        );
        let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{order:?}: {}", check.text);
    }
}

#[test]
fn a_boxs_six_faces_as_six_sheets_sew_closed() {
    all_fixes();
    let p = |x: f64, y: f64, z: f64| [x, y, z];
    let faces = [
        sheet(&[p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)]),
        sheet(&[p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)]),
        sheet(&[p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)]),
        sheet(&[p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)]),
        sheet(&[p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)]),
        sheet(&[p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)]),
    ];
    let refs: Vec<&Body> = faces.iter().collect();
    let sewn = sew(&refs, 1e-6).unwrap();
    assert!(sewn.closed);
    assert!(sewn.open_edges.is_empty());
    assert_eq!(sewn.body.counts().unwrap(), [6, 12, 8]);
    assert!((sewn.body.volume(1e-6).unwrap() - 1.0).abs() < 1e-9);
}

fn box_sheets([x, y, z]: [f64; 3], [u, v, w]: [f64; 3]) -> Vec<Body> {
    let panel = |start, end, direction, height| {
        extrude(
            &[Curve::Line { start, end }],
            direction,
            height,
            0.,
            DraftCorner::Curvature,
            false,
        )
        .unwrap()
    };
    let up = [0., 0., 1.];
    let back = [0., 1., 0.];
    vec![
        panel([x, y, z], [u, y, z], up, w - z),
        panel([x, v, z], [u, v, z], up, w - z),
        panel([x, y, z], [x, v, z], up, w - z),
        panel([u, y, z], [u, v, z], up, w - z),
        panel([x, y, z], [u, y, z], back, v - y),
        panel([x, y, w], [u, y, w], back, v - y),
    ]
}

fn check_touching_boxes(boxes: &[Vec<Body>], volumes: &[f64], total: f64) {
    use solidcore_ops::check::CheckLevel;

    let grouped: Vec<_> = boxes.iter().flatten().collect();
    let reversed: Vec<_> = boxes.iter().rev().flatten().collect();
    let mixed: Vec<_> = [4, 1, 3, 5, 0, 2]
        .into_iter()
        .flat_map(|i| boxes.iter().map(move |faces| faces.get(i).unwrap()))
        .collect();
    for (order, faces) in [
        ("grouped", grouped),
        ("reversed", reversed),
        ("mixed", mixed),
    ] {
        let sewn = sew(&faces, 1e-6).unwrap();
        assert!(sewn.closed && sewn.open_edges.is_empty(), "{order}");
        let body = sewn.body;
        let measured = body.volume(1e-9).unwrap();
        assert!((measured - total).abs() < 1e-9, "{order}: {measured}");
        assert_eq!(body.solid_count().unwrap(), boxes.len(), "{order}");
        let check = body.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{order}: {}", check.text);

        // Export must keep each box as a separate, outward material region.
        let (record, _) = body.to_record().unwrap();
        let mut parts = Vec::new();
        for r in record.material_regions() {
            let part = record.part(&[r]).unwrap();
            let (solid, _) = Body::from_record(&part.brep, false).unwrap();
            solid.check_solid().unwrap();
            parts.push(solid.volume(1e-9).unwrap());
        }
        parts.sort_by(f64::total_cmp);
        assert_eq!(parts.len(), volumes.len(), "{order}");
        for (actual, expected) in parts.iter().zip(volumes) {
            assert!((actual - expected).abs() < 1e-9, "{order}: {parts:?}");
        }
    }
}

#[test]
fn touching_boxes_share_the_bottom_of_an_edge() {
    all_fixes();
    let a = box_sheets([0.; 3], [22., 22., 24.]);
    let b = box_sheets([-25., -13., 0.], [0., 0., 14.]);
    check_touching_boxes(&[a, b], &[4550., 11616.], 16166.);
}

#[test]
fn touching_boxes_overlap_only_from_five_to_nine() {
    all_fixes();
    let a = box_sheets([0.; 3], [8., 14., 9.]);
    let b = box_sheets([-13., -10., 5.], [0., 0., 29.]);
    check_touching_boxes(&[a, b], &[1008., 3120.], 4128.);
}

#[test]
fn touching_boxes_share_an_unsplit_edge() {
    all_fixes();
    let a = box_sheets([0.; 3], [8., 14., 9.]);
    let b = box_sheets([-13., -10., 0.], [0., 0., 9.]);
    check_touching_boxes(&[a, b], &[1008., 1170.], 2178.);
}

/// Two disjoint boxes touch the same edge of the tall box on separate stretches.
#[test]
fn three_touching_boxes_on_one_edge() {
    all_fixes();
    let a = box_sheets([0.; 3], [22., 22., 24.]);
    let b = box_sheets([-25., -13., 0.], [0., 0., 14.]);
    let c = box_sheets([-8., -14., 15.], [0., 0., 24.]);
    check_touching_boxes(&[a, b, c], &[1008., 4550., 11616.], 17174.);
}

/// Entity tolerances describe uncertainty, not permission to close a wider gap.
#[test]
fn a_lifted_cube_lid_sews_only_within_the_requested_tolerance() {
    all_fixes();
    for gap in [1e-5, 2e-5, 5e-5] {
        let (o, t, z) = (0.0, 1.0, 1.0 + gap);
        let faces = [
            sheet(&[[o, o, o], [o, t, o], [t, t, o], [t, o, o]]),
            sheet(&[[o, o, z], [t, o, z], [t, t, z], [o, t, z]]),
            sheet(&[[o, o, o], [t, o, o], [t, o, t], [o, o, t]]),
            sheet(&[[o, t, o], [o, t, t], [t, t, t], [t, t, o]]),
            sheet(&[[o, o, o], [o, o, t], [o, t, t], [o, t, o]]),
            sheet(&[[t, o, o], [t, t, o], [t, t, t], [t, o, t]]),
        ];
        let refs: Vec<&Body> = faces.iter().collect();
        for tolerance in [1e-4, 1e-6, 1e-9] {
            let gathered = gather(&refs).unwrap();
            let (body, closed) =
                solidcore_ops::stitch::stitch_at_requested_tolerance(gathered, tolerance).unwrap();
            let sewn = solidcore_ops::stitch::Sewn {
                open_edges: open_edges(&body).unwrap(),
                body,
                closed,
            };
            let joins = gap < tolerance;
            assert_eq!(sewn.closed, joins, "gap {gap}, tolerance {tolerance}");
            assert_eq!(sewn.open_edges.len(), if joins { 0 } else { 8 });
            assert_eq!(
                sewn.body.counts().unwrap(),
                if joins { [6, 12, 8] } else { [6, 16, 12] },
                "gap {gap}, tolerance {tolerance}"
            );
        }
    }
}

/// Squares of side 10 with a gap of 0.5 between them: a tolerance a fifth of the gap sews
/// nothing; one twice the gap, a tenth of the side, sews the two edges across the gap into one.
#[test]
fn sheets_half_apart_sew_only_at_a_tolerance_past_the_gap() {
    all_fixes();
    let (side, gap) = (10.0, 0.5);
    let (a, b) = (square(0.0, side), square(side + gap, side));
    let apart = sew(&[&a, &b], gap / 5.0).unwrap();
    assert!(!apart.closed);
    assert_eq!(apart.body.counts().unwrap()[..2], [2, 8]);
    assert_eq!(apart.open_edges, (0..8).collect::<Vec<_>>());
    assert_eq!(apart.open_edges, record_edges(&apart.body, 0.0, 0.0).0);
    let joined = sew(&[&a, &b], 2.0 * gap).unwrap();
    assert!(!joined.closed);
    assert_eq!(joined.body.counts().unwrap()[..2], [2, 7]);
    let (one_use, across) = record_edges(&joined.body, side, side + gap);
    assert_eq!(joined.open_edges.len(), 6);
    assert_eq!(joined.open_edges, one_use);
    assert_eq!(across.len(), 1);
    assert!(across.iter().all(|e| !joined.open_edges.contains(e)));
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(sew(&[&a, &b], t).unwrap_err(), Error::Argument, "{t}");
    }
}

/// A square tube capped at both ends by a union of the three sheets arrives closed but with
/// no material; stitched, the space it encloses is the solid, as for the box from `make_box`.
#[test]
fn a_tube_closed_by_a_union_of_caps_stitches_to_a_solid() {
    all_fixes();
    let at = |z: f64| -> Vec<Curve> {
        let p = [[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]];
        (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect()
    };
    let tube = extrude(
        &at(0.0),
        [0.0, 0.0, 1.0],
        1.0,
        0.0,
        DraftCorner::Curvature,
        false,
    )
    .unwrap();
    let caps = [
        planar_faces(&at(0.0)).unwrap(),
        planar_faces(&at(1.0)).unwrap(),
    ];
    let [bottom, top] = caps;
    let merged = union_all(vec![tube, bottom, top]).unwrap();
    let (s, closed) = stitch(merged, 1e-6).unwrap();
    assert!(closed);
    assert_eq!(s.counts().unwrap(), [6, 12, 8]);
    let v = s.volume(1e-6).unwrap();
    assert!(v > 0.0 && (v - 1.0).abs() < 1e-9, "{v}");
    let made = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    assert!((made.volume(1e-6).unwrap() - v).abs() < 1e-9);
}

/// Sheets sewn across a gap near the stitch tolerance (#17295: `surface.stitch` at 0.05 and
/// 0.1), a body at the default tolerance of 1e-5 (a limit of 0.01): the seam edge carries about
/// the gap, which is past 1000 times the body's tolerance, and the check refused it (`SmBrep`
/// Test #59, "Edge tolerance relative to brep tolerance"). The sewn body's tolerance is raised
/// to cover its widest edge's, and the check, as a stitch is held to it, finds the body valid.
#[test]
fn sheets_sewn_across_a_wide_gap_pass_the_check_on_their_edge_tolerances() {
    all_fixes();
    let side = 2.0;
    for tol in [0.02, 0.05, 0.1] {
        let gap = 0.95 * tol;
        let (a, b) = (square(0.0, side), square(side + gap, side));
        let sewn = sew(&[&a, &b], tol).unwrap();
        assert_eq!(sewn.body.counts().unwrap()[..2], [2, 7], "tolerance {tol}");
        let check = sewn
            .body
            .check_scoped(
                solidcore_ops::check::CheckLevel::All,
                solidcore_ops::check::ValidityScope::Stitched,
            )
            .unwrap();
        assert!(check.is_valid(), "tolerance {tol}: {check}");
        let (before, after) = (a.tolerance().unwrap(), sewn.body.tolerance().unwrap());
        if tol > 0.04 {
            assert!(after > before, "tolerance {tol}: {before} -> {after}");
        } else {
            assert!(after >= before, "tolerance {tol}: {before} -> {after}");
        }
    }
}

/// The unit square [x0, x0 + 1] x [0, 1] in z = 0 as the plane trimmed by its model-space sides
/// (`trim_surface_with_3d_curves`), a sheet whose tolerance is that call's 0.01.
fn trimmed_square(x0: f64) -> Body {
    use solidcore::curve::curve::Curve as KernelCurve;
    use solidcore::curve::line::Line;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::vector2d::Vec2;
    use solidcore::math::{Point3, Vec3};
    use solidcore::surface::plane::Plane;
    use solidcore::surface::surface::Surface;
    let mut k = solidcore::Kernel::default();
    let domain = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
    let plane = Plane::new(
        Point3::new(0.0, 0.0, 0.0),
        Vec3::X,
        Vec3::Y,
        Vec2::new(1.0, 1.0),
        &domain,
    );
    let corners = [[x0, 0.0], [x0 + 1.0, 0.0], [x0 + 1.0, 1.0], [x0, 1.0]];
    let unit = Extent1d::from_min_max(0.0, 1.0);
    let at = |c: [f64; 2]| Point3::new(c[0], c[1], 0.0);
    let next = corners.iter().cycle().skip(1);
    let sides = corners
        .iter()
        .zip(next)
        .map(|(&from, &to)| {
            let line = Line::create_line_segment(3, at(from), at(to), Some(&unit));
            KernelCurve::from(line.unwrap())
        })
        .collect();
    let brep = solidcore::primitive::api_trim_ops::trim_surface_with_3d_curves(
        &mut k,
        Surface::from(plane),
        &[4],
        sides,
    )
    .unwrap();
    Body::from_kernel(brep)
}

/// #31023: a modelled unit square (tolerance 1e-5) and a trimmed one beside it (0.01) sew into
/// the same body, with the same face, edge and vertex tolerances, whichever comes first, and it
/// passes the check. With the trimmed sheet first the sewn body took its 0.01, which left the
/// modelled square's items far under it, and the check refused them (`SmBrep` Tests #6, #60,
/// #83).
#[test]
fn a_tight_and_a_loose_sheet_sew_the_same_in_either_order() {
    all_fixes();
    let (tight, loose) = (square(0.0, 1.0), trimmed_square(1.0));
    assert!(tight.tolerance().unwrap() < loose.tolerance().unwrap());
    // The sewn body's tolerance, and its faces', edges' and vertices' in order of size.
    let tolerances_of = |b: &Body| {
        let g = b.lock();
        let mut items: Vec<f64> = g.faces().iter().map(|(_, f)| f.tolerance).collect();
        items.extend(g.edges().iter().map(|(_, e)| e.tolerance));
        items.extend(g.vertices().iter().map(|(_, v)| v.tolerance));
        items.sort_by(f64::total_cmp);
        (g.tolerance(), items)
    };
    let mut tolerances = Vec::new();
    for (order, bodies) in [
        ("modelled first", [&tight, &loose]),
        ("trimmed first", [&loose, &tight]),
    ] {
        let sewn = sew(&bodies, 1e-6).unwrap();
        assert_eq!(sewn.body.counts().unwrap(), [2, 7, 6], "{order}");
        let check = sewn
            .body
            .check(solidcore_ops::check::CheckLevel::All)
            .unwrap();
        assert!(check.is_valid(), "{order}: {check}");
        tolerances.push(tolerances_of(&sewn.body));
    }
    assert_eq!(tolerances[0], tolerances[1]);
    assert!(tolerances[0].0 < 1e-4, "{tolerances:?}");
}
