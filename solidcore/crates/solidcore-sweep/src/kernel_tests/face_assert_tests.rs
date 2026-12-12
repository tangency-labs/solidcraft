//! The tests of `topology::face::assert_tests` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::solution_array::SolutionType;
use crate::geom::tol::xsect_tol_3d_from_zones;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::math::Vec3;
use crate::math::EFF_ZERO_SQ;
use crate::topology::edge;
use crate::topology::face::assert_tests::assert_test_face32;
use crate::topology::face::assert_tests::assert_test_face33;
use crate::topology::face::assert_tests::assert_test_face38;
use crate::topology::face::assert_tests::assert_test_face38_counted;
use crate::topology::face::assert_tests::find_coincident_verts;
use crate::topology::face::assert_tests::has_coincident_edges;
use crate::topology::face::assert_tests::has_coincident_vertices;
use crate::topology::face::assert_tests::ignored_assert_result;
use crate::topology::face::assert_tests::uv_curve;
use crate::topology::face::assert_tests::CoincidentEdges;
use crate::topology::face::assert_tests::CoincidentVertices;
use crate::topology::face::assert_tests::CurveHandle;
use crate::topology::face::p2;
use crate::topology::face::p4;
use crate::topology::loopuse;
use crate::topology::vertex;
use crate::topology::Brep;
use crate::topology::FaceId;
use crate::topology::LoopId;

fn all_pass(k: &Kernel, b: &mut Brep) {
    let faces = crate::topology::brep::p1::faces(b, None).unwrap();
    for f in faces {
        assert!(assert_test_face32(b, f).unwrap(), "{f:?} test 32");
        assert!(assert_test_face33(k, b, f).unwrap(), "{f:?} test 33");
        assert!(assert_test_face38(k, b, f).unwrap(), "{f:?} test 38");
    }
}

/// A plate with `teeth` teeth along one side (one profile of lines swept 2 along
/// z): its two caps are bounded by `4 * teeth + 4` edges (#431).
fn toothed_plate(k: &mut Kernel, teeth: u32) -> Brep {
    use crate::curve::curve::Curve;
    use crate::primitive::api_curves::create_line_segment;
    use crate::sweep::api_brep::create_linear_sweep;

    let length = 2.0 * f64::from(teeth) + 1.0;
    let mut points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(length, 0.0, 0.0),
        Point3::new(length, 5.0, 0.0),
    ];
    for i in (0..teeth).rev() {
        let x = 2.0 * f64::from(i) + 1.0;
        points.push(Point3::new(x + 1.0, 5.0, 0.0));
        points.push(Point3::new(x + 1.0, 6.0, 0.0));
        points.push(Point3::new(x, 6.0, 0.0));
        points.push(Point3::new(x, 5.0, 0.0));
    }
    points.push(Point3::new(0.0, 5.0, 0.0));
    let curves: Vec<Curve> = (0..points.len())
        .map(|i| {
            let next = points[(i + 1) % points.len()];
            Curve::from(create_line_segment(points[i], next).unwrap())
        })
        .collect();
    let curves: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_linear_sweep(k, &curves, Vec3::new(0.0, 0.0, 1.0), 2.0, true).unwrap()
}

/// `HasCoincidentVertices` as upstream writes it: every later vertex for each.
fn all_pairs_vertices(b: &Brep, f: FaceId) -> CoincidentVertices {
    let vertices = p4::vertices(b, f, None, false, None).unwrap();
    let mut out = CoincidentVertices::default();
    for (ii, &to_survive) in vertices.iter().enumerate() {
        if out.to_delete.contains(&to_survive) {
            continue;
        }
        let p = vertex::point(b, to_survive).unwrap();
        for &to_delete in vertices.iter().skip(ii + 1) {
            if p.distance_squared(vertex::point(b, to_delete).unwrap()) < EFF_ZERO_SQ {
                out.found = true;
                out.to_survive.push(to_survive);
                out.to_delete.push(to_delete);
            }
        }
    }
    out
}

