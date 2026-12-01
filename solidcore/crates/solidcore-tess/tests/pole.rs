//! Display normals at a pole of higher order (a boundary node with no normal): the exact limit
//! normal per triangle where the kernel gives it, else the mean of the triangles' normals, on
//! the planner's layout either way, named in the plan's stats.

#![allow(clippy::panic, clippy::indexing_slicing)] // test helpers
use solidcore::math::det;

mod pole_faces;

use pole_faces::{Kind, L};
use solidcore_record::Vec3;
use solidcore_tess::{FacePlan, Mesh, MeshTolerance, PlanStats, PoleRule, TessPlan, plan};

/// The body of `k` planned at display tolerance for its size.
fn planned(k: Kind) -> (TessPlan, PlanStats) {
    let b = k.body();
    if let Err(e) = b.validate() {
        panic!("{}: {e:?}", k.name());
    }
    let size = L * 3f64.sqrt();
    match plan(&b, &MeshTolerance::display_of(size), size) {
        Ok(p) => p,
        Err(e) => panic!("{}: {e}", k.name()),
    }
}

/// Face `face`'s triangles in the mesh, in the plan's order.
fn face_triangles(m: &Mesh, face: u32) -> Vec<[u32; 3]> {
    m.triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, f)| **f == face)
        .map(|(t, _)| *t)
        .collect()
}

/// The angle between `a` and `b` (rad), exact to rounding at any angle (`atan2` of the cross
/// and dot products; `acos` of the dot would lose half the digits near 0).
fn angle(a: Vec3, b: [f64; 3]) -> f64 {
    let b = Vec3::new(b[0], b[1], b[2]);
    let cross = Vec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    );
    let sin = (cross.x * cross.x + cross.y * cross.y + cross.z * cross.z).sqrt();
    det::atan2(sin, a.x * b.x + a.y * b.y + a.z * b.z)
}

/// The parameters of `f`'s pole nodes.
fn pole_nodes(f: &FacePlan) -> Vec<u32> {
    f.poles.iter().map(|p| p.node).collect()
}

/// Faces 1 to 3 (poles of order two and three) take the limit rule on both faces: every pole
/// node is named with it, nothing is averaged, the faces are meshed on the plan's triangles, and
/// each triangle's copy of the pole has the closed-form limit normal at its own point of the
/// pole (the mean of its other corners along the collapsed parameter), to rounding.
#[test]
fn a_pole_of_order_two_or_three_has_the_exact_limit_normal_per_triangle() {
    for k in Kind::LIMIT {
        let (p, stats) = planned(k);
        assert!(
            stats.unmeshed.is_empty(),
            "{}: {:?}",
            k.name(),
            stats.unmeshed
        );
        assert!(
            stats.averaged_poles.is_empty(),
            "{}: {:?}",
            k.name(),
            stats.averaged_poles
        );
        let (m, refused) = p.evaluate();
        assert!(refused.is_empty(), "{}: {refused:?}", k.name());
        let mut copies = 0;
        let mut worst = 0.0f64;
        for f in &p.faces {
            let poles = pole_nodes(f);
            assert!(
                !poles.is_empty(),
                "{} face {}: no pole named",
                k.name(),
                f.face
            );
            assert!(
                f.poles
                    .iter()
                    .all(|q| matches!(q.rule, PoleRule::Limit { .. })),
                "{} face {}: {:?}",
                k.name(),
                f.face,
                f.poles
            );
            let tris = face_triangles(&m, f.face);
            assert_eq!(
                tris.len(),
                f.triangles.len(),
                "{} face {}",
                k.name(),
                f.face
            );
            let sign = if f.flip { -1.0 } else { 1.0 };
            let mut used = Vec::new();
            for (t, mt) in f.triangles.iter().zip(&tris) {
                for (c, &node) in t.iter().enumerate() {
                    if !poles.contains(&node) {
                        continue;
                    }
                    // One copy per triangle: no index is shared at the pole.
                    assert!(!used.contains(&mt[c]), "{}: a pole copy shared", k.name());
                    used.push(mt[c]);
                    let others: Vec<[f64; 2]> = t
                        .iter()
                        .filter(|j| !poles.contains(j))
                        .map(|&j| f.uv[j as usize])
                        .collect();
                    let v = others.iter().map(|q| q[1]).sum::<f64>() / others.len() as f64;
                    let exact = k.limit(f.face as usize, [0.0, v]).map(|x| x * sign);
                    let n = m.normals[mt[c] as usize];
                    worst = worst.max(angle(n, exact));
                    copies += 1;
                }
            }
        }
        assert!(copies > 0, "{}", k.name());
        assert!(worst < 1e-12, "{}: {worst:e} rad off the limit", k.name());
    }
}

