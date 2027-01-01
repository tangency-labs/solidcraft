//! Face edits (offset, move and turn faces) on imported parts, with "Certify geometry" off, the
//! app's default for new designs: the body built must be the one the certified run builds.

// The adapter's own tests and examples, written against the router's name for it.
extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::rigor::{Rigor, with_rigor};
use solidcraft_kernel::{
    Body, BoolOp, ExportBody, FaceSurface, MeshTolerance, StepHeader, boolean, box_solid, chamfer, cylinder, delete_faces, face_surface, fillet,
    measure, offset_faces, spline_face_surface, step_export_bodies, step_import, transform_face, validity,
};

/// NIST CTC-01 (the NIST MBE PMI Validation and Conformance Testing Project, public domain):
/// a plate of 139 faces whose tolerance is 0.0254.
fn ctc_01() -> Body {
    let text = include_str!("fixtures/nist_ctc_01_asme1_rd.stp");
    let read = step_import(text).unwrap();
    let body = &read.bodies.first().expect("one body").body;
    Body::from_record(body.record().clone()).unwrap()
}

/// A point inside face `face`: the centroid of its largest display triangle, with the face's
/// normal there.
fn on_face(b: &Body, face: usize) -> (Vec3, Vec3) {
    let size = b.size();
    let mesh = b.mesh(&MeshTolerance { chord: (size * 1e-3).max(1e-3), angle: Some(0.3) }).unwrap();
    let mut best: Option<(f64, Vec3, Vec3)> = None;
    for (t, tri) in mesh.triangles.iter().enumerate() {
        if mesh.tri_face.get(t).copied() != Some(u32::try_from(face).unwrap()) {
            continue;
        }
        let p: Vec<Vec3> = tri.iter().map(|&i| mesh.positions[i as usize]).collect();
        let area = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
        if best.is_none_or(|(a, _, _)| area > a) {
            let n = tri.iter().map(|&i| mesh.normals[i as usize]).fold(Vec3::ZERO, |a, b| a + b);
            best = Some((area, (p[0] + p[1] + p[2]) * (1.0 / 3.0), n.normalized().unwrap()));
        }
    }
    let (_, at, normal) = best.expect("the face is drawn");
    (at, normal)
}

/// The edit `edit` run certified and fast: both build, the fast body is a valid closed solid that
/// reads back, its edges are within the record's 1 mm, and its volume is the certified one.
fn fast_builds_the_certified_body(what: &str, edit: impl Fn() -> Body) {
    let certified = with_rigor(Rigor::Certified, &edit);
    let fast = with_rigor(Rigor::Fast, &edit);
    assert!(certified.is_manifold_solid().unwrap(), "{what}: certified not a solid");
    assert!(fast.is_manifold_solid().unwrap(), "{what}: fast not a solid");
    assert!(validity(&fast).record.is_ok(), "{what}: fast fails the record check");
    let widest = fast.record().edges.iter().map(|e| e.tolerance).fold(0.0_f64, f64::max);
    assert!(widest <= 1.0, "{what}: an edge tolerance of {widest}");
    let (v_certified, v_fast) = (measure(&certified).unwrap().volume, measure(&fast).unwrap().volume);
    assert!((v_fast - v_certified).abs() <= 1e-9 * v_certified, "{what}: volume {v_fast} where certified is {v_certified}");
}

/// With "Certify geometry" off, offsetting, moving or turning a face of CTC-01 by 2 raised edges
/// to 4 and more from sampled trim gaps that the proof does not enclose (trims already on the
/// moved face, their edges' curves not yet moved), and the body could not be read back.
#[test]
fn ctc_01_face_edits_build_with_certify_off_as_certified() {
    let part = ctc_01();
    for face in [0, 46, 104] {
        let (at, normal) = on_face(&part, face);
        fast_builds_the_certified_body(&format!("offset face {face} by 2"), || offset_faces(&part, &[at], 2.0).unwrap());
        fast_builds_the_certified_body(&format!("move face {face} by 2"), || transform_face(&part, at, normal * 2.0, at, Vec3::Z, 0.0).unwrap());
    }
    let (at, normal) = on_face(&part, 0);
    let axis = normal.cross(if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Y }).normalized().unwrap();
    fast_builds_the_certified_body("turn face 0 by 2 degrees", || transform_face(&part, at, Vec3::ZERO, at, axis, 2f64.to_radians()).unwrap());
}

/// `b` written as STEP and read back.
fn through_step(b: &Body) -> Body {
    let text = step_export_bodies(&[ExportBody { name: "part".into(), body: b, color: None }], &StepHeader::default()).unwrap();
    step_import(&text).unwrap().bodies.remove(0).body
}