/// `HasCoincidentEdges` as upstream writes it: every later edge for each.
fn all_pairs_edges(k: &Kernel, b: &Brep, f: FaceId) -> CoincidentEdges {
    let edges = p4::edges(b, f, None, false, None).unwrap();
    let verts = has_coincident_vertices(b, f, false).unwrap();
    let mut out = CoincidentEdges::default();
    for (ii, &to_survive) in edges.iter().enumerate() {
        if out.to_delete.contains(&to_survive) {
            continue;
        }
        let survive = b.edge(to_survive).unwrap();
        let start_verts = find_coincident_verts(edge::start_vertex(b, to_survive).unwrap(), &verts);
        let end_verts = find_coincident_verts(edge::end_vertex(b, to_survive).unwrap(), &verts);
        for &to_delete in edges.iter().skip(ii + 1) {
            let delete = b.edge(to_delete).unwrap();
            let start_vertex = edge::start_vertex(b, to_delete).unwrap();
            let end_vertex = edge::end_vertex(b, to_delete).unwrap();
            if !((start_verts.contains(&start_vertex) && end_verts.contains(&end_vertex))
                || (end_verts.contains(&start_vertex) && start_verts.contains(&end_vertex)))
            {
                continue;
            }
            let tol = xsect_tol_3d_from_zones(
                k,
                edge::tolerance(b, to_survive).unwrap(),
                edge::tolerance(b, to_delete).unwrap(),
            );
            let (c1, c2) = (
                survive.curve.as_ref().unwrap(),
                delete.curve.as_ref().unwrap(),
            );
            let found = c1.global_coincidence_checker(
                k,
                &survive.interval,
                c2,
                &delete.interval,
                tol,
                true,
                [
                    Some(CurveHandle(c1.natural_interval())),
                    Some(CurveHandle(c2.natural_interval())),
                ],
            );
            let (more, types) = match found {
                Ok(c) => (
                    c.additional_work_needed,
                    c.solutions
                        .iter()
                        .map(|s| s.solution_type)
                        .collect::<Vec<_>>(),
                ),
                Err(_) => (false, Vec::new()),
            };
            let range = |i: usize| types.get(i) == Some(&SolutionType::RangeOfValues);
            if !more || (types.len() == 1 && range(0)) || (types.len() == 2 && range(0) && range(1))
            {
                out.found = true;
                out.to_survive.push(to_survive);
                out.to_delete.push(to_delete);
            }
        }
    }
    out
}

/// #431 (fork `ef9041d`): on the caps of a 40-tooth plate, with vertices moved onto
/// earlier ones, half `SM_EFF_ZERO` beside them and one and a half `SM_EFF_ZERO`
/// beside them, the candidate searches give exactly the all-pairs pairs, and the
/// level-2 face tests agree.
#[test]
fn candidate_searches_match_all_pairs() {
    let mut k = Kernel::default();
    let mut b = toothed_plate(&mut k, 40);
    let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
    let caps: Vec<FaceId> = faces
        .iter()
        .copied()
        .filter(|&f| p4::edges(&b, f, None, false, None).unwrap().len() == 4 * 40 + 4)
        .collect();
    assert_eq!(caps.len(), 2);
    all_pass(&k, &mut b);

    for &f in &caps {
        let vs = p4::vertices(&b, f, None, false, None).unwrap();
        for (i, &v) in vs.iter().enumerate().skip(1) {
            let before = b.vertex(vs[i - 1]).unwrap().point;
            let moved = match i % 7 {
                0 => before,
                3 => before + Vec3::new(3.0e-13, 4.0e-13, 0.0),
                5 => before + Vec3::new(1.5e-12, 0.0, 0.0),
                _ => continue,
            };
            b.vertex_mut(v).unwrap().point = moved;
        }
    }
    for &f in &faces {
        let expected = all_pairs_vertices(&b, f);
        assert_eq!(
            has_coincident_vertices(&b, f, false).unwrap(),
            expected,
            "{f:?}"
        );
        assert_eq!(assert_test_face32(&b, f).unwrap(), !expected.found, "{f:?}");
        let expected = all_pairs_edges(&k, &b, f);
        assert_eq!(
            has_coincident_edges(&k, &b, f, false).unwrap(),
            expected,
            "{f:?}"
        );
        assert_eq!(
            assert_test_face33(&k, &b, f).unwrap(),
            !expected.found,
            "{f:?}"
        );
    }
    for &f in &caps {
        assert!(
            has_coincident_vertices(&b, f, false).unwrap().found,
            "{f:?}"
        );
    }
}