/// A pole of order four (`N_0` to `N_3` vanish, the kernel refuses its limit) keeps the
/// planner's layout: every face is meshed with exactly the plan's triangles, the pole stays one
/// vertex per node with the area-weighted mean of its triangles' normals, and the plan's stats
/// name the pole on each face with the kernel's reason.
#[test]
fn a_pole_of_order_four_is_meshed_with_its_triangles_mean_normal_and_named() {
    let (p, stats) = planned(Kind::Quartic);
    assert!(stats.unmeshed.is_empty(), "{:?}", stats.unmeshed);
    let named: Vec<usize> = stats.averaged_poles.iter().map(|a| a.face).collect();
    assert_eq!(named, vec![0, 1], "{:?}", stats.averaged_poles);
    for a in &stats.averaged_poles {
        assert_eq!(a.point, Vec3::new(0.0, 0.0, 0.0), "{a:?}");
        assert!(
            !a.uv.is_empty() && a.uv.iter().all(|q| q[0] == 0.0),
            "{a:?}"
        );
        assert!(a.reason.contains("a pole of order above three"), "{a:?}");
    }
    let (m, refused) = p.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    for f in &p.faces {
        assert!(
            !f.poles.is_empty() && f.poles.iter().all(|q| q.rule == PoleRule::Averaged),
            "face {}: {:?}",
            f.face,
            f.poles
        );
        let tris = face_triangles(&m, f.face);
        assert_eq!(tris.len(), f.triangles.len(), "face {}", f.face);
        let poles = pole_nodes(f);
        for &node in &poles {
            // The node's own vertex in every triangle at it: not split.
            let at: Vec<u32> = f
                .triangles
                .iter()
                .zip(&tris)
                .flat_map(|(t, mt)| {
                    t.iter()
                        .zip(mt)
                        .filter(|(j, _)| **j == node)
                        .map(|(_, i)| *i)
                })
                .collect();
            assert!(!at.is_empty(), "face {} node {node}", f.face);
            assert!(
                at.iter().all(|i| *i == at[0]),
                "face {} node {node} split",
                f.face
            );
            // The mean of the face's triangles' normals at the pole point, weighted by area.
            let mut sum = [0.0f64; 3];
            for mt in &tris {
                let q = mt.map(|i| m.positions[i as usize]);
                if q.contains(&Vec3::new(0.0, 0.0, 0.0)) {
                    let (a, b) = (q[1] - q[0], q[2] - q[0]);
                    sum[0] += a.y * b.z - a.z * b.y;
                    sum[1] += a.z * b.x - a.x * b.z;
                    sum[2] += a.x * b.y - a.y * b.x;
                }
            }
            let n = m.normals[at[0] as usize];
            assert!(angle(n, sum) < 1e-12, "face {} node {node}: {n:?}", f.face);
            // A display normal near the surface's own limit (−e_x, oriented).
            let sign = if f.flip { -1.0 } else { 1.0 };
            assert!(
                angle(n, [-sign, 0.0, 0.0]) < 10f64.to_radians(),
                "face {}: {n:?}",
                f.face
            );
        }
    }
}

/// The cone whose apex is of third order (both first derivatives vanish there) is planned like
/// the other faces, 560 triangles a quarter, and meshed whole: its apex takes the limit rule.
#[test]
fn the_cone_apex_of_third_order_is_meshed_on_its_560_triangles() {
    let (p, stats) = planned(Kind::Cone);
    assert!(stats.unmeshed.is_empty(), "{:?}", stats.unmeshed);
    let (m, refused) = p.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    for f in &p.faces {
        assert_eq!(f.triangles.len(), 560, "face {}", f.face);
        assert_eq!(face_triangles(&m, f.face).len(), 560, "face {}", f.face);
    }
}