/// A round all the way round a shaft's end, a hole's rim and a shoulder's foot, read from a file:
/// the cylinder beside it ends where the round starts, so its surface has to run on to the sharp
/// circle. Delete Face puts that circle back; each volume is the part's before the round.
#[test]
fn a_ring_round_read_from_a_file_comes_off() {
    use std::f64::consts::PI;
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 24.0, 10.0)).unwrap();
    let hole = cylinder(Vec3::new(12.0, 12.0, 0.0), Vec3::Z, 3.0, 10.0).unwrap();
    let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
    let thin = cylinder(Vec3::ZERO, Vec3::Z, 6.0, 60.0).unwrap();
    let parts = [
        ("shaft", shaft.clone(), Vec3::new(10.0, 0.0, 40.0), 4000.0 * PI),
        ("hole", boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap(), Vec3::new(15.0, 12.0, 10.0), 9600.0 - 90.0 * PI),
        ("shoulder", boolean(&shaft, &thin, BoolOp::Union).unwrap().unwrap(), Vec3::new(6.0, 0.0, 40.0), 4720.0 * PI),
    ];
    for (name, sharp, edge, volume) in parts {
        let read = through_step(&fillet(&sharp, &[edge], 1.0).unwrap());
        let rounds: Vec<usize> = (0..read.face_count()).filter(|&f| matches!(face_surface(&read, f), Some(FaceSurface::Torus { .. }))).collect();
        assert!(!rounds.is_empty(), "{name}");
        let healed = delete_faces(&read, &rounds).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(healed.validity().is_empty(), "{name}: {:?}", healed.validity());
        let got = measure(&healed).unwrap().volume;
        assert!((got - volume).abs() < 1e-6 * volume, "{name}: volume {got}, want {volume}");
        assert_eq!(healed.face_count(), sharp.face_count(), "{name}");
    }
}

/// Where three rounds meet, a file holds the ball as a spline. It is named as the ball it is, by
/// its centre and radius, and no other face is.
#[test]
fn a_ball_corner_read_from_a_file_is_named_a_ball() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 24.0, 10.0)).unwrap();
    let edges = [Vec3::new(20.0, 0.0, 10.0), Vec3::new(40.0, 12.0, 10.0), Vec3::new(40.0, 0.0, 5.0)];
    let read = through_step(&fillet(&block, &edges, 2.0).unwrap());
    let balls: Vec<_> = (0..read.face_count()).filter_map(|f| spline_face_surface(&read, f)).collect();
    let [FaceSurface::Sphere { center, radius }] = balls[..] else { panic!("{balls:?}") };
    assert!((center - Vec3::new(38.0, 2.0, 8.0)).length() < 1e-9, "{center:?}");
    assert!((radius - 2.0).abs() < 1e-9, "{radius}");
}

/// A point on each edge round the top of the block of 60 x 40 x 10 mm with corners of R5.
fn top_edges() -> Vec<Vec3> {
    let in_by = 5.0 - 5.0 * 0.5_f64.sqrt();
    let sides = [(30.0, 0.0), (60.0, 20.0), (30.0, 40.0), (0.0, 20.0)];
    let corners = [(in_by, in_by), (60.0 - in_by, in_by), (60.0 - in_by, 40.0 - in_by), (in_by, 40.0 - in_by)];
    sides.into_iter().chain(corners).map(|(x, y)| Vec3::new(x, y, 10.0)).collect()
}

/// A chamfer round the top of a block with a rounded corner leaves the corner in two pieces when it
/// comes off, one of them a spline (#37827). That one is named the cylinder it is, so the corner
/// can be taken as a whole, and the block is back: 60·40·10 mm³.
#[test]
fn a_cylinder_run_on_as_a_spline_is_named_a_cylinder() {
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
    let corners = [(0.0, 0.0), (60.0, 0.0), (60.0, 40.0), (0.0, 40.0)].map(|(x, y)| Vec3::new(x, y, 5.0));
    let round = fillet(&block, &corners, 5.0).unwrap();
    let read = through_step(&chamfer(&round, &top_edges(), 1.5).unwrap());
    let slanted = |b: &Body, f: usize| match face_surface(b, f) {
        Some(FaceSurface::Plane { normal, .. }) => (normal.z.abs() - 0.5_f64.sqrt()).abs() < 1e-6,
        Some(FaceSurface::Cone { .. }) => true,
        _ => false,
    };
    let ring: Vec<usize> = (0..read.face_count()).filter(|&f| slanted(&read, f)).collect();
    assert_eq!(ring.len(), 8);
    let bare = delete_faces(&read, &ring).unwrap();
    let shape = |f: usize| face_surface(&bare, f).or_else(|| spline_face_surface(&bare, f));
    let corner = |f: &usize| matches!(shape(*f), Some(FaceSurface::Cylinder { radius, .. }) if (radius - 5.0).abs() < 1e-6);
    let corners: Vec<usize> = (0..bare.face_count()).filter(corner).collect();
    assert_eq!(bare.face_count() - corners.len(), 6, "every face that is not flat is a corner");
    let healed = delete_faces(&bare, &corners).unwrap();
    assert!((measure(&healed).unwrap().volume - 24_000.0).abs() < 1e-4);
    assert_eq!(healed.face_count(), 6);
}
