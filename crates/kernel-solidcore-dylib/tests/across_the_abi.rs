//! The loopback kernel asked through the whole C table (exported, then loaded back from its
//! entry in this process) answers as the loopback asked directly: every `HeldBody` method (all
//! 53), every `HeldQueries` method (all 20), and the `HeldKernel` operations, cross whole; and
//! every body and object handle the library hands out comes back, also from an answer the host
//! cannot read.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

use std::sync::Arc;

use solidcraft_kernel_api::{BackendError, BoolOp, FilletTurn, HeldBody, HeldKernel, HeldMass, Primitive, Vec3};
use solidcraft_kernel_solidcore::loopback::LoopbackKernel;

solidcraft_kernel_abi_export::export_kernel!("loopback-across", || Arc::new(LoopbackKernel));

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

#[allow(unsafe_code)]
fn across() -> solidcraft_kernel_dylib::DylibKernel {
    // SAFETY: the entry this test binary links, alive as long as the program.
    unsafe { solidcraft_kernel_dylib::from_entry(solidcraft_kernel_v1, std::path::Path::new("linked")) }.unwrap()
}

/// A block with a boss on it and four rounded corners, made by `k`.
fn part(k: &dyn HeldKernel) -> Arc<dyn HeldBody> {
    let a = k.primitive(&Primitive::Box { a: v(-40.0, -25.0, 0.0), b: v(40.0, 25.0, 20.0) }).unwrap().unwrap();
    let b = k.primitive(&Primitive::Cylinder { base: v(0.0, 0.0, 0.0), axis: v(0.0, 0.0, 1.0), radius: 10.0, height: 30.0 }).unwrap().unwrap();
    let u = k.boolean(a.as_ref(), b.as_ref(), BoolOp::Union).unwrap().unwrap().unwrap();
    let corners = [v(40.0, 25.0, 10.0), v(-40.0, 25.0, 10.0), v(40.0, -25.0, 10.0), v(-40.0, -25.0, 10.0)];
    k.fillet(u.as_ref(), &corners, 5.0, FilletTurn::Mitre).unwrap().unwrap()
}

/// The tests count the library's live handles, which every test shares: they run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The same value both ways, named for the failure.
#[track_caller]
fn same<T: PartialEq + std::fmt::Debug>(what: &str, direct: T, crossed: T) {
    assert_eq!(crossed, direct, "{what}: across the table, then asked directly");
}

/// A made body as what can be compared: its mass, counts and bounds.
type Made = (HeldMass, Option<(usize, usize)>, Option<[[f64; 3]; 2]>);

fn made(b: &Arc<dyn HeldBody>) -> Made {
    (b.mass().unwrap().unwrap(), b.counts(), b.bounds())
}

fn made_r(r: Option<Result<Arc<dyn HeldBody>, BackendError>>) -> Option<Result<Made, BackendError>> {
    r.map(|r| r.map(|b| made(&b)))
}

