//! The stitch and merge family on boxes.
#![allow(clippy::unwrap_used)]

use solidcore_ops::boolean::union_all;
use solidcore_ops::stitch::{gather, open_edges, sew, stitch, stitch_facing, SheetSide};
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
                stitch_facing(gathered, tolerance, true, SheetSide::MostFaces).unwrap();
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

/// The unit normal of the open sheet `body`'s front at `p`, read from the one face `p` lies on.
/// Both sides of a sheet's face are outside, so this is its upward face use's side, where its
/// surface's normal points.
fn front_at(body: &Body, p: [f64; 3]) -> [f64; 3] {
    let (_, order) = body.to_record().unwrap();
    let faces = body.counts().unwrap()[0];
    let normals: Vec<[f64; 3]> = (0..faces)
        .filter_map(|f| body.face_normal_at_point(&order, f, p).unwrap())
        .map(|n| n.value)
        .collect();
    assert_eq!(normals.len(), 1, "{p:?} lies on one face");
    *normals.first().unwrap()
}

/// The unit square in z = 0 over `[x0, x0 + 1] × [y0, y0 + 1]`, wound counter-clockwise seen
/// from +z when `ccw`, else clockwise: the two windings face opposite ways.
fn wound_square(x0: f64, y0: f64, ccw: bool) -> Body {
    let (x1, y1) = (x0 + 1.0, y0 + 1.0);
    let mut corners = vec![[x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]];
    if !ccw {
        corners.reverse();
    }
    sheet(&corners)
}

/// The z component of the front of the square [`wound_square`] makes, at its centre: +1 or -1.
fn square_side(body: &Body, x0: f64, y0: f64) -> f64 {
    let n = front_at(body, [x0 + 0.5, y0 + 0.5, 0.0]);
    assert!(n[0].abs() < 1e-12 && n[1].abs() < 1e-12 && (n[2].abs() - 1.0).abs() < 1e-12);
    n[2]
}

/// `bodies` gathered and sewn at 1e-6 into a sheet that stays open and faces as `side` says.
fn sewn_facing(bodies: &[&Body], side: SheetSide) -> Body {
    let (body, closed) = stitch_facing(gather(bodies).unwrap(), 1e-6, false, side).unwrap();
    assert!(!closed);
    body
}

/// An open sheet sewn from patches faces the way asked for: its first patch's, or most patches'.
/// Three unit squares in a row, the first wound one way and the other two the other way, sewn in
/// four orders, and two of them (a tie, which goes to the first). Every face of the sheet faces
/// that way, and [`sew`] faces it as most patches do.
#[test]
fn an_open_sheet_sewn_from_patches_faces_the_side_asked_for() {
    all_fixes();
    let a = wound_square(0.0, 0.0, true);
    let b = wound_square(1.0, 0.0, false);
    let c = wound_square(2.0, 0.0, false);
    let up = square_side(&a, 0.0, 0.0);
    assert_eq!(
        square_side(&b, 1.0, 0.0),
        -up,
        "the two windings face opposite ways"
    );
    assert_eq!(square_side(&c, 2.0, 0.0), -up);
    for (order, first, most) in [
        (vec![&a, &b, &c], up, -up),
        (vec![&a, &c, &b], up, -up),
        (vec![&b, &a, &c], -up, -up),
        (vec![&c, &b, &a], -up, -up),
        (vec![&a, &b], up, up),
        (vec![&b, &a], -up, -up),
    ] {
        for (sewn, want, how) in [
            (sewn_facing(&order, SheetSide::FirstFace), first, "first"),
            (sewn_facing(&order, SheetSide::MostFaces), most, "most"),
            (sew(&order, 1e-6).unwrap().body, most, "sew"),
        ] {
            assert_eq!(sewn.counts().unwrap()[0], order.len());
            for x0 in 0..order.len() {
                let x0 = x0 as f64;
                assert_eq!(
                    square_side(&sewn, x0, 0.0),
                    want,
                    "{how}: the square at x = {x0} of {}",
                    order.len()
                );
            }
        }
    }
}

