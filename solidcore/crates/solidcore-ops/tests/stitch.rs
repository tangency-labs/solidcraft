//! Stitch and merge on solids and sheets.
#![allow(clippy::unwrap_used)]

use solidcore_ops::boolean::union_all;
use solidcore_ops::stitch::{
    edges_on_shared_edges, gather, open_edges, sew, stitch, stitch_sheets,
};
use solidcore_ops::stitch::{open_edges_on_each_other, stitch_two_sided};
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

/// Four unit squares on the z axis (out along x, y, -x and -y). Two sew into one edge there and
/// nothing lies along it; the third's edge stays open along it; the fourth pairs with the third
/// into a second edge along the first, and of those two one is listed, the later. An edge listed
/// lies on the axis, as does the one it is listed with, which two faces use.
#[test]
fn an_edge_along_a_shared_one_is_listed_once() {
    all_fixes();
    let out = |x: f64, y: f64| sheet(&[[0.0; 3], [x, y, 0.0], [x, y, 1.0], [0.0, 0.0, 1.0]]);
    let squares = [out(1.0, 0.0), out(0.0, 1.0), out(-1.0, 0.0), out(0.0, -1.0)];
    for (n, uses) in [(2, None), (3, Some(1)), (4, Some(2))] {
        let refs: Vec<&Body> = squares.iter().take(n).collect();
        let sewn = sew(&refs, 1e-6).unwrap().body;
        let (rec, order) = sewn.to_record().unwrap();
        let on = edges_on_shared_edges(&sewn, &order, 1e-6).unwrap();
        assert_eq!(on.len(), usize::from(uses.is_some()), "{n} squares: {on:?}");
        for e in on {
            let (edge, shared) = (&rec.edges[e.edge], &rec.edges[e.shared]);
            assert_eq!(
                (Some(edge.uses.len()), shared.uses.len()),
                (uses, 2),
                "{n} squares"
            );
            assert!(e.edge != e.shared && (edge.uses.len() == 1 || e.shared < e.edge));
            for &v in edge.vertices.iter().chain(&shared.vertices) {
                let [x, y, _] = rec.vertices[v as usize].point;
                assert!(x.abs().max(y.abs()) < 1e-9, "{n} squares: ({x}, {y})");
            }
        }
        for reach in [-1.0, f64::NAN, f64::INFINITY] {
            let refused = edges_on_shared_edges(&sewn, &order, reach).unwrap_err();
            assert_eq!(refused, Error::Argument, "{reach}");
        }
    }
}

