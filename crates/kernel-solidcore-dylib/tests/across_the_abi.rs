//! The loopback kernel asked through the whole C table (exported, then loaded back from its
//! entry in this process) answers as the loopback asked directly: every question the router
//! reads instead of a record, and the operations a design runs, cross whole.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

use std::sync::Arc;

use solidcraft_kernel_api::{BoolOp, FilletTurn, HeldBody, HeldKernel, Primitive, Vec3};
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

/// Every question the router asks of a held body, the same both ways.
fn same_answers(direct: &dyn HeldBody, crossed: &dyn HeldBody) {
    let topology = direct.topology().unwrap().unwrap();
    assert_eq!(crossed.topology().unwrap().unwrap(), topology, "topology");
    assert_eq!(crossed.history().map(Result::unwrap), direct.history().map(Result::unwrap), "history");
    assert_eq!(crossed.counts(), direct.counts(), "counts");
    assert_eq!(crossed.bounds(), direct.bounds(), "bounds");
    assert_eq!(crossed.geometry_bytes(), direct.geometry_bytes(), "geometry bytes");
    for face in topology.faces.iter().map(|f| f.id) {
        assert_eq!(crossed.face_exact(face).unwrap().unwrap(), direct.face_exact(face).unwrap().unwrap(), "face {face} exact");
        assert_eq!(crossed.face_sense(face).map(Result::unwrap), direct.face_sense(face).map(Result::unwrap), "face {face} sense");
        assert_eq!(crossed.face_plane(face).map(Result::unwrap), direct.face_plane(face).map(Result::unwrap), "face {face} plane");
        assert_eq!(crossed.face_surface(face).map(Result::unwrap), direct.face_surface(face).map(Result::unwrap), "face {face} surface");
        assert_eq!(crossed.face_area(face, 1e-6).map(Result::unwrap), direct.face_area(face, 1e-6).map(Result::unwrap), "face {face} area");
    }
    let (dq, cq) = (direct.queries().unwrap().unwrap(), crossed.queries().unwrap().unwrap());
    for edge in topology.edges.iter().map(|e| e.id) {
        let (dc, cc) = (direct.edge_curve(edge).unwrap().unwrap(), crossed.edge_curve(edge).unwrap().unwrap());
        assert_eq!(cc.interval(), dc.interval(), "edge {edge} interval");
        assert_eq!(cc.kind(), dc.kind(), "edge {edge} kind");
        assert_eq!(cc.exact(), dc.exact(), "edge {edge} exact");
        let [t0, t1] = dc.interval();
        for t in [t0, 0.5 * (t0 + t1), t1] {
            assert_eq!(cc.point(t), dc.point(t), "edge {edge} point at {t}");
            assert_eq!(cc.tangent(t), dc.tangent(t), "edge {edge} tangent at {t}");
            assert_eq!(cq.edge_at(edge, t), dq.edge_at(edge, t), "edge {edge} queried at {t}");
        }
        assert_eq!(cq.edge_faces(edge), dq.edge_faces(edge), "edge {edge} faces");
        assert_eq!(cq.edge_points(edge, 0.01), dq.edge_points(edge, 0.01), "edge {edge} points");
        assert_eq!(crossed.edge_tolerance(edge).map(Result::unwrap), direct.edge_tolerance(edge).map(Result::unwrap), "edge {edge} tolerance");
    }
    let ray = ([0.0, 0.0, 100.0], [0.0, 0.0, -1.0]);
    assert_eq!(cq.ray(ray.0, ray.1, 1e-6, 1e3), dq.ray(ray.0, ray.1, 1e-6, 1e3), "queried ray");
    assert_eq!(crossed.fire_rays(&[ray]), direct.fire_rays(&[ray]), "fired ray");
    assert_eq!(crossed.point_class([0.0, 0.0, 5.0]).map(Result::unwrap), direct.point_class([0.0, 0.0, 5.0]).map(Result::unwrap), "point class");
    let (dm, cm) = (direct.mass().unwrap().unwrap(), crossed.mass().unwrap().unwrap());
    assert_eq!(cm, dm, "mass");
}

#[test]
fn a_body_across_the_abi_answers_every_question_as_the_kernel_does() {
    let (direct, crossed) = (part(&LoopbackKernel), part(&across()));
    same_answers(direct.as_ref(), crossed.as_ref());
}

#[test]
fn operations_by_number_cross_whole() {
    let k = across();
    let crossed = part(&k);
    let direct = part(&LoopbackKernel);
    // A chamfer and a shell, the operations a design runs beyond the table's own.
    let top_edge = [v(0.0, 25.0, 20.0)];
    let (dc, cc) =
        (LoopbackKernel.chamfer(direct.as_ref(), &top_edge, 2.0).unwrap().unwrap(), k.chamfer(crossed.as_ref(), &top_edge, 2.0).unwrap().unwrap());
    same_answers(dc.as_ref(), cc.as_ref());
    let open = [v(0.0, 0.0, 30.0)];
    let (ds, cs) = (LoopbackKernel.shell(dc.as_ref(), &open, 1.5).unwrap().unwrap(), k.shell(cc.as_ref(), &open, 1.5).unwrap().unwrap());
    same_answers(ds.as_ref(), cs.as_ref());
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
fn a_body_of_another_kernel_is_not_taken() {
    let k = across();
    let foreign = LoopbackKernel.primitive(&Primitive::Box { a: v(0.0, 0.0, 0.0), b: v(1.0, 1.0, 1.0) }).unwrap().unwrap();
    assert!(k.chamfer(foreign.as_ref(), &[v(0.5, 0.0, 0.0)], 0.1).is_none(), "an operand the library does not hold is the router's to import");
}
