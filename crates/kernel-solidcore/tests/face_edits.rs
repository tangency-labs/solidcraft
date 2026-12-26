//! Face edits (offset, move and turn faces) on imported parts, with "Certify geometry" off, the
//! app's default for new designs: the body built must be the one the certified run builds.

// The adapter's own tests and examples, written against the router's name for it.
extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::Vec3;
use solidcraft_kernel::rigor::{Rigor, with_rigor};
use solidcraft_kernel::{Body, MeshTolerance, measure, offset_faces, step_import, transform_face, validity};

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