/// A plate `10n` square, its outline cut into `n` segments a side, with `n x n`
/// square holes of side 4 (one every 10), extruded 5 along z.
fn plate_with_holes(k: &mut Kernel, n: u32) -> Brep {
    use crate::curve::line::Line;
    let side = 10.0 * f64::from(n);
    let mut loops: Vec<Vec<Point3>> = Vec::new();
    let mut outline = Vec::new();
    for (x0, y0, dx, dy) in [
        (0.0, 0.0, 1.0, 0.0),
        (side, 0.0, 0.0, 1.0),
        (side, side, -1.0, 0.0),
        (0.0, side, 0.0, -1.0),
    ] {
        for s in 0..n {
            let t = 10.0 * f64::from(s);
            outline.push(Point3::new(x0 + dx * t, y0 + dy * t, 0.0));
        }
    }
    loops.push(outline);
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (10.0 * f64::from(i) + 3.0, 10.0 * f64::from(j) + 3.0);
            loops.push(vec![
                Point3::new(x, y, 0.0),
                Point3::new(x, y + 4.0, 0.0),
                Point3::new(x + 4.0, y + 4.0, 0.0),
                Point3::new(x + 4.0, y, 0.0),
            ]);
        }
    }
    let mut curves = Vec::new();
    for pts in &loops {
        for (i, &a) in pts.iter().enumerate() {
            let b = pts[(i + 1) % pts.len()];
            curves.push(Curve::from(
                Line::create_line_segment(3, a, b, None).unwrap(),
            ));
        }
    }
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    crate::sweep::api_brep::create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 5.0, true)
        .unwrap()
}

/// The faces of `b` with more than two loops (the plate's caps).
fn holed_faces(b: &Brep) -> Vec<FaceId> {
    crate::topology::brep::p1::faces(b, None)
        .unwrap()
        .into_iter()
        .filter(|&f| p2::loops(b, f, false, None).unwrap().len() > 2)
        .collect()
}

/// Test 38 as upstream runs it, every trim pair of every loop pair (the path
/// before pruning), with the number of intersections it ran.
fn all_pairs_face38(k: &Kernel, b: &mut Brep, f: FaceId) -> (bool, usize) {
    let loops = p2::loops(b, f, false, None).unwrap();
    let surface = p2::surface(b, f).unwrap().unwrap().clone();
    let mut count = 0;
    for (ii, &l1) in loops.iter().enumerate() {
        for &l2 in loops.iter().skip(ii + 1) {
            let edgeuses1 = loopuse::loop_edgeuses(b, l1).unwrap();
            let edgeuses2 = loopuse::loop_edgeuses(b, l2).unwrap();
            let uv_tol = face_uv_tol(k, &surface);
            for &eu1_id in &edgeuses1 {
                let Some(c1) = uv_curve(k, b, eu1_id).unwrap() else {
                    continue;
                };
                let i1 = c1.natural_interval();
                for &eu2_id in &edgeuses2 {
                    let Some(c2) = uv_curve(k, b, eu2_id).unwrap() else {
                        continue;
                    };
                    let i2 = c2.natural_interval();
                    count += 1;
                    let found = ignored_assert_result(c1.global_curve_intersect::<CurveHandle>(
                        k,
                        &i1,
                        &c2,
                        &i2,
                        uv_tol,
                        &crate::curve::curve::p8::CurveIntersectOptions::default(),
                    ))
                    .unwrap();
                    if found.is_some_and(|s| !s.is_empty()) {
                        return (false, count);
                    }
                }
            }
        }
    }
    (true, count)
}

fn face_uv_tol(k: &Kernel, surface: &crate::surface::surface::Surface) -> f64 {
    let zone_tol_3d = crate::surface::surface::p1::zone_tol_3d(k, surface).unwrap();
    let mid = surface.natural_uv_domain_with_nurb(k).unwrap().mid();
    crate::surface::surface::p1::map_to_2d(k, zone_tol_3d, mid, surface).unwrap()
}

