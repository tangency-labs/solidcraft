//! [`Body::mesh_shared`] (#27955): the mesh [`Body::mesh`] gives, as the kept `Arc<Mesh>` itself
//! instead of a copy, for a caller that only reads it ([`crate::topo::cylinder_face_at`]).

use cad_geom::det::DetMath;
use std::sync::Arc;

use solidcore_record::Vec3;

use crate::body::Body;
use crate::{BoolOp, DisplayShare, boolean, box_solid, cylinder};

/// A 120 × 80 × 12 plate with eight holes through it along z, of four radii, and one along x
/// through its side.
fn drilled_plate() -> Body {
    let mut plate = box_solid(Vec3::ZERO, Vec3::new(120.0, 80.0, 12.0)).unwrap();
    for i in 0..4 {
        for j in 0..2 {
            let at = Vec3::new(15.0 + 30.0 * f64::from(i), 20.0 + 40.0 * f64::from(j), -1.0);
            let hole = cylinder(at, Vec3::Z, 2.0 + 0.5 * f64::from(i), 14.0).unwrap();
            plate = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
        }
    }
    let across = cylinder(Vec3::new(-1.0, 40.0, 6.0), Vec3::X, 3.0, 122.0).unwrap();
    boolean(&plate, &across, BoolOp::Cut).unwrap().unwrap()
}

/// `plate` turned and moved, showing `plate`'s display placed (a part's placed copy).
fn placed_copy(plate: &Body) -> Body {
    let (angle, shift) = (0.7f64, Vec3::new(50.0, -20.0, 5.0));
    let (c, s) = (angle.det_cos(), angle.det_sin());
    let t = [[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [shift.x, shift.y, shift.z, 1.]];
    crate::transform(plate, shift, Vec3::ZERO, Vec3::Z, angle).unwrap().with_display_share(&DisplayShare::new(plate.clone()), t)
}

/// `b` as the loopback kernel holds it, when that kernel is built.
#[cfg(feature = "backend-loopback")]
fn held(b: &Body) -> Vec<(&'static str, Body)> {
    vec![("held plate", crate::loopback::hold(Body::from_record_unheld(b.record().clone()).unwrap()))]
}

/// `b` as the loopback kernel holds it, when that kernel is built.
#[cfg(not(feature = "backend-loopback"))]
fn held(_: &Body) -> Vec<(&'static str, Body)> {
    Vec::new()
}

/// [`Body::mesh_shared`] gives the mesh [`Body::mesh`] gives, to the bit, from each place a mesh
/// comes from (the recent meshes, a body's memo, a placed copy's original, a mesh body); a body
/// keeping its meshes gives the kept mesh itself, where `mesh` copies it.
#[test]
fn the_shared_mesh_is_the_mesh() {
    let plate = drilled_plate();
    let kept = plate.keeping_meshes();
    let tol = crate::display_tolerance(plate.size());
    let solid = plate.mesh(&tol).unwrap();
    let mesh_body = crate::mesh_body(&solid.positions, &solid.triangles).unwrap();
    let bodies = [
        vec![("plate", plate.clone()), ("keeping meshes", kept.clone()), ("placed copy", placed_copy(&plate)), ("mesh body", mesh_body)],
        held(&plate),
    ];
    for (what, b) in bodies.into_iter().flatten() {
        let t = crate::display_tolerance(b.size());
        let shared = b.mesh_shared(&t).unwrap();
        assert_eq!(format!("{:?}", *shared), format!("{:?}", b.mesh(&t).unwrap()), "{what}");
    }
    let (a, b) = (kept.mesh_shared(&tol).unwrap(), kept.mesh_shared(&tol).unwrap());
    assert!(Arc::ptr_eq(&a, &b), "the kept mesh, not a copy");
    assert_ne!(kept.mesh(&tol).unwrap().positions.as_ptr(), a.positions.as_ptr(), "`mesh` gives a copy of its own");
}

/// The triangles of the mesh copied per call, by `mesh` and by `mesh_shared`, on the drilled
/// plate and on a larger plate with a rod and twelve holes.
/// `cargo test -p solidcraft-kernel-solidcore --lib mesh_copied_per_call -- --ignored --nocapture`
#[test]
#[ignore = "bench: prints the counts"]
fn mesh_copied_per_call() {
    // The mesh memo tests' plate: 300 × 200 × 3 with a rod along its edge and twelve holes.
    let mut big = box_solid(Vec3::ZERO, Vec3::new(300.0, 200.0, 3.0)).unwrap();
    big = boolean(&big, &cylinder(Vec3::new(0.0, 0.0, 3.0), Vec3::X, 4.0, 300.0).unwrap(), BoolOp::Union).unwrap().unwrap();
    for k in 0..12 {
        let hole = cylinder(Vec3::new(20.0 + 22.0 * f64::from(k), 100.0, -1.0), Vec3::Z, 2.6, 5.0).unwrap();
        big = boolean(&big, &hole, BoolOp::Cut).unwrap().unwrap();
    }
    println!("| Body | `mesh` | `mesh_shared` |");
    println!("|---|---:|---:|");
    for (what, b) in [("plate", drilled_plate()), ("big plate", big)] {
        let kept = b.keeping_meshes();
        let t = crate::display_tolerance(b.size());
        let shared = kept.mesh_shared(&t).unwrap();
        let copied = usize::from(kept.mesh(&t).unwrap().positions.as_ptr() != shared.positions.as_ptr()) * shared.triangles.len();
        let again = usize::from(!Arc::ptr_eq(&shared, &kept.mesh_shared(&t).unwrap())) * shared.triangles.len();
        println!("| {what}: triangles copied per call | {copied} | {again} |");
    }
}
