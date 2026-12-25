//! Stitch and merge on solids and sheets.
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

fn rim(angle: f64, z: f64, sense: f64) -> Curve {
    let start = sense * angle * std::f64::consts::TAU / 360.;
    Curve::Arc {
        center: [0., 0., z],
        axis: [0., 0., sense],
        reference: [1., 0., 0.],
        radius: 20.,
        start,
        end: start + std::f64::consts::TAU,
    }
}

fn tube(angle: f64, z: f64, sense: f64) -> Body {
    extrude(
        &[rim(angle, z, sense)],
        [0., 0., 1.],
        15.,
        0.,
        DraftCorner::Curvature,
        false,
    )
    .unwrap()
}

// Both ends on z = 0 pick out the rim, excluding the longitudinal seam of each wall.
// Each arc must belong to both faces and together they must cover one circumference.
fn check_rim(a: &Body, b: &Body, free_rims: usize, angle: f64) {
    let (body, closed) =
        solidcore_ops::stitch::stitch_at_requested_tolerance(gather(&[a, b]).unwrap(), 1e-5)
            .unwrap();
    assert!(!closed);
    let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{angle}: {check}");
    assert_eq!(open_edges(&body).unwrap().len(), free_rims, "{angle}");
    let (record, order) = body.to_record().unwrap();
    let on_rim = |&v: &u32| record.vertices.get(v as usize).unwrap().point[2].abs() < 1e-8;
    let mut length = 0.;
    for (i, edge) in record.edges.iter().enumerate() {
        if edge.vertices.iter().all(on_rim) {
            assert!(
                matches!(edge.uses.as_slice(), [a, b] if a.face != b.face),
                "{angle}: {edge:?}"
            );
            length += body.edge_length(&order, i, 1e-9).unwrap();
        }
    }
    assert!(
        (length - 20. * std::f64::consts::TAU).abs() < 1e-6,
        "{angle}: {length}"
    );
}

#[test]
fn circular_rim_stitches_at_every_seam_angle() {
    all_fixes();
    let disc = planar_faces(&[rim(0., 0., 1.)]).unwrap();
    for angle in (0..360).step_by(15).map(f64::from).chain([13.7, 271.23]) {
        for sense in [1., -1.] {
            check_rim(&disc, &tube(angle, 0., sense), 1, angle);
        }
    }
}

#[test]
fn circular_rim_stitches_between_tubes_and_at_a_loft_end() {
    all_fixes();
    let lower = tube(0., -15., 1.);
    let disc = planar_faces(&[rim(0., 0., 1.)]).unwrap();
    for angle in (0..360).step_by(15).map(f64::from).chain([226.3]) {
        check_rim(&lower, &tube(angle, 0., 1.), 2, angle);
        let sections = [vec![rim(angle, 0., 1.)], vec![rim(angle, 15., 1.)]];
        let (loft, _) = solidcore_ops::sweep::loft_sheet(&sections, 1).unwrap();
        check_rim(&disc, &loft, 1, angle);
    }
}