/// A cone on one spline closed along its turn, its face across the interval's end: the plan
/// holds the parameters in the interval, so a triangle there has corners near both ends (0.98
/// and 0.02). Its foot is between them, not on the far side of the pole: every copy has the
/// closed-form limit normal at its own point of the pole, to rounding.
#[test]
fn a_pole_across_a_closed_spline_s_end_has_the_limit_normal_between_its_corners() {
    let b = pole_faces::closed_cone();
    if let Err(e) = b.validate() {
        panic!("closed cone: {e:?}");
    }
    let size = L * 3f64.sqrt();
    let (p, stats) = match plan(&b, &MeshTolerance::display_of(size), size) {
        Ok(p) => p,
        Err(e) => panic!("closed cone: {e}"),
    };
    assert!(stats.unmeshed.is_empty(), "{:?}", stats.unmeshed);
    assert!(
        stats.averaged_poles.is_empty(),
        "{:?}",
        stats.averaged_poles
    );
    let (m, refused) = p.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    let (mut across, mut worst) = (0, 0.0f64);
    for f in &p.faces {
        let poles = pole_nodes(f);
        assert!(
            !poles.is_empty()
                && f.poles
                    .iter()
                    .all(|q| matches!(q.rule, PoleRule::Limit { .. })),
            "face {}: {:?}",
            f.face,
            f.poles
        );
        let tris = face_triangles(&m, f.face);
        assert_eq!(tris.len(), f.triangles.len(), "face {}", f.face);
        let sign = if f.flip { -1.0 } else { 1.0 };
        for (t, mt) in f.triangles.iter().zip(&tris) {
            for (c, &node) in t.iter().enumerate() {
                if !poles.contains(&node) {
                    continue;
                }
                let mut vs: Vec<f64> = t
                    .iter()
                    .filter(|j| !poles.contains(j))
                    .map(|&j| f.uv[j as usize][1])
                    .collect();
                // Corners near both ends of the turn: the low ones a turn on.
                let (lo, hi) = vs
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
                if hi - lo > 0.5 {
                    across += 1;
                    for v in &mut vs {
                        if *v < 0.5 {
                            *v += 1.0;
                        }
                    }
                }
                let th = pole_faces::closed_angle(vs.iter().sum::<f64>() / vs.len() as f64);
                let r = std::f64::consts::FRAC_1_SQRT_2;
                let exact = [-det::cos(th) * r, -det::sin(th) * r, r].map(|x| x * sign);
                worst = worst.max(angle(m.normals[mt[c] as usize], exact));
            }
        }
    }
    assert!(
        across > 0,
        "no triangle at the pole lies across the interval's end"
    );
    assert!(worst < 1e-12, "{worst:e} rad off the limit");
}

/// An ordinary cone (#24803): the evaluator gives its apex a normal, but the normal there turns
/// with the direction into it, so every triangle at the apex has its own: the cone's closed-form
/// normal midway between the triangle's other corners. A sphere's poles, whose limit is one
/// normal from every direction, keep their layout.
#[test]
fn a_cone_apex_has_the_limit_normal_of_each_of_its_triangles() {
    use solidcore_ops::{make_cone, make_sphere};

    let (r, h) = (10.0f64, 20.0f64);
    let size = 40.0;
    let record = match make_cone([0.0, 0.0, 0.0], r, 0.0, h).and_then(|b| b.to_record()) {
        Ok((record, _)) => record,
        Err(e) => panic!("{e:?}"),
    };
    let (p, _) = match plan(&record, &MeshTolerance::display_of(size), size) {
        Ok(p) => p,
        Err(e) => panic!("{e}"),
    };
    let (m, refused) = p.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
    let apex = |i: u32| {
        let q = m.positions[i as usize];
        det::hypot(q.x, q.y) < 1e-9 && (q.z - h).abs() < 1e-9
    };
    let (mut count, mut worst) = (0, 0.0f64);
    for t in m.triangles.iter().filter(|t| t.iter().any(|&i| apex(i))) {
        // The normal midway round the axis between the two other corners, which lie on one
        // generator each.
        let mid = t
            .iter()
            .filter(|&&i| !apex(i))
            .map(|&i| m.positions[i as usize])
            .map(|q| (q.x / det::hypot(q.x, q.y), q.y / det::hypot(q.x, q.y)))
            .fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        let (c, s) = (
            mid.0 / det::hypot(mid.0, mid.1),
            mid.1 / det::hypot(mid.0, mid.1),
        );
        let exact = [c * h, s * h, r].map(|x| x / det::hypot(h, r));
        for &i in t.iter().filter(|&&i| apex(i)) {
            worst = worst.max(angle(m.normals[i as usize], exact));
            count += 1;
        }
    }
    assert!(count > 8, "{count} corners at the apex");
    // The surface's turn is not even in its parameter, so "midway" differs by a little.
    assert!(
        worst < 0.5f64.to_radians(),
        "{worst:e} rad off the cone's normal"
    );

    let record = match make_sphere([0.0, 0.0, 0.0], 10.0).and_then(|b| b.to_record()) {
        Ok((record, _)) => record,
        Err(e) => panic!("{e:?}"),
    };
    let (p, _) = match plan(&record, &MeshTolerance::display_of(size), size) {
        Ok(p) => p,
        Err(e) => panic!("{e}"),
    };
    assert!(
        p.faces.iter().all(|f| f.poles.is_empty()),
        "a sphere's pole split"
    );
}