/// Moves loop `l`'s edges and vertices `dx` along x, dropping their UV trims.
fn shift_loop(k: &Kernel, b: &mut Brep, l: LoopId, dx: f64) {
    let shift = Axis2Placement::new(
        Point3::new(dx, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 0.0),
    );
    let mut moved = std::collections::BTreeSet::new();
    for e in loopuse::loop_edges(b, l).unwrap().into_iter().flatten() {
        let mut curve = b.edge(e).unwrap().curve.clone().unwrap();
        curve.transform(k, &shift, None).unwrap();
        b.edge_mut(e).unwrap().curve = Some(curve);
        for v in b.edge(e).unwrap().vertices {
            if moved.insert(v) {
                let p = b.vertex(v).unwrap().point;
                b.vertex_mut(v).unwrap().point = Point3::new(p.x + dx, p.y, p.z);
            }
        }
        for eu in b.edge(e).unwrap().edgeuses.clone() {
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
    }
}

/// Test 38's box pruning gives the all-pairs verdict on faces with many holes:
/// as built, and with one hole moved to overlap, touch, or come within a few
/// tolerances of its neighbour (on both sides of the pruning margin).
#[test]
fn face38_pruned_matches_all_pairs() {
    let mut k = Kernel::default();
    let b = plate_with_holes(&mut k, 3);
    let caps = holed_faces(&b);
    assert_eq!(caps.len(), 2);
    let mut verdicts = Vec::new();
    for &f in &caps {
        let surface = p2::surface(&b, f).unwrap().unwrap().clone();
        let tol = face_uv_tol(&k, &surface);
        // the hole at (3, 3) and its neighbour at (13, 3): 6 apart in x
        for gap in [
            None,
            Some(-0.5),
            Some(0.0),
            Some(0.5 * tol),
            Some(1.5 * tol),
            Some(2.5 * tol),
            Some(4.0 * tol),
            Some(1e-3),
        ] {
            let mut b1 = b.clone_standing_for_self().unwrap();
            if let Some(gap) = gap {
                let loops = p2::loops(&b1, f, false, None).unwrap();
                let hole = loops
                    .iter()
                    .copied()
                    .find(|&l| {
                        loopuse::loop_vertices(&b1, l)
                            .unwrap()
                            .into_iter()
                            .flatten()
                            .any(|v| {
                                let p = b1.vertex(v).unwrap().point;
                                (p.x - 3.0).abs() < 1e-9 && (p.y - 3.0).abs() < 1e-9
                            })
                    })
                    .unwrap();
                shift_loop(&k, &mut b1, hole, 6.0 - gap);
            }
            let mut b2 = b1.clone_standing_for_self().unwrap();
            let (pruned, counts) = assert_test_face38_counted(&k, &mut b1, f).unwrap();
            let (all_pairs, all_count) = all_pairs_face38(&k, &mut b2, f);
            assert_eq!(pruned, all_pairs, "{f:?} gap {gap:?}");
            assert!(counts.intersections <= all_count, "{f:?} gap {gap:?}");
            verdicts.push(pruned);
        }
    }
    // both verdicts are reached
    assert!(
        verdicts.contains(&true) && verdicts.contains(&false),
        "{verdicts:?}"
    );
}

/// Test 38's work grows with the face's trims, not with their pairs: from 16 to
/// 64 holes (80 to 288 trims) the all-pairs path runs about 12 times as many
/// intersections, the pruned one compares about 3.6 times as many trim pairs.
#[test]
fn face38_work_is_linear_in_trims() {
    let mut work = Vec::new();
    for n in [4, 8] {
        let mut k = Kernel::default();
        let b = plate_with_holes(&mut k, n);
        let f = holed_faces(&b)[0];
        let mut b1 = b.clone_standing_for_self().unwrap();
        let mut b2 = b.clone_standing_for_self().unwrap();
        let (ok, counts) = assert_test_face38_counted(&k, &mut b1, f).unwrap();
        let (all_ok, all_count) = all_pairs_face38(&k, &mut b2, f);
        assert!(ok && all_ok);
        work.push((counts, all_count));
    }
    let [(small, small_all), (large, large_all)] = work[..] else {
        unreachable!()
    };
    assert!(large_all >= 10 * small_all, "{small_all} -> {large_all}");
    assert!(
        large.trim_pairs <= 6 * small.trim_pairs,
        "{small:?} -> {large:?}"
    );
    assert!(
        large.intersections <= 6 * small.intersections.max(1),
        "{small:?} -> {large:?}"
    );
}
