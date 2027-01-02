//! Face edits (offset, move and turn faces) on imported parts, with "Certify geometry" off, the
//! app's default for new designs: the body built must be the one the certified run builds.

// The adapter's own tests and examples, written against the router's name for it.
extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::Vec3;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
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

/// The bore's profile: the cubic (r, z) through (2, −3) (2.3, −1) (2.1, 1) (2.5, 3), whose z is
/// −3 + 6t.
const BORE: [[f64; 2]; 4] = [[2.0, -3.0], [2.3, -1.0], [2.1, 1.0], [2.5, 3.0]];

/// A ring quarter in the quadrant x, y < 0: the bore closed out to r = 5 between z = ±3, turned a
/// whole turn about z, cut by the box [−6, −0.5]² × [−4, 4], then moved by `by`. Its faces: the
/// bore (a turned net), the cylinder r = 5, the top z = 3, the bottom z = −3, and the planes
/// x = −0.5 and y = −0.5.
fn ring_quarter(by: Vec3) -> Body {
    let p = |[x, y]: [f64; 2]| Vec2::new(x, y);
    let [p0, p1, p2, p3] = BORE.map(p);
    let segs = vec![
        Seg2::Cubic { p0, p1, p2, p3 },
        Seg2::Line { a: p3, b: p([5.0, 3.0]) },
        Seg2::Line { a: p([5.0, 3.0]), b: p([5.0, -3.0]) },
        Seg2::Line { a: p([5.0, -3.0]), b: p0 },
    ];
    let side = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let ring =
        solidcraft_kernel::build::revolve_joining_arcs_and_curves(&side, &[region], p([0.0, 0.0]), p([0.0, 1.0]), std::f64::consts::TAU, &|_, _| {
            false
        })
        .unwrap()
        .remove(0);
    let cut = solidcraft_kernel::box_solid(Vec3::new(-6.0, -6.0, -4.0), Vec3::new(-0.5, -0.5, 4.0)).unwrap();
    let quarter = solidcraft_kernel::boolean(&ring, &cut, solidcraft_kernel::BoolOp::Intersect).unwrap().unwrap();
    let m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [by.x, by.y, by.z, 1.0]];
    solidcraft_kernel::transform_matrix(&quarter, m).unwrap()
}

/// The bore's profile at `t`, moved `d` along its normal into the material (towards +r): the point
/// (r, z) and the profile's tangent (dr, dz) there.
fn bore_moved(t: f64, d: f64) -> ([f64; 2], [f64; 2]) {
    let s = 1.0 - t;
    let b = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    let db = [-3.0 * s * s, 3.0 * s * s - 6.0 * s * t, 6.0 * s * t - 3.0 * t * t, 3.0 * t * t];
    let sum = |w: [f64; 4], k: usize| w.iter().zip(BORE).map(|(w, p)| w * p[k]).sum::<f64>();
    let ([r, z], [dr, dz]) = ([sum(b, 0), sum(b, 1)], [sum(db, 0), sum(db, 1)]);
    let l = cad_geom::det::hypot(dr, dz);
    ([r + d * dz / l, z - d * dr / l], [dr, dz])
}

/// The radius of the bore moved `d` at height `z`, by bisection on the profile; above the moved
/// profile's top end, on the tangent line there moved with it.
fn bore_radius(z: f64, d: f64) -> f64 {
    let ([r1, z1], [dr1, dz1]) = bore_moved(1.0, d);
    if z > z1 {
        return r1 + (z - z1) * dr1 / dz1;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if bore_moved(mid, d).0[1] < z { lo = mid } else { hi = mid }
    }
    bore_moved(0.5 * (lo + hi), d).0[0]
}

/// The ring quarter's volume with its bore moved `d` into the material: the integral over z in
/// [−3, 3] of the region |x|, |y| ≥ 0.5 of the quadrant between the bore's radius and 5, whose
/// area within radius r is G(r) = r²/2 (acos(0.5/r) − asin(0.5/r)) − √(r² − 0.25)/2, by Simpson's
/// rule on 2000 steps below the moved profile's top end and 20 above it.
fn ring_quarter_volume(d: f64) -> f64 {
    let g = |r: f64| r * r / 2.0 * (cad_geom::det::acos(0.5 / r) - cad_geom::det::asin(0.5 / r)) - (r * r - 0.25).sqrt() / 2.0;
    let simpson = |a: f64, b: f64, n: u32| {
        let h = (b - a) / f64::from(n);
        let sum: f64 = (0..=n)
            .map(|i| {
                let weight = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                weight * (g(5.0) - g(bore_radius(a + f64::from(i) * h, d)))
            })
            .sum();
        sum * h / 3.0
    };
    assert!(bore_moved(0.0, d).0[1] <= -3.0);
    let end = bore_moved(1.0, d).0[1].min(3.0);
    simpson(-3.0, end, 2000) + if end < 3.0 { simpson(end, 3.0, 20) } else { 0.0 }
}

/// A ring quarter's bore moved 0.1 into the material builds the same body at the origin and moved
/// 10000 along x. Moved, the bore's partials were enclosed about the origin, 1e4 away, where the
/// enclosure of a rational net's partials grows with that distance times its weights' spread, and
/// the face was refused as unproved. Enclosed about a point by each box, the meetings are proved.
/// The closed form runs the moved bore on past its top end along its tangent line, one way to run
/// it on; the kernel's own way agrees with it within 1e-6.
#[test]
fn a_ring_quarters_bore_moved_builds_the_same_body_far_from_the_origin() {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let bore = Vec3::new(-2.2125 * h, -2.2125 * h, 0.0);
    let volume = |by: Vec3| {
        let built = offset_faces(&ring_quarter(by), &[bore + by], -0.1).unwrap();
        assert!(built.is_manifold_solid().unwrap());
        measure(&built).unwrap().volume
    };
    let (origin, far) = (volume(Vec3::ZERO), volume(Vec3::new(1e4, 0.0, 0.0)));
    assert!((origin - far).abs() < 1e-9, "{origin} at the origin, {far} 1e4 along x");
    let want = ring_quarter_volume(0.1);
    assert!((far - want).abs() < 1e-6, "{far} where the closed form is {want}");
}