/// The side asked for is the same with the tolerance as a hard pairing distance: three squares
/// gathered, first one wound one way and then two the other way.
#[test]
fn a_sheet_faces_the_side_asked_for_at_a_requested_tolerance_too() {
    all_fixes();
    let a = wound_square(0.0, 0.0, true);
    let b = wound_square(1.0, 0.0, false);
    let c = wound_square(2.0, 0.0, false);
    let up = square_side(&a, 0.0, 0.0);
    for (side, want) in [(SheetSide::FirstFace, up), (SheetSide::MostFaces, -up)] {
        let gathered = gather(&[&a, &b, &c]).unwrap();
        let (body, closed) = stitch_facing(gathered, 1e-6, true, side).unwrap();
        assert!(!closed);
        for x0 in [0.0, 1.0, 2.0] {
            assert_eq!(square_side(&body, x0, 0.0), want, "{side:?}, x = {x0}");
        }
    }
}

/// Two sheets that share no edge, sewn in one call to keep their first face's side, each face
/// the way their own first patch faces: the first row of three squares as its first (wound against the other two), the second
/// row, further along y, as its first (wound against the other two the other way).
#[test]
fn sheets_sewn_apart_in_one_call_each_face_their_own_first_patchs_way() {
    all_fixes();
    let row = |y0: f64, first_ccw: bool| {
        vec![
            wound_square(0.0, y0, first_ccw),
            wound_square(1.0, y0, !first_ccw),
            wound_square(2.0, y0, !first_ccw),
        ]
    };
    let (near, far) = (row(0.0, true), row(5.0, false));
    let up = square_side(&near[0], 0.0, 0.0);
    assert_eq!(square_side(&far[0], 0.0, 5.0), -up);
    let all: Vec<&Body> = near.iter().chain(far.iter()).collect();
    let sewn = sewn_facing(&all, SheetSide::FirstFace);
    assert_eq!(sewn.counts().unwrap()[0], 6);
    for x0 in [0.0, 1.0, 2.0] {
        assert_eq!(square_side(&sewn, x0, 0.0), up, "near row, x = {x0}");
        assert_eq!(square_side(&sewn, x0, 5.0), -up, "far row, x = {x0}");
    }
}

/// A sheet whose first patch is curved can keep that patch's side too: a quarter cylinder of radius 1
/// (its axis along y through (0, y, 1)) running up from the edge x = 0 of two unit squares in
/// z = 0, both wound against it (the cylinder meets the squares tangent, so it agrees with a
/// square where their normals at the shared edge are equal). The cylinder keeps its side and both
/// squares turn over.
#[test]
fn a_sheet_whose_first_patch_is_curved_faces_that_patchs_way() {
    use std::f64::consts::FRAC_PI_2;

    all_fixes();
    // the arc from (0, 0, 0), angle 0 along -z from the centre, a quarter turn about +y to
    // (-1, 0, 1)
    let arc = Curve::Arc {
        center: [0.0, 0.0, 1.0],
        axis: [0.0, 1.0, 0.0],
        reference: [0.0, 0.0, -1.0],
        radius: 1.0,
        start: 0.0,
        end: FRAC_PI_2,
    };
    let quarter = extrude(
        &[arc],
        [0.0, 1.0, 0.0],
        1.0,
        0.0,
        DraftCorner::Curvature,
        false,
    )
    .unwrap();
    // a point on the cylinder where the angle's cosine is 4/5 and its sine 3/5, and its normal
    // there: the radial direction (-sin, 0, -cos) one way or the other
    let (s, c) = (0.6, 0.8);
    let on = [-s, 0.5, 1.0 - c];
    let before = front_at(&quarter, on);
    let radial = [-s, 0.0, -c];
    let dot = before[0] * radial[0] + before[1] * radial[1] + before[2] * radial[2];
    assert!(
        (dot.abs() - 1.0).abs() < 1e-9,
        "the normal is radial: {before:?}"
    );
    // the cylinder's side at the shared edge, as a square's front's z component
    let side = -dot.signum();
    // both squares wound so that they face -side
    let ccw_side = square_side(&wound_square(0.0, 0.0, true), 0.0, 0.0);
    let against = ccw_side != side;
    let a = wound_square(0.0, 0.0, against);
    let b = wound_square(1.0, 0.0, against);
    assert_eq!(square_side(&a, 0.0, 0.0), -side);
    let sewn = sewn_facing(&[&quarter, &a, &b], SheetSide::FirstFace);
    assert_eq!(sewn.counts().unwrap()[0], 3);
    let after = front_at(&sewn, on);
    for i in 0..3 {
        assert!(
            (after[i] - before[i]).abs() < 1e-9,
            "the cylinder keeps its side: {after:?}"
        );
    }
    for x0 in [0.0, 1.0] {
        assert_eq!(square_side(&sewn, x0, 0.0), side, "the square at x = {x0}");
    }
}