/// Display mesh of `TightCorner` faces (#17346 concave pocket and convex rounded box):
/// the singular apex `P` on the base plane must mesh cleanly with zero unmeshed/refused
/// faces, exact limit normal at `P`, no flipped normals, no degenerate/sliver triangles near
/// `P`, and consistent closed-mesh winding.
#[test]
fn tight_corner_display_mesh_near_apex_has_no_slivers_or_flipped_normals() {
    use solidcore_ops::blend::{Blend, Corners, blend};
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{Body, BooleanOp, make_box, pick, session};
    use solidcore_record::brep::Surface;

    fn ok<T, E: std::fmt::Debug>(r: Result<T, E>) -> T {
        match r {
            Ok(v) => v,
            Err(e) => panic!("{e:?}"),
        }
    }

    ok(session::set_thread_fixes(
        solidcore::kernel::UpstreamFixes::NAMES.iter().copied(),
    ));

    let edge_at = |body: &Body, p: [f64; 3]| -> usize { ok(ok(pick::edges(body, &[p], 1e-4)))[0] };

    let d2 = 2.0 * (1.0 - 0.5_f64.sqrt());

    // Concave #17346 pocket (r = 2, R = 5): outward base-plane normal at apex P is +z.
    let outer = ok(make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]));
    let cut = ok(make_box([10.0, 0.0, 10.0], [20.0, 10.0, 10.0]));
    let Some(concave) = ok(boolean(outer, cut, BooleanOp::Subtract)) else {
        panic!("concave boolean returned empty");
    };
    let v_edges = [
        edge_at(&concave, [10.0, 10.0, 15.0]),
        edge_at(&concave, [30.0, 10.0, 15.0]),
    ];
    ok(blend(
        &concave,
        Blend::Round,
        &v_edges,
        &[2.0],
        &[],
        Corners::Filled,
    ));
    let f_edges = [
        edge_at(&concave, [10.0, 5.0, 10.0]),
        edge_at(&concave, [20.0, 10.0, 10.0]),
        edge_at(&concave, [30.0, 5.0, 10.0]),
        edge_at(&concave, [10.0 + d2, 10.0 - d2, 10.0]),
        edge_at(&concave, [30.0 - d2, 10.0 - d2, 10.0]),
    ];
    ok(blend(
        &concave,
        Blend::Round,
        &f_edges,
        &[5.0],
        &[],
        Corners::Filled,
    ));

    // Convex rounded box (r = 2, R = 5): outward base-plane normal at apex P is +z.
    let convex = ok(make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]));
    let cv_edges = [
        edge_at(&convex, [0.0, 0.0, 10.0]),
        edge_at(&convex, [40.0, 0.0, 10.0]),
        edge_at(&convex, [40.0, 20.0, 10.0]),
        edge_at(&convex, [0.0, 20.0, 10.0]),
    ];
    ok(blend(
        &convex,
        Blend::Round,
        &cv_edges,
        &[2.0],
        &[],
        Corners::Filled,
    ));
    let t_edges = [
        edge_at(&convex, [20.0, 0.0, 20.0]),
        edge_at(&convex, [40.0, 10.0, 20.0]),
        edge_at(&convex, [20.0, 20.0, 20.0]),
        edge_at(&convex, [0.0, 10.0, 20.0]),
        edge_at(&convex, [d2, d2, 20.0]),
        edge_at(&convex, [40.0 - d2, d2, 20.0]),
        edge_at(&convex, [40.0 - d2, 20.0 - d2, 20.0]),
        edge_at(&convex, [d2, 20.0 - d2, 20.0]),
    ];
    ok(blend(
        &convex,
        Blend::Round,
        &t_edges,
        &[5.0],
        &[],
        Corners::Filled,
    ));

    let dot = |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
    let cross = |a: Vec3, b: Vec3| {
        Vec3::new(
            a.y * b.z - a.z * b.y,
            a.z * b.x - a.x * b.z,
            a.x * b.y - a.y * b.x,
        )
    };
    let len = |v: Vec3| dot(v, v).sqrt();

    let pi = std::f64::consts::PI;
    let concave_want = 14_000.0
        + 2.0 * 10.0 * (1.0 - 0.25 * pi) * 4.0
        + 20.0 * (1.0 - 0.25 * pi) * 25.0
        + 2.0 * (5.0 / 3.0) * (25.0 - (1.0 - 0.25 * pi) * 4.0);
    let convex_want = 16_000.0
        - 4.0 * 20.0 * (1.0 - 0.25 * pi) * 4.0
        - (120.0 - 40.0) * (1.0 - 0.25 * pi) * 25.0
        - 4.0 * (5.0 / 3.0) * (25.0 - (1.0 - 0.25 * pi) * 4.0);

    for (label, body, expected_tc_count, apex_normal, want_vol) in [
        (
            "concave #17346",
            &concave,
            2usize,
            [0.0, 0.0, 1.0],
            concave_want,
        ),
        (
            "convex rounded box",
            &convex,
            4usize,
            [0.0, 0.0, 1.0],
            convex_want,
        ),
    ] {
        let (rec, _) = ok(body.to_record());
        let size = (40.0_f64 * 40.0 + 20.0 * 20.0 + 20.0 * 20.0).sqrt();
        let (p, stats) = plan(&rec, &MeshTolerance::display_of(size), size)
            .unwrap_or_else(|e| panic!("{label}: plan failed: {e}"));
        assert!(
            stats.unmeshed.is_empty(),
            "{label}: unmeshed {:?}",
            stats.unmeshed
        );
        assert!(
            stats.averaged_poles.is_empty(),
            "{label}: unexpected averaged poles {:?}",
            stats.averaged_poles
        );
        let (m, refused) = p.evaluate();
        assert!(refused.is_empty(), "{label}: refused {refused:?}");

        let tc_indices: Vec<u32> = rec
            .faces
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                matches!(
                    &f.surface,
                    Surface::RationalSpline { homogeneous, .. }
                        if homogeneous.len() == 3 && homogeneous[0].len() == 3
                )
                .then_some(i as u32)
            })
            .collect();
        assert_eq!(
            tc_indices.len(),
            expected_tc_count,
            "{label}: TightCorner face count"
        );

        let mut total_apex_tris = 0usize;
        let mut worst_apex_normal_rad = 0.0_f64;
        let mut min_tri_area = f64::INFINITY;
        let mut min_angle_deg = f64::INFINITY;
        let mut max_aspect = 0.0_f64;

        for &face_idx in &tc_indices {
            let fplan = p
                .faces
                .iter()
                .find(|fp| fp.face == face_idx)
                .unwrap_or_else(|| panic!("{label}: face {face_idx} missing from plan"));
            // TightCorner's apex P is a clean order-1 pole (S_u = 0, S_v != 0, S_uv x S_v != 0),
            // so EvalSurface computes the exact limit normal directly without higher-order
            // pole splitting or averaged normals.
            assert!(
                fplan.poles.is_empty(),
                "{label} face {face_idx}: unexpected higher-order pole fallback {:?}",
                fplan.poles
            );

            // Identify which boundary of the 3x3 TightCorner net is the collapsed apex P.
            let apex_pt = match &rec.faces[face_idx as usize].surface {
                Surface::RationalSpline { homogeneous, .. } => {
                    let dehom = |h: [f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
                    let collapsed = |a: [f64; 4], b: [f64; 4], c: [f64; 4]| {
                        let (pa, pb, pc) = (dehom(a), dehom(b), dehom(c));
                        len(pa - pb) < 1e-9 && len(pa - pc) < 1e-9
                    };
                    let sides = [
                        (
                            collapsed(homogeneous[0][0], homogeneous[1][0], homogeneous[2][0]),
                            dehom(homogeneous[0][0]),
                        ),
                        (
                            collapsed(homogeneous[0][2], homogeneous[1][2], homogeneous[2][2]),
                            dehom(homogeneous[0][2]),
                        ),
                        (
                            collapsed(homogeneous[0][0], homogeneous[0][1], homogeneous[0][2]),
                            dehom(homogeneous[0][0]),
                        ),
                        (
                            collapsed(homogeneous[2][0], homogeneous[2][1], homogeneous[2][2]),
                            dehom(homogeneous[2][0]),
                        ),
                    ];
                    let found: Vec<Vec3> =
                        sides.iter().filter(|(c, _)| *c).map(|(_, p)| *p).collect();
                    assert_eq!(
                        found.len(),
                        1,
                        "{label} face {face_idx}: expected exactly one collapsed apex side, got {found:?}"
                    );
                    found[0]
                }
                other => panic!("{label} face {face_idx}: unexpected surface {other:?}"),
            };

            let tris = face_triangles(&m, face_idx);
            assert_eq!(tris.len(), fplan.triangles.len(), "{label} face {face_idx}");

            for mt in &tris {
                let p0 = m.positions[mt[0] as usize];
                let p1 = m.positions[mt[1] as usize];
                let p2 = m.positions[mt[2] as usize];
                let e01 = p1 - p0;
                let e12 = p2 - p1;
                let e20 = p0 - p2;
                let g = cross(e01, p2 - p0);
                let g_len = len(g);
                let area = 0.5 * g_len;
                assert!(
                    area > 1e-7,
                    "{label} face {face_idx}: degenerate triangle area={area}"
                );
                min_tri_area = min_tri_area.min(area);

                let g_unit = Vec3::new(g.x / g_len, g.y / g_len, g.z / g_len);
                // No flipped normals: geometric normal must agree with all 3 shading normals.
                for &vi in mt {
                    let vn = m.normals[vi as usize];
                    let vn_len = len(vn);
                    assert!(
                        (vn_len - 1.0).abs() < 1e-6,
                        "{label}: non-unit normal {vn:?}"
                    );
                    let d = dot(g_unit, vn);
                    assert!(
                        d > 0.5,
                        "{label} face {face_idx}: flipped or skewed normal dot={d} geom={g_unit:?} vert={vn:?}"
                    );
                }

                // Check interior angles and aspect ratio (no slivers).
                let l0 = len(e01);
                let l1 = len(e12);
                let l2 = len(e20);
                let lmax = l0.max(l1).max(l2);
                let alt_min = 2.0 * area / lmax;
                let aspect = lmax / alt_min;
                max_aspect = max_aspect.max(aspect);

                let corners = [(e01, p2 - p0), (p0 - p1, e12), (p1 - p2, e20)];
                for (u, v) in corners {
                    let lu = len(u);
                    let lv = len(v);
                    let ang = det::atan2(len(cross(u, v)), dot(u, v)).to_degrees();
                    min_angle_deg = min_angle_deg.min(ang);
                    assert!(
                        lu > 1e-4 && lv > 1e-4,
                        "{label} face {face_idx}: tiny edge length lu={lu} lv={lv}"
                    );
                }

                // If triangle touches the apex pole P, verify exact apex limit normal.
                let mut touches_apex = false;
                for &vi in mt {
                    if len(m.positions[vi as usize] - apex_pt) < 1e-6 {
                        touches_apex = true;
                        let vn = m.normals[vi as usize];
                        let err = angle(vn, apex_normal);
                        worst_apex_normal_rad = worst_apex_normal_rad.max(err);
                        assert!(
                            err < 1e-9,
                            "{label} face {face_idx}: apex normal off by {err:e} rad ({vn:?})"
                        );
                    }
                }
                if touches_apex {
                    total_apex_tris += 1;
                }
            }
        }

        // Whole-mesh signed volume verifies consistent outward triangle winding across all faces.
        let mesh_vol: f64 = m
            .triangles
            .iter()
            .map(|&[i0, i1, i2]| {
                dot(
                    m.positions[i0 as usize],
                    cross(m.positions[i1 as usize], m.positions[i2 as usize]),
                ) / 6.0
            })
            .sum();
        assert!(
            (mesh_vol - want_vol).abs() <= 0.01 * want_vol,
            "{label}: display mesh signed volume {mesh_vol} vs closed form {want_vol}"
        );
        assert!(
            total_apex_tris > 0,
            "{label}: no triangles touched apex pole"
        );
        assert!(
            worst_apex_normal_rad < 1e-9,
            "{label}: worst apex normal error {worst_apex_normal_rad:e} rad"
        );
        assert!(
            min_tri_area > 1e-4,
            "{label}: degenerate triangle near TightCorner (min_area={min_tri_area:e})"
        );
        assert!(
            min_angle_deg > 2.0,
            "{label}: sliver triangle near TightCorner (min_angle={min_angle_deg:.2} deg)"
        );
        assert!(
            max_aspect < 30.0,
            "{label}: high-aspect sliver near TightCorner (max_aspect={max_aspect:.2})"
        );
    }
}