/// Every `HeldBody` method of a held body, the same both ways: all 53.
#[allow(clippy::too_many_lines)]
fn same_answers(direct: &dyn HeldBody, crossed: &dyn HeldBody, direct_other: &dyn HeldBody, crossed_other: &dyn HeldBody) {
    // backend, as_any: the library's own name and type.
    assert_eq!(crossed.backend().0, "loopback-across");
    assert!(crossed.as_any().is::<solidcraft_kernel_dylib::DylibBody>());
    same("export", direct.export().unwrap().record, crossed.export().unwrap().record);
    same("bounds", direct.bounds(), crossed.bounds());
    same("tolerance", direct.tolerance(), crossed.tolerance());
    same("counts", direct.counts(), crossed.counts());
    same("is_sheet", direct.is_sheet(), crossed.is_sheet());
    same("geometry_bytes", direct.geometry_bytes(), crossed.geometry_bytes());
    same("tessellate", direct.tessellate(0.05, None), crossed.tessellate(0.05, None));
    same("tessellate at an angle", direct.tessellate(0.05, Some(0.3)), crossed.tessellate(0.05, Some(0.3)));
    // display_plan: neither the loopback nor the table gives one; both leave it to the router.
    assert!(direct.display_plan(0.05, None).is_none() && crossed.display_plan(0.05, None).is_none());
    let (o, d) = ([0.0, 0.0, 100.0], [0.0, 0.0, -1.0]);
    same("ray", direct.ray(o, d), crossed.ray(o, d));
    let rays = [(o, d), ([30.0, 20.0, 100.0], d), ([200.0, 0.0, 0.0], [0.0, 1.0, 0.0])];
    same("fire_rays", direct.fire_rays(&rays), crossed.fire_rays(&rays));
    let points = [[0.0, 0.0, 5.0], [0.0, 0.0, 20.0], [100.0, 0.0, 0.0], [40.0, 0.0, 10.0]];
    for p in points {
        same("classify", direct.classify(p), crossed.classify(p));
        same("point_class", direct.point_class(p), crossed.point_class(p));
        same("material_sides_at", direct.material_sides_at(p, [0.0, 0.0, 1.0]), crossed.material_sides_at(p, [0.0, 0.0, 1.0]));
        same("face_distances", direct.face_distances(p, 50.0), crossed.face_distances(p, 50.0));
        same("closest_to_point", direct.closest_to_point(p, &[0, 1, 2], &[0, 1]), crossed.closest_to_point(p, &[0, 1, 2], &[0, 1]));
    }
    same("point_classes", direct.point_classes(&points), crossed.point_classes(&points));
    let column = solidcraft_kernel_api::RunOnColumn {
        origin: [0.0, 0.0, 20.0],
        normal: [0.0, 0.0, 1.0],
        radius: 3.0,
        top: 5.0,
        column_min: [-3.0, -3.0, 20.0],
        column_max: [3.0, 3.0, 25.0],
        plane_limit: 1.0,
        margin: 0.01,
    };
    same("faces_clear_of_run_on", direct.faces_clear_of_run_on(&column), crossed.faces_clear_of_run_on(&column));
    same("region_contacts", direct.region_contacts(), crossed.region_contacts());
    same(
        "parts",
        direct.parts(&[vec![1]]).map(|r| r.map(|v| v.iter().map(made).collect::<Vec<_>>())),
        crossed.parts(&[vec![1]]).map(|r| r.map(|v| v.iter().map(made).collect::<Vec<_>>())),
    );
    let topology = direct.topology().unwrap().unwrap();
    same("topology", Some(Ok(topology.clone())), crossed.topology());
    same("history", direct.history(), crossed.history());
    same("store", direct.store(), crossed.store());
    same("planar_edges_tolerance", direct.planar_edges_tolerance(), crossed.planar_edges_tolerance());
    same("mass", direct.mass(), crossed.mass());
    let faces: Vec<u64> = topology.faces.iter().map(|f| f.id).collect();
    let edges: Vec<u64> = topology.edges.iter().map(|e| e.id).collect();
    let mut vertices: Vec<u64> = topology.edges.iter().flat_map(|e| e.vertices).collect();
    vertices.sort_unstable();
    vertices.dedup();
    same("check", direct.check(None, solidcraft_kernel_api::Rigor::Certified), crossed.check(None, solidcraft_kernel_api::Rigor::Certified));
    same(
        "check of faces",
        direct.check(Some(&faces[..2]), solidcraft_kernel_api::Rigor::Fast),
        crossed.check(Some(&faces[..2]), solidcraft_kernel_api::Rigor::Fast),
    );
    same("prove", direct.prove(None), crossed.prove(None));
    same("edges_within", direct.edges_within(&edges, 0.1), crossed.edges_within(&edges, 0.1));
    let angles = solidcraft_kernel_api::ChainAngles { join: 0.1, smooth: 0.05, stop_where_creases_close: false };
    same("edge_chain", direct.edge_chain(&edges[..1], &[], angles), crossed.edge_chain(&edges[..1], &[], angles));
    same(
        "merge_faces",
        made_r(direct.merge_faces(&edges[..1]).and_then(|r| r.transpose())),
        made_r(crossed.merge_faces(&edges[..1]).and_then(|r| r.transpose())),
    );
    let m = [[1.0, 0.0, 0.0, 5.0], [0.0, 1.0, 0.0, -2.0], [0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]];
    same("moved", made_r(direct.moved(m)), made_r(crossed.moved(m)));
    let scaled = [[2.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    same("transformed", made_r(direct.transformed(scaled)), made_r(crossed.transformed(scaled)));
    same("meets", direct.meets(direct_other, 1e-6), crossed.meets(crossed_other, 1e-6));
    same("interiors_disjoint", direct.interiors_disjoint(direct_other), crossed.interiors_disjoint(crossed_other));
    for &face in &faces {
        same("face_exact", direct.face_exact(face), crossed.face_exact(face));
        same("face_sense", direct.face_sense(face), crossed.face_sense(face));
        same("face_plane", direct.face_plane(face), crossed.face_plane(face));
        same("sketch_plane", direct.sketch_plane(face), crossed.sketch_plane(face));
        same("face_surface", direct.face_surface(face), crossed.face_surface(face));
        same("face_area", direct.face_area(face, 1e-6), crossed.face_area(face, 1e-6));
        let q = [[0.0, 0.0, 20.0], [40.0, 0.0, 10.0], [10.0, 0.0, 25.0]];
        same("face_surface_points", direct.face_surface_points(face, &q), crossed.face_surface_points(face, &q));
        for p in q {
            same("point_on_face", direct.point_on_face(face, p, 1e-3), crossed.point_on_face(face, p, 1e-3));
            same("point_within_face_outline", direct.point_within_face_outline(face, p, 1e-3), crossed.point_within_face_outline(face, p, 1e-3));
            same("face_normal_at", direct.face_normal_at(face, p), crossed.face_normal_at(face, p));
            same("face_line_hit", direct.face_line_hit(face, p, [0.0, 0.0, -1.0]), crossed.face_line_hit(face, p, [0.0, 0.0, -1.0]));
        }
        same(
            "face_square_level",
            direct.face_square_level(face, [0.0, 0.0, 1.0], [0.0; 3]),
            crossed.face_square_level(face, [0.0, 0.0, 1.0], [0.0; 3]),
        );
    }
    for &v in &vertices {
        same("vertex_point", direct.vertex_point(v), crossed.vertex_point(v));
        same("vertex_tolerance", direct.vertex_tolerance(v), crossed.vertex_tolerance(v));
    }
    for &edge in &edges {
        same("edge_tolerance", direct.edge_tolerance(edge), crossed.edge_tolerance(edge));
        same("edge_datum", direct.edge_datum(edge), crossed.edge_datum(edge));
        let (dc, cc) = (direct.edge_curve(edge).unwrap().unwrap(), crossed.edge_curve(edge).unwrap().unwrap());
        same("curve interval", dc.interval(), cc.interval());
        same("curve kind", dc.kind(), cc.kind());
        same("curve exact", dc.exact(), cc.exact());
        let [t0, t1] = dc.interval();
        for t in [t0, 0.25 * t0 + 0.75 * t1, 0.5 * (t0 + t1), t1] {
            same("curve point", dc.point(t), cc.point(t));
            same("curve tangent", dc.tangent(t), cc.tangent(t));
        }
    }
    same_queries(direct, crossed, &faces, &edges);
}

/// Every `HeldQueries` method of a body's queries, the same both ways: all 20.
fn same_queries(direct: &dyn HeldBody, crossed: &dyn HeldBody, faces: &[u64], edges: &[u64]) {
    let (dq, cq) = (direct.queries().unwrap().unwrap(), crossed.queries().unwrap().unwrap());
    for &edge in edges {
        same("edge_interval", dq.edge_interval(edge), cq.edge_interval(edge));
        same("edge_faces", dq.edge_faces(edge), cq.edge_faces(edge));
        same("edge_is_line", dq.edge_is_line(edge), cq.edge_is_line(edge));
        same("edge_points", dq.edge_points(edge, 0.01), cq.edge_points(edge, 0.01));
        same("edge_distance", dq.edge_distance(edge, [0.0, 0.0, 20.0], 0.01), cq.edge_distance(edge, [0.0, 0.0, 20.0], 0.01));
        if let Some([t0, t1]) = dq.edge_interval(edge) {
            for t in [t0, 0.5 * (t0 + t1), t1] {
                same("edge_at", dq.edge_at(edge, t), cq.edge_at(edge, t));
            }
        }
    }
    for &face in faces {
        let p = [0.0, 0.0, 20.0];
        same("face_uv", dq.face_uv(face, p, 1e-3), cq.face_uv(face, p, 1e-3));
        for uv in [[0.0, 0.0], [0.5, 0.5], [1.0, 0.25]] {
            same("face_normal", dq.face_normal(face, uv), cq.face_normal(face, uv));
            same("face_point", dq.face_point(face, uv), cq.face_point(face, uv));
        }
        same("face_contains", dq.face_contains(face, p, 1e-3), cq.face_contains(face, p, 1e-3));
        same("cylinder_angle_in_v", dq.cylinder_angle_in_v(face), cq.cylinder_angle_in_v(face));
        same("cylinder_axial_extent", dq.cylinder_axial_extent(face, 1e-6), cq.cylinder_axial_extent(face, 1e-6));
    }
    for p in [[0.0, 0.0, 20.0], [40.0, 0.0, 10.0], [35.0, 20.0, 10.0]] {
        same("faces_at", dq.faces_at(p, 1e-3), cq.faces_at(p, 1e-3));
        same("closest_in_ball_known", dq.closest_in_ball_known(p, 5.0, 1e-3), cq.closest_in_ball_known(p, 5.0, 1e-3));
    }
    let samples = [([0.0, 0.0, 20.0], [0.0, 0.0, 1.0]), ([0.0, 0.0, 0.0], [0.0, 0.0, -1.0])];
    same("faces_against", dq.faces_against([0.0, 0.0, 1.0], &samples, 1e-3), cq.faces_against([0.0, 0.0, 1.0], &samples, 1e-3));
    let (o, d) = ([0.0, 0.0, 100.0], [0.0, 0.0, -1.0]);
    same("ray", dq.ray(o, d, 1e-6, 1e3), cq.ray(o, d, 1e-6, 1e3));
    same("ray_known", dq.ray_known(o, d, 1e-6, 1e3), cq.ray_known(o, d, 1e-6, 1e3));
    same("outline_stretches", dq.outline_stretches([0.0, -1.0, 0.0], 100.0), cq.outline_stretches([0.0, -1.0, 0.0], 100.0));
    let sharp = dq.sharp_convex_edges(0.3, 1e-3);
    same("sharp_convex_edges", sharp.clone(), cq.sharp_convex_edges(0.3, 1e-3));
    for p in [[40.0, 25.0, 20.0], [0.0, 0.0, 10.0]] {
        same("point_near_edges", dq.point_near_edges(&sharp, p, 0.5), cq.point_near_edges(&sharp, p, 0.5));
    }
}

/// A second body touching the part's top face, both ways, for the questions about two bodies.
fn other(k: &dyn HeldKernel) -> Arc<dyn HeldBody> {
    k.primitive(&Primitive::Box { a: v(20.0, -5.0, 20.0), b: v(30.0, 5.0, 25.0) }).unwrap().unwrap()
}

#[test]
fn a_body_across_the_abi_answers_every_question_as_the_kernel_does() {
    let _serial = one_at_a_time();
    let k = across();
    let before = solidcraft_kernel_abi_export::live_handles();
    {
        let (direct, crossed) = (part(&LoopbackKernel), part(&k));
        let (direct_other, crossed_other) = (other(&LoopbackKernel), other(&k));
        same_answers(direct.as_ref(), crossed.as_ref(), direct_other.as_ref(), crossed_other.as_ref());
    }
    assert_eq!(solidcraft_kernel_abi_export::live_handles(), before, "every body and object handed out comes back");
}

#[test]
fn operations_by_number_cross_whole() {
    let _serial = one_at_a_time();
    let k = across();
    let crossed = part(&k);
    let direct = part(&LoopbackKernel);
    let (direct_other, crossed_other) = (other(&LoopbackKernel), other(&k));
    // A chamfer and a shell, the operations a design runs beyond the table's own.
    let top_edge = [v(0.0, 25.0, 20.0)];
    let (dc, cc) =
        (LoopbackKernel.chamfer(direct.as_ref(), &top_edge, 2.0).unwrap().unwrap(), k.chamfer(crossed.as_ref(), &top_edge, 2.0).unwrap().unwrap());
    same_answers(dc.as_ref(), cc.as_ref(), direct_other.as_ref(), crossed_other.as_ref());
    let open = [v(0.0, 0.0, 30.0)];
    let (ds, cs) = (LoopbackKernel.shell(dc.as_ref(), &open, 1.5).unwrap().unwrap(), k.shell(cc.as_ref(), &open, 1.5).unwrap().unwrap());
    same_answers(ds.as_ref(), cs.as_ref(), direct_other.as_ref(), crossed_other.as_ref());
    // A sweep along a path of a line and an arc, and a helix: the owned forms of their paths.
    let plane = solidcraft_kernel_api::Plane::XY;
    let region = solidcraft_kernel_api::Region2 {
        outer: solidcraft_kernel_api::Loop2::circle(solidcraft_kernel_api::Vec2 { x: 0.0, y: 0.0 }, 2.0),
        holes: Vec::new(),
    };
    let path = [
        solidcraft_kernel_api::PathSpan::Line { a: v(0.0, 0.0, 0.0), b: v(0.0, 0.0, 20.0) },
        solidcraft_kernel_api::PathSpan::Arc {
            a: v(0.0, 0.0, 20.0),
            center: v(10.0, 0.0, 20.0),
            axis: v(0.0, 1.0, 0.0),
            angle: std::f64::consts::FRAC_PI_2,
        },
    ];
    let options = solidcraft_kernel_api::SweepOptions::default();
    same("sweep", made_r(LoopbackKernel.sweep(&plane, &region, &path, &options)), made_r(k.sweep(&plane, &region, &path, &options)));
    let helix = solidcraft_kernel_api::Helix {
        origin: v(10.0, 0.0, 0.0),
        axis: v(0.0, 0.0, 1.0),
        pitch: 8.0,
        turns: 2.0,
        law: None,
        continuous_flanks: false,
    };
    same("sweep_helix", made_r(LoopbackKernel.sweep_helix(&plane, &region, &helix)), made_r(k.sweep_helix(&plane, &region, &helix)));
    // The kernel's continuity levels, asked once.
    let by = solidcraft_kernel_api::Construction::Patch;
    assert_eq!(k.continuity_levels(by), LoopbackKernel.continuity_levels(by));
    // A body's record imported: the same body back.
    let exported = direct.export().unwrap();
    let (di, ci) = (LoopbackKernel.import(&exported).unwrap().unwrap(), k.import(&exported).unwrap().unwrap());
    assert_eq!((ci.faces, ci.edges), (di.faces, di.edges), "imported ids");
    assert_eq!(ci.body.mass().unwrap().unwrap(), di.body.mass().unwrap().unwrap(), "imported mass");
}

#[test]
fn an_answer_the_host_cannot_read_leaks_no_handle() {
    let _serial = one_at_a_time();
    let k = across();
    let a = k.primitive(&Primitive::Box { a: v(0.0, 0.0, 0.0), b: v(2.0, 2.0, 2.0) }).unwrap().unwrap();
    let b = k.primitive(&Primitive::Box { a: v(1.0, 1.0, 1.0), b: v(3.0, 3.0, 3.0) }).unwrap().unwrap();
    let before = solidcraft_kernel_abi_export::live_handles();
    // The union's answer is a body handle; read as text, it does not read.
    let read = solidcraft_kernel_dylib::call_reading_as::<String>(&k, solidcraft_kernel_abi::op::UNION_ALL, &[a.as_ref(), b.as_ref()], &());
    assert!(matches!(read, Some(Err(_))), "{read:?}");
    assert_eq!(solidcraft_kernel_abi_export::live_handles(), before, "the body the unread answer handed out was released");
    // The same answer read as itself: one more handle, released with the body.
    let u = k.union_all(&[a.as_ref(), b.as_ref()]).unwrap().unwrap();
    assert_eq!(solidcraft_kernel_abi_export::live_handles(), before + 1);
    drop(u);
    assert_eq!(solidcraft_kernel_abi_export::live_handles(), before);
}

#[test]
fn a_body_of_another_kernel_is_not_taken() {
    let _serial = one_at_a_time();
    let k = across();
    let foreign = LoopbackKernel.primitive(&Primitive::Box { a: v(0.0, 0.0, 0.0), b: v(1.0, 1.0, 1.0) }).unwrap().unwrap();
    assert!(k.chamfer(foreign.as_ref(), &[v(0.5, 0.0, 0.0)], 0.1).is_none(), "an operand the library does not hold is the router's to import");
}