/// Sheets gathered, not sewn, by the open edges that lie on each other. Three unit squares on the
/// z axis have an edge each there: three pairs, whichever comes first; two of them, one. A square
/// half a side up the axis shares only part of the line, and one a millimetre off it only at a reach
/// past that. Two faces with one chord, one straight there and one arched, have both ends in common
/// and nothing between. Sewn, the two squares have no open edge left there.
#[test]
fn open_edges_on_each_other_are_those_from_end_to_end() {
    all_fixes();
    let out = |x: f64, y: f64, x0: f64, up: f64| {
        let (a, b) = ([x0, 0.0, up], [x0, 0.0, up + 1.0]);
        sheet(&[a, [x0 + x, y, up], [x0 + x, y, up + 1.0], b])
    };
    let on_axis = [out(1.0, 0.0, 0.0, 0.0), out(0.0, 1.0, 0.0, 0.0)];
    let [first, second] = &on_axis;
    let third = out(-1.0, 0.0, 0.0, 0.0);
    let (up, off) = (out(-1.0, 0.0, 0.0, 0.5), out(-1.0, 0.0, -1e-3, 0.0));
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let arch = planar_faces(&[
        Curve::Arc {
            center: [0.0, 0.0, 0.5],
            axis: [0.0, 1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: 0.5,
            start: 0.0,
            end: std::f64::consts::PI,
        },
        line([0.0, 0.0, 1.0], [-2.0, 0.0, 3.0]),
        line([-2.0, 0.0, 3.0], [-2.0, 0.0, -2.0]),
        line([-2.0, 0.0, -2.0], [0.0; 3]),
    ])
    .unwrap();
    let count = |sheets: &[&Body], reach: f64| {
        let body = gather(sheets).unwrap();
        let (record, order) = body.to_record().unwrap();
        let pairs = open_edges_on_each_other(&body, &order, reach).unwrap();
        for [e, o] in &pairs {
            assert!(e < o);
            for v in [e, o].map(|e| record.edges[*e].vertices).concat() {
                let [x, y, _] = record.vertices[v as usize].point;
                assert!(x.abs().max(y.abs()) <= reach, "({x}, {y})");
            }
        }
        pairs.len()
    };
    for (what, sheets, reach, want) in [
        ("two", vec![first, second], 1e-6, 1),
        ("three", vec![first, second, &third], 1e-6, 3),
        ("half a side up", vec![first, &up], 1e-6, 0),
        ("beside, in reach", vec![first, &off], 1e-2, 1),
        ("beside, past it", vec![first, &off], 1e-4, 0),
        ("arched", vec![first, &arch], 1e-6, 0),
    ] {
        let turned: Vec<&Body> = sheets.iter().rev().copied().collect();
        assert_eq!(count(&sheets, reach), want, "{what}");
        assert_eq!(count(&turned, reach), want, "{what}, the other way round");
    }
    let sewn = sew(&[first, second], 1e-6).unwrap().body;
    let (_, order) = sewn.to_record().unwrap();
    let on = open_edges_on_each_other(&sewn, &order, 1e-6).unwrap();
    assert!(on.is_empty(), "{on:?}");
    for reach in [-1.0, f64::NAN, f64::INFINITY] {
        let refused = open_edges_on_each_other(&sewn, &order, reach).unwrap_err();
        assert_eq!(refused, Error::Argument, "{reach}");
    }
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

/// The four sheets of #38412 by name, each 50 long: the floors A (x -50..0) and `b` (x 0..50),
/// both y -50..0, the wall W1 on A's edge y = 0 and the wall W2 on the floors' seam x = 0, both
/// 20 tall.
fn floors_and_walls(b: Body) -> [(&'static str, Body); 4] {
    let l = 50.0;
    [
        (
            "A",
            sheet(&[[-l, -l, 0.], [0., -l, 0.], [0.; 3], [-l, 0., 0.]]),
        ),
        ("B", b),
        (
            "W1",
            sheet(&[[-l, 0., 0.], [0.; 3], [0., 0., 20.], [-l, 0., 20.]]),
        ),
        (
            "W2",
            sheet(&[[0., -l, 0.], [0.; 3], [0., 0., 20.], [0., -l, 20.]]),
        ),
    ]
}

/// The flat floor B of [`floors_and_walls`], in A's plane.
fn flat_floor() -> Body {
    sheet(&[[0., -50., 0.], [50., -50., 0.], [50., 0., 0.], [0., 0., 0.]])
}

/// What a sewing of [`floors_and_walls`] made: the pairs of sheets that share an edge, and
/// whether the floors A and B face up.
#[derive(Debug, PartialEq)]
struct Sewing {
    joined: Vec<[&'static str; 2]>,
    up: [bool; 2],
}

/// [`Sewing`] of `body`, from its record: a face is the sheet its corners' mean lies on, and its
/// side the way its boundary turns (the z of the boundary's area vector), turned over where its
/// shell uses it backward.
#[allow(clippy::indexing_slicing)]
fn sewing(body: &Body) -> Sewing {
    use solidcore_record::brep::{Loop, Shell};
    let (rec, _) = body.to_record().unwrap();
    let mut up = [None, None];
    let mut names = Vec::new();
    for (i, face) in rec.faces.iter().enumerate() {
        let edges = match &face.loops[0] {
            Loop::Edges { edges } => edges.as_slice(),
            Loop::Vertex { .. } => &[],
        };
        let corners: Vec<[f64; 3]> = edges
            .iter()
            .map(|e| {
                let start = rec.edges[e.edge as usize].vertices[usize::from(!e.forward)];
                rec.vertices[start as usize].point
            })
            .collect();
        assert_eq!(corners.len(), 4, "each sheet has four sides");
        let mean = |axis: usize| corners.iter().map(|c| c[axis]).sum::<f64>() / 4.0;
        let name = match (mean(0), mean(1)) {
            (x, _) if x > 1.0 => "B",
            (x, y) if x < -1.0 && y < -1.0 => "A",
            (x, _) if x < -1.0 => "W1",
            _ => "W2",
        };
        names.push(name);
        let next = corners.iter().cycle().skip(1);
        let turn: f64 = corners
            .iter()
            .zip(next)
            .map(|(p, q)| p[0] * q[1] - p[1] * q[0])
            .sum();
        let forward = rec.shells.iter().find_map(|s| match s {
            Shell::Faces { faces, .. } => faces
                .iter()
                .find(|f| f.face as usize == i)
                .map(|f| f.forward),
            _ => None,
        });
        let side = Some((turn > 0.0) == forward.unwrap());
        match name {
            "A" => up[0] = side,
            "B" => up[1] = side,
            _ => {}
        }
    }
    let mut joined: Vec<[&str; 2]> = rec
        .edges
        .iter()
        .filter(|e| e.uses.len() == 2)
        .map(|e| {
            let mut pair = [0, 1].map(|i| names[e.uses[i].face as usize]);
            pair.sort_unstable();
            pair
        })
        .collect();
    joined.sort_unstable();
    Sewing {
        joined,
        up: up.map(Option::unwrap),
    }
}

/// #38412: the floors A and B run on into each other across the seam x = 0 that W2 stands on, and
/// W1 stands on A alone. Three sheets end on the seam and an edge joins two, so the order the
/// four are given in settles which: each of the three is the one left beside in a third of the
/// 24 orders. Joined to W2 alone, B faces what W1 and W2 make of it: A up has W1 facing -y (into
/// the corner they make), W1 that way has W2 facing -x, and W2 that way has B, on its other side,
/// facing down. Those 8 orders are sewn again with A and B joined, and W2 on W1 only; the other
/// 16, the 8 with A and W2 joined among them, come out as [`stitch`] makes them, record for
/// record (its faces and edges in their order). Four sheets of four edges with three joined: 13
/// edges, 10 of them open.
#[test]
fn floors_on_both_sides_of_a_wall_face_one_way_in_every_order() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let (mut apart, mut on_a) = (0, 0);
    for code in 0..256_usize {
        let order = [code / 64, code / 16 % 4, code / 4 % 4, code % 4];
        if (0..4).any(|i| !order.contains(&i)) {
            continue;
        }
        let picked = order.map(|i| &sheets[i].1);
        let names = order.map(|i| sheets[i].0);
        let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
        let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
        assert!(!closed, "{names:?}");
        let (was, now) = (sewing(&plain), sewing(&made));
        assert_eq!(now.up[0], now.up[1], "{names:?}: {now:?}, was {was:?}");
        if was.up[0] == was.up[1] {
            let (was, now) = (plain.to_record().unwrap().0, made.to_record().unwrap().0);
            assert_eq!(now, was, "{names:?}: unchanged");
        } else {
            apart += 1;
            let joined = vec![["A", "W1"], ["B", "W2"], ["W1", "W2"]];
            assert_eq!(was.joined, joined, "{names:?}");
            let joined = vec![["A", "B"], ["A", "W1"], ["W1", "W2"]];
            assert_eq!(now.joined, joined, "{names:?}");
        }
        on_a += usize::from(now.joined.contains(&["A", "W2"]));
        assert_eq!(made.counts().unwrap()[..2], [4, 13], "{names:?}");
        assert_eq!(open_edges(&made).unwrap().len(), 10, "{names:?}");
        let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{names:?}: {check}");
        // the Sew command's own call joins the same sheets
        let gathered = gather(&picked).unwrap();
        let (asked, _) =
            solidcore_ops::stitch::stitch_sheets_at_requested_tolerance(gathered, 1e-6).unwrap();
        assert_eq!(sewing(&asked), now, "{names:?}");
        // and without joining them it sews as `stitch` does
        let gathered = gather(&picked).unwrap();
        let (asked, _) =
            solidcore_ops::stitch::stitch_at_requested_tolerance(gathered, 1e-6).unwrap();
        assert_eq!(sewing(&asked), was, "{names:?}");
    }
    assert_eq!((apart, on_a), (8, 8));
}

/// A solid box of side 20 apart from [`floors_and_walls`], at x 100..120.
fn box_beside() -> Body {
    make_box([100., 0., 0.], [20., 20., 20.]).unwrap()
}

/// [`Sewing`] of the floors in a body with boxes at x >= 100. A box face is left unnamed,
/// so its joins cannot be mistaken for the floors' joins. The area-vector and shell-use
/// calculation is the same as in [`sewing`].
#[allow(clippy::indexing_slicing)]
fn sewing_beside_boxes(body: &Body) -> Sewing {
    use solidcore_record::brep::{Loop, Shell};
    let (rec, _) = body.to_record().unwrap();
    let mut up = [None, None];
    let mut names = Vec::new();
    for (i, face) in rec.faces.iter().enumerate() {
        let edges = if let Loop::Edges { edges } = &face.loops[0] {
            edges.as_slice()
        } else {
            &[]
        };
        let corners: Vec<[f64; 3]> = edges
            .iter()
            .map(|e| {
                let start = rec.edges[e.edge as usize].vertices[usize::from(!e.forward)];
                rec.vertices[start as usize].point
            })
            .collect();
        assert_eq!(corners.len(), 4, "each face has four sides");
        let mean = |axis: usize| corners.iter().map(|c| c[axis]).sum::<f64>() / 4.0;
        if mean(0) >= 100.0 {
            names.push(None);
            continue;
        }
        let name = match (mean(0), mean(1)) {
            (x, _) if x > 1.0 => "B",
            (x, y) if x < -1.0 && y < -1.0 => "A",
            (x, _) if x < -1.0 => "W1",
            _ => "W2",
        };
        names.push(Some(name));
        let turn: f64 = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(p, q)| p[0] * q[1] - p[1] * q[0])
            .sum();
        let forward = rec
            .shells
            .iter()
            .find_map(|s| {
                if let Shell::Faces { faces, .. } = s {
                    faces
                        .iter()
                        .find(|f| f.face as usize == i)
                        .map(|f| f.forward)
                } else {
                    None
                }
            })
            .unwrap();
        let side = Some((turn > 0.0) == forward);
        match name {
            "A" => up[0] = side,
            "B" => up[1] = side,
            _ => {}
        }
    }
    let mut joined: Vec<[&str; 2]> = rec
        .edges
        .iter()
        .filter(|e| e.uses.len() == 2)
        .filter_map(|e| {
            let mut pair = [
                names[e.uses[0].face as usize]?,
                names[e.uses[1].face as usize]?,
            ];
            pair.sort_unstable();
            Some(pair)
        })
        .collect();
    joined.sort_unstable();
    Sewing {
        joined,
        up: up.map(Option::unwrap),
    }
}

/// Each bounded region's void flag and number of boundary faces, independent of region ids.
/// The record's first region is the outside, which is not marked as a bounded void.
fn bounded_spaces(body: &Body) -> Vec<(bool, usize)> {
    use solidcore_record::brep::Shell;
    let (rec, _) = body.to_record().unwrap();
    let mut spaces: Vec<_> = rec
        .regions
        .iter()
        .skip(1)
        .map(|r| {
            let faces: usize = r
                .shells
                .iter()
                .map(|&s| {
                    if let Shell::Faces { faces, .. } = rec.shells.get(s as usize).unwrap() {
                        faces.len()
                    } else {
                        0
                    }
                })
                .sum();
            (r.void, faces)
        })
        .collect();
    spaces.sort_unstable();
    spaces
}

/// #38412: the four sheets in the order that joined B to W2 alone, and a solid box picked in
/// each of the five places. A and B are joined as without the box, both up. Four sheets of
/// four edges with three joins give 13 edges, 10 open; the box adds 6 faces and 12 closed edges:
/// 10 faces, 25 edges. Its one bounded material region still has six faces and volume 20³ = 8000.
#[test]
fn floors_beside_a_solid_box_face_one_way() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let solid = box_beside();
    for at in 0..=4 {
        let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
        picked.insert(at, &solid);
        let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
        let was = sewing_beside_boxes(&plain);
        assert_ne!(was.up[0], was.up[1], "{at}: {was:?}");
        for requested in [false, true] {
            let gathered = gather(&picked).unwrap();
            let (made, closed) = if requested {
                solidcore_ops::stitch::stitch_sheets_at_requested_tolerance(gathered, 1e-6)
            } else {
                stitch_sheets(gathered, 1e-6)
            }
            .unwrap();
            assert!(!closed, "{at}, {requested}");
            let now = sewing_beside_boxes(&made);
            assert_eq!(now.up, [true, true], "{at}, {requested}: {now:?}");
            assert_eq!(now.joined, [["A", "B"], ["A", "W1"], ["W1", "W2"]], "{at}");
            assert_eq!(made.counts().unwrap()[..2], [10, 25], "{at}");
            assert_eq!(open_edges(&made).unwrap().len(), 10, "{at}");
            assert_eq!(bounded_spaces(&made), [(false, 6)], "{at}");
            assert!((made.volume(1e-6).unwrap() - 8000.0).abs() < 1e-6, "{at}");
            let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{at}: {check}");
        }
    }
}

/// A box x 0..50, y 0..50, z 0..20 and a sheet x -50..0 in the plane of its bottom, ending on
/// the bottom's x = 0 edge. The bottom must face out, and keep its own edge. Joining it to the
/// sheet would open the box. Both sheet sides and both pick orders are sewn exactly as
/// [`stitch`] does: 6 + 1 = 7 faces and 12 + 4 = 16 edges, four open, volume 50 · 50 · 20 = 50000.
#[test]
fn a_sheet_in_the_plane_of_a_boxs_bottom_leaves_the_box_closed() {
    all_fixes();
    let solid = make_box([0.; 3], [50., 50., 20.]).unwrap();
    let mut corners = [[-50., 0., 0.], [0.; 3], [0., 50., 0.], [-50., 50., 0.]];
    for _ in 0..2 {
        let wing = sheet(&corners);
        for picked in [[&solid, &wing], [&wing, &solid]] {
            let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
            let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
            assert!(!closed);
            assert_eq!(made.to_record().unwrap().0, plain.to_record().unwrap().0);
            assert_eq!(made.counts().unwrap()[..2], [7, 16]);
            assert_eq!(open_edges(&made).unwrap().len(), 4);
            assert_eq!(bounded_spaces(&made), [(false, 6)]);
            assert!((made.volume(1e-6).unwrap() - 50_000.0).abs() < 1e-6);
        }
        corners.reverse();
    }
}

/// Two separate boxes of side 20 keep their two material spaces, whether stitched alone or
/// beside the floors. Alone: 12 faces, 24 edges, volume 2 · 20³ = 16000. The four sheets add
/// 4 faces and 13 edges, 10 open; their seam is repaired without changing either space.
#[test]
fn two_solids_keep_their_spaces_when_the_floors_are_joined_again() {
    all_fixes();
    let boxes = [box_beside(), make_box([150., 0., 0.], [20.; 3]).unwrap()];
    let (plain, _) = stitch(gather(&boxes.each_ref()).unwrap(), 1e-6).unwrap();
    let (made, closed) = stitch_sheets(gather(&boxes.each_ref()).unwrap(), 1e-6).unwrap();
    assert!(closed);
    assert_eq!(made.to_record().unwrap().0, plain.to_record().unwrap().0);
    assert_eq!(made.counts().unwrap(), [12, 24, 16]);
    assert!((made.volume(1e-6).unwrap() - 16_000.0).abs() < 1e-6);
    let sheets = floors_and_walls(flat_floor());
    let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
    picked.extend(boxes.iter());
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    assert_eq!(sewing_beside_boxes(&made).up, [true, true]);
    assert_eq!(made.counts().unwrap()[..2], [16, 37]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&made), [(false, 6), (false, 6)]);
    assert!((made.volume(1e-6).unwrap() - 16_000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// The six outward faces of the box between `low` and `high`, as separate sheets.
fn box_sheets(low: [f64; 3], high: [f64; 3]) -> [Body; 6] {
    let [x, y, z] = low;
    let [u, v, w] = high;
    [
        sheet(&[[x, y, z], [x, v, z], [u, v, z], [u, y, z]]),
        sheet(&[[x, y, w], [u, y, w], [u, v, w], [x, v, w]]),
        sheet(&[[x, y, z], [u, y, z], [u, y, w], [x, y, w]]),
        sheet(&[[x, v, z], [x, v, w], [u, v, w], [u, v, z]]),
        sheet(&[[x, y, z], [x, y, w], [x, v, w], [x, v, z]]),
        sheet(&[[u, y, z], [u, v, z], [u, v, w], [u, y, w]]),
    ]
}

/// Six sheets close a cube of side 20 beside the floors. Stitch's nesting fills the cube's
/// only bounded space: 20³ = 8000. Its six faces and twelve edges add to the floors' four and
/// thirteen: 10 faces, 25 edges, 10 open. Joining the floors again keeps that closed shell.
#[test]
fn floors_beside_a_closed_box_of_sheets_face_one_way() {
    all_fixes();
    let shell = box_sheets([100., 0., 0.], [120., 20., 20.]);
    let sheets = floors_and_walls(flat_floor());
    let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
    picked.extend(shell.iter());
    let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    assert_eq!(sewing_beside_boxes(&made).up, [true, true]);
    assert_eq!(made.counts().unwrap()[..2], [10, 25]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&plain), [(false, 6)]);
    assert_eq!(bounded_spaces(&made), bounded_spaces(&plain));
    assert!((made.volume(1e-6).unwrap() - 8000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// A hollow box made from twelve sheets: a cube of side 20, and a concentric cube of side 10
/// round its cavity. Sewing closes both shells; the wall material is 20³ - 10³ = 7000, bounded
/// by twelve faces, and the empty cavity by six. Beside the floors, the 12 + 4 faces and 24 + 13
/// edges remain, 10 edges open. Repairing the floors must neither fill nor open the cavity.
#[test]
fn floors_beside_a_hollow_box_of_sheets_keep_its_cavity() {
    all_fixes();
    let outer = box_sheets([100., 0., 0.], [120., 20., 20.]);
    let inner = box_sheets([105., 5., 5.], [115., 15., 15.]);
    let sheets = floors_and_walls(flat_floor());
    let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
    picked.extend(outer.iter().chain(inner.iter()));
    let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    assert_eq!(sewing_beside_boxes(&made).up, [true, true]);
    assert_eq!(made.counts().unwrap()[..2], [16, 37]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&plain), [(false, 12), (true, 6)]);
    assert_eq!(bounded_spaces(&made), bounded_spaces(&plain));
    assert!((made.volume(1e-6).unwrap() - 7000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// Picked W1, B, A, W2, so with B before A and W2, the floors' seam joins A to W2 and leaves B
/// separate. B given down is turned over whole, and A, on the first sheet picked, keeps its side:
/// all three joins stay, with both floors up. The separate box adds six faces and twelve edges:
/// 10 faces, 25 edges, 10 open, and one material space of 20³ = 8000.
#[test]
fn a_separate_floor_is_turned_over_with_a_solid_beside_it() {
    all_fixes();
    let b = flat_floor();
    b.turn_over_listed(&[0]).unwrap();
    let sheets = floors_and_walls(b);
    let solid = box_beside();
    let mut picked: Vec<&Body> = [2, 1, 0, 3].map(|i| &sheets[i].1).into();
    picked.push(&solid);
    let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
    let was = sewing_beside_boxes(&plain);
    assert_eq!(was.up, [true, false]);
    assert!(was.joined.contains(&["A", "W2"]));
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    let now = sewing_beside_boxes(&made);
    assert_eq!(now.up, [true, true]);
    assert_eq!(now.joined, was.joined);
    assert_eq!(made.counts().unwrap()[..2], [10, 25]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&made), [(false, 6)]);
    assert!((made.volume(1e-6).unwrap() - 8000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// [`floors_on_both_sides_of_a_wall_face_one_way_in_every_order`] with each sheet given facing
/// either way, 16 ways. Where A and W2 are the two joined at the seam, B shares no edge with
/// any sheet: where it faces the other way from A, one of the two sheets is turned over whole, and
/// the seam stays as [`stitch`] sews it. The one with the first sheet picked keeps its side.
/// Sewing A to B there would leave W2 beside them, and the corners between the walls and the
/// floor without the edges they are filleted at. The 8 orders with B before A and W2 join A and
/// W2; B faces the other way from A in 8 of the 16 ways, so 64 are turned.
#[test]
fn a_floor_beside_the_others_is_turned_over_and_keeps_their_joints() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let mut turned = 0;
    for code in 0..256_usize * 16 {
        let (code, turn) = (code / 16, code % 16);
        let order = [code / 64, code / 16 % 4, code / 4 % 4, code % 4];
        if (0..4).any(|i| !order.contains(&i)) {
            continue;
        }
        let given = order.map(|i| {
            let sheet = gather(&[&sheets[i].1]).unwrap();
            if turn >> i & 1 == 1 {
                sheet.turn_over_listed(&[0]).unwrap();
            }
            sheet
        });
        let picked = given.each_ref();
        let names = order.map(|i| sheets[i].0);
        let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
        let (made, _) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
        let (was, now) = (sewing(&plain), sewing(&made));
        assert_eq!(
            now.up[0], now.up[1],
            "{names:?} {turn}: {now:?}, was {was:?}"
        );
        if !was.joined.contains(&["A", "W2"]) {
            continue;
        }
        assert_eq!(now.joined, was.joined, "{names:?} {turn}");
        let kept = usize::from(names[0] == "B");
        assert_eq!(now.up[0], was.up[kept], "{names:?} {turn}");
        assert_eq!(made.counts().unwrap()[..2], [4, 13], "{names:?} {turn}");
        assert_eq!(open_edges(&made).unwrap().len(), 10, "{names:?} {turn}");
        if was.up[0] == was.up[1] {
            let (was, now) = (plain.to_record().unwrap().0, made.to_record().unwrap().0);
            assert_eq!(now, was, "{names:?} {turn}: unchanged");
        } else {
            turned += 1;
            let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{names:?} {turn}: {check}");
        }
    }
    assert_eq!(turned, 64);
}

/// A, B and the wall on their seam alone: no second wall ties the wall's side to A's, so nothing
/// turns B over, and the three are sewn as [`stitch`] sews them, record for record.
#[test]
fn floors_on_both_sides_of_one_wall_are_sewn_as_before() {
    all_fixes();
    let [(_, a), (_, b), _, (_, wall)] = floors_and_walls(flat_floor());
    let sheets = [&a, &b, &wall];
    let (plain, _) = stitch(gather(&sheets).unwrap(), 1e-6).unwrap();
    let (made, _) = stitch_sheets(gather(&sheets).unwrap(), 1e-6).unwrap();
    let up = sewing(&made).up;
    assert_eq!(up[0], up[1]);
    assert_eq!(made.to_record().unwrap().0, plain.to_record().unwrap().0);
}

/// [`floors_on_both_sides_of_a_wall_face_one_way_in_every_order`] with B a quarter of a cylinder
/// of radius 50 about x = 0, z = 50, rising from the seam to x = z = 50: at the seam its tangent
/// plane is z = 0, A's own, all along. Picked A first, B was joined to W2 and turned over; A and
/// B are joined now, both facing up.
#[test]
fn a_floor_that_curves_up_from_the_seam_faces_the_way_the_flat_one_does() {
    all_fixes();
    let quarter = Curve::Arc {
        center: [0.0, -50.0, 50.0],
        axis: [0.0, -1.0, 0.0],
        reference: [0.0, 0.0, -1.0],
        radius: 50.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
    };
    let along = [0.0, 1.0, 0.0];
    let b = extrude(&[quarter], along, 50.0, 0.0, DraftCorner::Curvature, false).unwrap();
    let sheets = floors_and_walls(b);
    let picked = [0, 1, 2, 3].map(|i: usize| &sheets[i].1);
    let (made, _) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    let now = sewing(&made);
    assert_eq!(now.joined, [["A", "B"], ["A", "W1"], ["W1", "W2"]]);
    assert_eq!(now.up[0], now.up[1]);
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

/// The two halves of a 90 x 90 plate either side of y = 30, a slot 10 x 10 to that line in the near one
/// from x = 10 and in the other from x = `far`, and the wall on the line, 20 high. With `far` none, the
/// second slot is in the near half too, from x = 50.
fn halves_and_wall(far: Option<f64>) -> [Body; 3] {
    let near_slot = |x: f64| {
        [
            [x, 30.0, 0.0],
            [x, 20.0, 0.0],
            [x + 10.0, 20.0, 0.0],
            [x + 10.0, 30.0, 0.0],
        ]
    };
    let mut near = vec![[0.0, 0.0, 0.0], [0.0, 30.0, 0.0]];
    near.extend(near_slot(10.0));
    if far.is_none() {
        near.extend(near_slot(50.0));
    }
    near.extend([[90.0, 30.0, 0.0], [90.0, 0.0, 0.0]]);
    let mut other = vec![[0.0, 90.0, 0.0], [0.0, 30.0, 0.0]];
    if let Some(x) = far {
        other.extend([
            [x, 30.0, 0.0],
            [x, 40.0, 0.0],
            [x + 10.0, 40.0, 0.0],
            [x + 10.0, 30.0, 0.0],
        ]);
    }
    other.extend([[90.0, 30.0, 0.0], [90.0, 90.0, 0.0]]);
    let wall = [
        [0.0, 30.0, 0.0],
        [90.0, 30.0, 0.0],
        [90.0, 30.0, 20.0],
        [0.0, 30.0, 20.0],
    ];
    [sheet(&near), sheet(&other), sheet(&wall)]
}

/// The halves of [`halves_and_wall`] sewn to each other, and its wall, with a slot from x = `near[0]` to
/// `near[1]` in the near half and one from `far[0]` to `far[1]` in the other.
fn slotted(near: [f64; 2], far: [f64; 2]) -> (Body, Body) {
    let half = |[x0, x1]: [f64; 2], side: f64, slot: f64| {
        sheet(&[
            [0.0, side, 0.0],
            [0.0, 30.0, 0.0],
            [x0, 30.0, 0.0],
            [x0, slot, 0.0],
            [x1, slot, 0.0],
            [x1, 30.0, 0.0],
            [90.0, 30.0, 0.0],
            [90.0, side, 0.0],
        ])
    };
    let halves = [half(near, 0.0, 20.0), half(far, 90.0, 40.0)];
    let [_, _, wall] = halves_and_wall(None);
    (sew(&[&halves[0], &halves[1]], 1e-6).unwrap().body, wall)
}

/// The halves joined where both end on the line, the wall ends there with the far one over the near
/// one's slot and with the near one over the far one's: joined at both, the three turn over, which a
/// stitch refuses. Kept two-sided, the wall is joined at one of the two slots: of the 5 pieces of the
/// line the halves share 3 edges, and beside them lie the wall's 5 and one of a half at each slot, less
/// the one joined; with 6 more of each half and 3 of the wall 24 edges. With both slots in the near half
/// nothing turns over: the wall is joined at both, as a stitch joins it.
#[test]
fn sheets_kept_two_sided_leave_the_joint_that_would_turn_them_over_open() {
    all_fixes();
    let sewn_first = |far: Option<f64>, wall_first: bool| {
        let [near, other, wall] = halves_and_wall(far);
        let halves = sew(&[&near, &other], 1e-6).unwrap().body;
        let order = if wall_first {
            [&wall, &halves]
        } else {
            [&halves, &wall]
        };
        gather(&order).unwrap()
    };
    let area = |b: &Body| b.area(1e-9).unwrap();
    for wall_first in [false, true] {
        let turned_over = stitch(sewn_first(Some(50.0), wall_first), 1e-6);
        assert!(turned_over.is_err(), "wall first {wall_first}");
        for sheets in [false, true] {
            let what = format!("wall first {wall_first}, sheets {sheets}");
            let (b, closed) =
                stitch_two_sided(sewn_first(Some(50.0), wall_first), 1e-6, sheets).unwrap();
            assert!(!closed, "{what}");
            assert_eq!(b.counts().unwrap(), [3, 24, 16], "{what}");
            assert!((area(&b) - 9_700.0).abs() < 1e-6, "{what}: {}", area(&b));
            let (b, _) = stitch_two_sided(sewn_first(None, wall_first), 1e-6, sheets).unwrap();
            let (as_ever, _) = stitch(sewn_first(None, wall_first), 1e-6).unwrap();
            assert_eq!(b.counts().unwrap(), [3, 23, 16], "{what}");
            assert_eq!(as_ever.counts().unwrap(), [3, 23, 16], "{what}");
        }
    }
    // The joint kept is the longer one, wherever it is and whichever sheet comes first: the edges left
    // on each other are the shorter slot's, two of 6 or of 10.
    for (near, far, open) in [
        ([10.0, 20.0], [50.0, 56.0], 6.0),
        ([10.0, 16.0], [50.0, 60.0], 6.0),
    ] {
        for order in [[0, 1], [1, 0]] {
            let (halves, wall) = slotted(near, far);
            let sheets = [&halves, &wall];
            let (b, _) =
                stitch_two_sided(gather(&order.map(|i| sheets[i])).unwrap(), 1e-6, false).unwrap();
            let (record, order_of) = b.to_record().unwrap();
            let ends = |e: usize| {
                record.edges[e]
                    .vertices
                    .map(|v| record.vertices[v as usize].point)
            };
            let mut found: Vec<f64> = Vec::new();
            let mut pairs: Vec<[usize; 2]> = Vec::new();
            let edges = open_edges(&b).unwrap();
            for (i, &e) in edges.iter().enumerate() {
                for &o in &edges[i + 1..] {
                    let ([a, z], [c, d]) = (ends(e), ends(o));
                    if (a, z) == (c, d) || (a, z) == (d, c) {
                        found.push((a[0] - z[0]).abs());
                        pairs.push([e, o]);
                    }
                }
            }
            assert_eq!(
                open_edges_on_each_other(&b, &order_of, 1e-6).unwrap(),
                pairs,
                "{near:?} {far:?} {order:?}"
            );
            assert_eq!(found.len(), 1, "{near:?} {far:?} {order:?}: {found:?}");
            assert!(
                (found[0] - open).abs() < 1e-9,
                "{near:?} {far:?} {order:?}: {found:?}"
            );
        }
    }
    // Sewn all at once, in every order the three come in: never refused.
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let sheets = halves_and_wall(Some(50.0));
        let [a, b, c] = order.map(|i| &sheets[i]);
        let (body, _) = stitch_two_sided(gather(&[a, b, c]).unwrap(), 1e-6, false).unwrap();
        assert_eq!(body.counts().unwrap()[0], 3, "{order:?}");
        assert!((area(&body) - 9_700.0).abs() < 1e-6, "{order:?}");
    }
}

/// The plate's halves with a slot 10 long in the near one and one 20 long in the other, sewn to each
/// other, and the wall on their line with an S-shaped edge over the longer slot: it has the ends of the
/// near half's edge there and crosses it at its middle, and is up to 0.87 off it elsewhere, so the two
/// are never glued. It holds nothing free: the wall is joined to the far half over the shorter slot. Of the
/// near half's 10 edges and the far one's 10 they share 3, and the wall's 8 share 1: 24. An S of `1e-9`,
/// within the tolerance, is the longer joint, and the shorter slot's is left open: 24 again.
#[test]
fn an_edge_that_only_crosses_another_at_its_middle_holds_no_joint_free() {
    all_fixes();
    let wall = |rise: f64| {
        let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
        let at = |x: f64, z: f64| [x, 30.0, z];
        let third = 20.0 / 3.0;
        let bent = Curve::Nurbs {
            degree: 3,
            points: vec![
                [50.0, 30.0, 0.0, 1.0],
                [50.0 + third, 30.0, rise, 1.0],
                [50.0 + 2.0 * third, 30.0, -rise, 1.0],
                [70.0, 30.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        planar_faces(&[
            line(at(0.0, 0.0), at(50.0, 0.0)),
            bent,
            line(at(70.0, 0.0), at(90.0, 0.0)),
            line(at(90.0, 0.0), at(90.0, 20.0)),
            line(at(90.0, 20.0), at(0.0, 20.0)),
            line(at(0.0, 20.0), at(0.0, 0.0)),
        ])
        .unwrap()
    };
    // Where along the line each edge two faces share runs, to 1e-6.
    let sewn = |b: &Body| -> Vec<[f64; 2]> {
        let (record, _) = b.to_record().unwrap();
        let mut along: Vec<[f64; 2]> = Vec::new();
        let open = open_edges(b).unwrap();
        for (i, e) in record.edges.iter().enumerate() {
            if !open.contains(&i) {
                let x = |v: u32| record.vertices[v as usize].point[0];
                let mut x = e.vertices.map(|v| (x(v) * 1e6).round() / 1e6);
                x.sort_by(f64::total_cmp);
                along.push(x);
            }
        }
        along.sort_by(|a, b| a[0].total_cmp(&b[0]));
        along
    };
    let (halves, _) = slotted([10.0, 20.0], [50.0, 70.0]);
    for (rise, joined) in [(3.0, [10.0, 20.0]), (1e-9, [50.0, 70.0])] {
        let wall = wall(rise);
        for sheets in [[&halves, &wall], [&wall, &halves]] {
            let (b, _) = stitch_two_sided(gather(&sheets).unwrap(), 1e-6, false).unwrap();
            assert_eq!(b.counts().unwrap(), [3, 24, 16], "{rise}");
            let mut want: Vec<[f64; 2]> = vec![[0.0, 10.0], [20.0, 50.0], [70.0, 90.0], joined];
            want.sort_by(|a, b| a[0].total_cmp(&b[0]));
            assert_eq!(sewn(&b), want, "{rise}");
        }
    }
}

/// Both rules at once: the four sheets of #38412 and a solid box in each of the five places, kept
/// two-sided. No ring of the four turns over (A, W1 and W2 meet at a corner), so no joint is held
/// back, and the floors are joined to each other and face up as [`stitch_sheets`] makes them
/// ([`floors_beside_a_solid_box_face_one_way`] has the counts worked out). The box stays filled.
#[test]
fn floors_beside_a_solid_box_kept_two_sided_face_one_way() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let solid = box_beside();
    for at in 0..=4 {
        let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
        picked.insert(at, &solid);
        let (made, closed) = stitch_two_sided(gather(&picked).unwrap(), 1e-6, true).unwrap();
        assert!(!closed, "{at}");
        let now = sewing_beside_boxes(&made);
        assert_eq!(now.up, [true, true], "{at}: {now:?}");
        assert_eq!(now.joined, [["A", "B"], ["A", "W1"], ["W1", "W2"]], "{at}");
        assert_eq!(made.counts().unwrap()[..2], [10, 25], "{at}");
        assert_eq!(open_edges(&made).unwrap().len(), 10, "{at}");
        assert_eq!(bounded_spaces(&made), [(false, 6)], "{at}");
        assert!((made.volume(1e-6).unwrap() - 8000.0).abs() < 1e-6, "{at}");
        let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{at}: {check}");
    }
}

/// The joint that would turn the halves and their wall over stays open beside a solid box too, the
/// box in each of the three places: the 3 faces, 24 edges and 16 vertices of
/// [`sheets_kept_two_sided_leave_the_joint_that_would_turn_them_over_open`] and the box's 6, 12 and
/// 8, one pair of edges left on each other, and the box still filled: 20³ = 8000.
#[test]
fn a_joint_left_open_beside_a_solid_box_stays_open_and_the_box_filled() {
    all_fixes();
    let [near, other, wall] = halves_and_wall(Some(50.0));
    let halves = sew(&[&near, &other], 1e-6).unwrap().body;
    let solid = box_beside();
    for at in 0..=2 {
        for sheets in [false, true] {
            let mut picked = vec![&halves, &wall];
            picked.insert(at, &solid);
            let gathered = gather(&picked).unwrap();
            let (made, closed) = stitch_two_sided(gathered, 1e-6, sheets).unwrap();
            assert!(!closed, "{at}, {sheets}");
            assert_eq!(made.counts().unwrap(), [9, 36, 24], "{at}, {sheets}");
            let (_, order) = made.to_record().unwrap();
            let left = open_edges_on_each_other(&made, &order, 1e-6).unwrap();
            assert_eq!(left.len(), 1, "{at}, {sheets}: {left:?}");
            assert_eq!(bounded_spaces(&made), [(false, 6)], "{at}, {sheets}");
            let volume = made.volume(1e-6).unwrap();
            assert!((volume - 8000.0).abs() < 1e-6, "{at}, {sheets}: {volume}");
        }
    }
}

/// A box's six faces kept two-sided close, whichever of them are drawn the other way round.
#[test]
fn a_box_kept_two_sided_closes_whichever_way_its_faces_were_drawn() {
    all_fixes();
    let p = |x: f64, y: f64, z: f64| [x, y, z];
    let faces = [
        [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
        [p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
        [p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)],
        [p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)],
        [p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)],
        [p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)],
    ];
    for turned in 0..64_u32 {
        let sheets: Vec<Body> = faces
            .iter()
            .enumerate()
            .map(|(i, corners)| {
                let mut corners = *corners;
                if turned >> i & 1 == 1 {
                    corners.reverse();
                }
                sheet(&corners)
            })
            .collect();
        let refs: Vec<&Body> = sheets.iter().collect();
        let (b, closed) = stitch_two_sided(gather(&refs).unwrap(), 1e-6, false).unwrap();
        assert!(closed, "{turned:06b}");
        assert_eq!(b.counts().unwrap(), [6, 12, 8], "{turned:06b}");
    }
}
