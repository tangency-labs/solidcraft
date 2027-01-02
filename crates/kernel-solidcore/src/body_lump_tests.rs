use super::*;
use crate::{BoolOp, boolean, box_solid, measure, sphere, step_export, step_import};
use cad_geom::det::DetMath;

fn cube(half: f64) -> Body {
    box_solid(Vec3::new(-half, -half, -half), Vec3::new(half, half, half)).unwrap()
}

fn nested_island() -> Body {
    let hollow = boolean(&cube(50.0), &cube(40.0), BoolOp::Cut).unwrap().unwrap();
    // This order puts the containing outer shell ahead of the disconnected island.
    let joined = boolean(&cube(20.0), &hollow, BoolOp::Union).unwrap().unwrap();
    boolean(&joined, &cube(10.0), BoolOp::Cut).unwrap().unwrap()
}

fn assert_material(body: &Body, expected: f64, probes: &[(Vec3, bool)]) {
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let mesh = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    assert!((mesh.measure().volume - expected).abs() < expected * 1e-6, "{} vs {expected}", mesh.measure().volume);
    for (p, want) in probes {
        assert_eq!(mesh.contains(*p), *want, "material at {p:?}");
    }
}

fn check_nested(body: &Body) {
    let probes = [(Vec3::ZERO, false), (Vec3::X * 15.0, true), (Vec3::X * 30.0, false), (Vec3::X * 45.0, true)];
    assert_material(body, 544_000.0, &probes);
    let lumps = body.lumps().unwrap();
    assert_eq!(lumps.len(), 2);
    let mut volumes: Vec<_> = lumps.iter().map(|b| measure(b).unwrap().volume).collect();
    volumes.sort_by(f64::total_cmp);
    for (got, want) in volumes.iter().zip([56_000.0, 488_000.0]) {
        assert!((got - want).abs() < 1e-6, "{volumes:?}");
    }
    let meshes: Vec<_> = lumps.iter().map(|b| b.mesh(&crate::MeshTolerance::chord(0.01)).unwrap()).collect();
    for (p, want) in probes {
        assert_eq!(meshes.iter().filter(|m| m.contains(p)).count(), usize::from(want), "lump material at {p:?}");
    }
}

/// Robustness seed 15, shrunk: a sphere cut at a corner of a part with a sealed internal void far
/// from the sphere. The same cut on the part without the void works; with it, the boolean failed
/// ("no result", then "the exact fallback … takes planar faces only"). A cut from a box or a
/// cylinder on the voided part worked.
#[test]
fn sphere_cut_far_from_a_void_keeps_the_void() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 40.0)).unwrap();
    let cavity = box_solid(Vec3::new(25.0, 25.0, 25.0), Vec3::new(30.0, 30.0, 30.0)).unwrap();
    let hollow = boolean(&block, &cavity, BoolOp::Cut).unwrap().unwrap();
    assert_eq!(hollow.shell_count(), 2, "the cavity is a second shell");
    let ball = sphere(Vec3::new(0.0, 0.0, 40.0), 8.0).unwrap();
    let cut = boolean(&hollow, &ball, BoolOp::Cut).unwrap().unwrap();
    // The block, less the cavity, less the eighth of the ball inside the corner.
    let want = 64_000.0 - 125.0 - std::f64::consts::PI * 512.0 / 6.0;
    let got = measure(&cut).unwrap().volume;
    assert!((got - want).abs() < want * 1e-3, "volume {got}, want {want}");
    assert_eq!(cut.shell_count(), 2, "the cavity stays a sealed second shell");
    let mesh = cut.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    for (p, material) in [(Vec3::new(27.5, 27.5, 27.5), false), (Vec3::new(1.0, 1.0, 39.0), false), (Vec3::new(20.0, 20.0, 20.0), true)] {
        assert_eq!(mesh.contains(p), material, "material at {p:?}");
    }
}

#[test]
fn nested_cavities_stay_with_their_material_islands() {
    let body = nested_island();
    check_nested(&body);
    let before = step_export(&[&body], "nested cavities").unwrap();
    assert_eq!(body.shell_count(), 4);
    assert_eq!(step_export(&[&body], "nested cavities").unwrap(), before);
}

#[test]
fn nested_voids_survive_step_round_trip_and_further_cuts() {
    let body = nested_island();
    let text = step_export(&[&body], "nested cavities").unwrap();
    let imported = step_import(&text).unwrap();
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    let mut lumps = Vec::new();
    for imported in imported.bodies {
        lumps.extend(imported.body.lumps().unwrap());
    }
    assert_eq!(lumps.len(), 2);
    let mut volumes: Vec<_> = lumps.iter().map(|b| measure(b).unwrap().volume).collect();
    volumes.sort_by(f64::total_cmp);
    for (got, want) in volumes.iter().zip([56_000.0, 488_000.0]) {
        assert!((got - want).abs() < 1e-3, "{volumes:?}");
    }
    let opening = box_solid(Vec3::new(5.0, -2.0, -2.0), Vec3::new(25.0, 2.0, 2.0)).unwrap();
    let mut cut_volume = 0.0;
    for lump in &lumps {
        if let Some(cut) = boolean(lump, &opening, BoolOp::Cut).unwrap() {
            cut_volume += measure(&cut).unwrap().volume;
            assert!(!cut.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().contains(Vec3::X * 15.0));
        }
    }
    // Only x=10..20 is material along this 4×4 opening: 160 mm³ removed.
    assert!((cut_volume - 543_840.0).abs() < 1e-3, "{cut_volume}");
}

#[test]
fn curved_internal_void_and_disconnected_material_keep_analytic_volume() {
    let hollow = boolean(&cube(20.0), &sphere(Vec3::ZERO, 10.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let island = sphere(Vec3::ZERO, 4.0).unwrap();
    let joined = boolean(&island, &hollow, BoolOp::Union).unwrap().unwrap();
    let reverse = boolean(&hollow, &island, BoolOp::Union).unwrap().unwrap();
    assert!((measure(&joined).unwrap().volume - measure(&reverse).unwrap().volume).abs() < 1e-4);
    let body = boolean(&joined, &sphere(Vec3::ZERO, 2.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let lumps = body.lumps().unwrap();
    assert_eq!(lumps.len(), 2);
    let mut volumes: Vec<_> = lumps.iter().map(|b| measure(b).unwrap().volume).collect();
    volumes.sort_by(f64::total_cmp);
    let pi = std::f64::consts::PI;
    let want = [4.0 / 3.0 * pi * (64.0 - 8.0), 64_000.0 - 4.0 / 3.0 * pi * 1000.0];
    for (got, want) in volumes.iter().zip(want) {
        assert!((got - want).abs() < want * 0.002, "{got} vs {want}");
    }
    let meshes: Vec<_> = lumps.iter().map(|b| b.mesh(&crate::MeshTolerance::chord(0.01)).unwrap()).collect();
    for (p, want) in [(Vec3::ZERO, 0), (Vec3::X * 3.0, 1), (Vec3::X * 7.0, 0), (Vec3::X * 15.0, 1)] {
        assert_eq!(meshes.iter().filter(|m| m.contains(p)).count(), want);
    }
    let imported = step_import(&step_export(&[&body], "curved nested cavities").unwrap()).unwrap();
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    // The two pieces are written as two solids (each with its own void), so they come back as
    // two bodies.
    let imported: Vec<_> = imported.bodies.into_iter().map(|b| b.body).collect();
    assert_eq!(imported.len(), 2);
    let imported_meshes: Vec<_> = imported.iter().map(|b| b.mesh(&crate::MeshTolerance::chord(0.01)).unwrap()).collect();
    for (p, want) in [(Vec3::ZERO, 0), (Vec3::X * 3.0, 1), (Vec3::X * 7.0, 0), (Vec3::X * 15.0, 1)] {
        assert_eq!(imported_meshes.iter().filter(|m| m.contains(p)).count(), want);
    }
}

#[test]
fn translated_and_scaled_nested_voids_keep_material_membership() {
    let body = nested_island();
    for scale in [0.01, 0.25, 2.0] {
        let origin = Vec3::new(1234.0, -987.0, 765.0);
        let transformed = crate::transform_matrix(
            &body,
            [[scale, 0.0, 0.0, 0.0], [0.0, scale, 0.0, 0.0], [0.0, 0.0, scale, 0.0], [origin.x, origin.y, origin.z, 1.0]],
        )
        .unwrap();
        let lumps = transformed
            .lumps()
            .unwrap_or_else(|e| panic!("scale={scale}: {e}; bounds={:?}", transformed.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap().bounds()));
        assert_eq!(lumps.len(), 2);
        let meshes: Vec<_> = lumps.iter().map(|b| b.mesh(&crate::MeshTolerance::chord((scale * 0.01).max(1e-5))).unwrap()).collect();
        for (x, want) in [(0.0, 0), (15.0, 1), (30.0, 0), (45.0, 1)] {
            assert_eq!(meshes.iter().filter(|m| m.contains(origin + Vec3::X * (x * scale))).count(), want);
        }
    }
}

#[test]
fn spheres_apart_join_as_two_lumps() {
    let direction = Vec3::new(1.0, 2.0, 3.0).normalized().unwrap();
    let a = sphere(Vec3::ZERO, 10.0).unwrap();
    let far = sphere(direction * 21.0, 10.0).unwrap();
    let safe = crate::ops::join_pieces(vec![a, far]).unwrap().unwrap();
    assert_eq!(safe.lumps().unwrap().len(), 2);
}

fn certified_lump_witness() -> Body {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    // The current trimmed lower prism: a rectangular tool with a circular stop
    // removed. Its cap footprint differs materially from the original sketch.
    let region = Region2 {
        outer: Loop2::polygon(&[Vec2::new(20., 20.), Vec2::new(30., 20.), Vec2::new(30., 30.), Vec2::new(20., 30.)]),
        holes: vec![Loop2::circle(Vec2::new(25., 25.), 2.)],
    };
    let lower = crate::extrude(&Plane::XY, &[region], 0., 1.).unwrap().pop().unwrap();
    let named = box_solid(Vec3::new(40., 20., 5.), Vec3::new(42., 23., 7.)).unwrap().with_box_certificate(202).unwrap();
    let unknown = box_solid(Vec3::new(50., 20., 5.), Vec3::new(51., 21., 6.)).unwrap().with_face_sources(None);
    // Deliberately put the larger named box first, then the trimmed tool. An
    // index-based copy of the source table would attach certificates wrongly.
    let inputs = [&named, &unknown, &lower];
    let sources: Vec<Option<FaceSource>> =
        inputs.iter().flat_map(|b| b.face_sources().map_or_else(|| vec![None; b.face_count()], |s| s.to_vec())).collect();
    let records: Vec<&solidcore_record::brep::Brep> = inputs.iter().map(|b| b.record()).collect();
    let part = solidcore_record::brep::part::compound(&records).unwrap();
    let body = Body::from_record(part.brep).unwrap();
    let table = part.faces.iter().map(|f| sources.get(*f as usize).cloned().flatten()).collect();
    body.with_face_sources(Some(std::sync::Arc::new(table)))
}

#[test]
fn grouping_lumps_preserves_only_unchanged_face_certificates_and_trimmed_caps() {
    let body = certified_lump_witness();
    // A face is known by its surface and parameter box (no two faces here share both).
    let key = |b: &Body, i: usize| {
        let f = &b.record().faces[i];
        format!("{:?} {:?}", f.surface, f.domain)
    };
    let expected: std::collections::HashMap<_, _> =
        (0..body.face_count()).zip(body.face_sources().unwrap()).map(|(i, source)| (key(&body, i), (body.face_forward(i), source.clone()))).collect();
    let before = step_export(&[&body], "source").unwrap();
    let lumps = body.lumps().unwrap();
    assert_eq!(lumps.len(), 3);
    let mut total_faces = 0;
    let mut raw_caps = 0;
    let mut named_faces = 0;
    let mut unknown_faces = 0;
    for lump in &lumps {
        assert_eq!(lump.face_sources().unwrap().len(), lump.face_count());
        for (i, source) in lump.face_sources().unwrap().iter().enumerate() {
            let (orientation, original) = expected.get(&key(lump, i)).expect("grouping must retain the original faces");
            assert_eq!(*orientation, lump.face_forward(i));
            assert_eq!(source, original);
            match source {
                Some(FaceSource::ExtrudeCap { region, high, plane }) => {
                    assert_eq!(region.holes.len(), 1);
                    assert!((region.area() - (100. - 4. * std::f64::consts::PI)).abs() < 1e-10);
                    assert!((plane.origin.z - if *high { 1. } else { 0. }).abs() < 1e-10);
                    raw_caps += 1;
                }
                Some(FaceSource::Box { producer, .. }) => {
                    assert_eq!(*producer, Some(202));
                    named_faces += 1;
                }
                None => unknown_faces += 1,
                _ => {}
            }
            total_faces += 1;
        }
        let mesh = lump.mesh(&crate::MeshTolerance::chord(1e-5)).unwrap();
        if mesh.contains(Vec3::new(21., 21., 0.5)) {
            assert!(!mesh.contains(Vec3::new(25., 25., 0.5)), "trimmed stop hole must not refill");
            assert!((mesh.measure().volume - (100. - 4. * std::f64::consts::PI)).abs() < 0.002);
        }
    }
    assert_eq!(total_faces, body.face_count());
    assert_eq!(raw_caps, 2);
    assert_eq!(named_faces, 6);
    assert_eq!(unknown_faces, 6);
    assert_eq!(step_export(&[&body], "source").unwrap(), before);
}

#[test]
fn grouping_lumps_does_not_infer_absent_or_misaligned_sources() {
    let body = certified_lump_witness();
    let absent = body.clone().with_face_sources(None);
    assert!(absent.lumps().unwrap().iter().all(|b| b.face_sources().is_none()));
    let malformed = body.with_face_sources(Some(std::sync::Arc::new(vec![None])));
    assert!(malformed.lumps().unwrap_err().to_string().contains("face source table"));
}

/// A long thin cylinder (a through hole's tool) far from the origin, its seam turned: its
/// vertices span only its length, so the coarse orientation mesh can give it a negative volume.
/// It must still come out outward, or a Cut with it removes the wrong side (#559).
#[test]
fn a_long_thin_cylinder_comes_out_outward() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
    let plane = Plane::from_normal(Vec3::new(0., 24., 30.), Vec3::Z).unwrap();
    for (lo, seam) in [(-181.0, 0.613), (-100.0, 0.613), (-10.0, 0.613), (-181.0, 0.0)] {
        let disc = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 0.5, seam), holes: vec![] };
        let tool = crate::extrude(&plane, &[disc], lo, 0.9).unwrap().pop().unwrap();
        let volume = tool.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().volume;
        let want = std::f64::consts::PI * 0.25 * (0.9 - lo);
        assert!((volume - want).abs() < want * 0.02, "{lo} {seam}: {volume} vs {want}");
    }
}

/// Exact point classification: a box's inside, outside, faces, edges and corners; a cylinder's
/// curved wall within its tolerance (on it), 5 µm inside it (inside: the old mesh test, at a
/// chord of 2e-3 of the size, missed this band) and just beyond; a cavity is outside.
#[test]
fn points_classify_exactly_against_the_body() {
    use crate::{PointClass::*, cylinder};
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    for (p, want) in [
        (Vec3::new(5.0, 10.0, 15.0), Inside),
        (Vec3::new(5.0, 10.0, 31.0), Outside),
        (Vec3::new(5.0, 10.0, 30.0 + 1e-4), Outside),
        (Vec3::new(5.0, 10.0, 30.0 - 1e-4), Inside),
        (Vec3::new(5.0, 10.0, 30.0), OnBoundary),
        (Vec3::new(10.0, 10.0, 30.0), OnBoundary),
        (Vec3::new(10.0, 20.0, 30.0), OnBoundary),
        (Vec3::ZERO, OnBoundary),
    ] {
        assert_eq!(b.classify_point(p).unwrap(), want, "{p:?}");
    }
    assert!(b.classify_point(Vec3::new(f64::NAN, 0.0, 0.0)).is_err());

    let c = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let tol = c.record().tolerance;
    let at = |r: f64| Vec3::new(r * std::f64::consts::FRAC_1_SQRT_2, r * std::f64::consts::FRAC_1_SQRT_2, 5.0);
    assert_eq!(c.classify_point(at(5.0 + 0.5 * tol)).unwrap(), OnBoundary);
    assert_eq!(c.classify_point(at(5.0 - 0.5 * tol)).unwrap(), OnBoundary);
    assert_eq!(c.classify_point(at(5.0 - 5e-3)).unwrap(), Inside);
    assert_eq!(c.classify_point(at(5.0 + 1e-4)).unwrap(), Outside);
    assert_eq!(c.classify_point(Vec3::new(0.0, 0.0, 10.0)).unwrap(), OnBoundary);

    let hollow = boolean(&cube(50.0), &cube(40.0), BoolOp::Cut).unwrap().unwrap();
    assert_eq!(hollow.classify_point(Vec3::ZERO).unwrap(), Outside, "the cavity");
    assert_eq!(hollow.classify_point(Vec3::X * 45.0).unwrap(), Inside);
    assert_eq!(hollow.classify_point(Vec3::X * 40.0).unwrap(), OnBoundary, "the cavity's wall");
}

/// Rays and points asked of one body in turn ([`Body::queries`]) answer, to the bit, as each does
/// alone of a body built afresh: a box, a cylinder and a plate with two holes through it, with a
/// refused question between, and a mesh body, which has no exact faces for a ray.
#[test]
fn queries_of_one_body_answer_as_its_single_calls_to_the_bit() {
    use crate::cylinder;
    let hits = |h: Result<Vec<solidcraft_kernel_api::FaceHit>>| {
        h.map(|h| h.iter().map(|h| (h.face, h.point.map(f64::to_bits), h.distance.to_bits())).collect::<Vec<_>>())
    };
    let boxed = || box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
    let round = || cylinder(Vec3::new(10.0, 10.0, 0.0), Vec3::Z, 4.0, 10.0).unwrap();
    let holed = || {
        [10.0, 30.0].iter().fold(boxed(), |plate, x| {
            let drill = cylinder(Vec3::new(*x, 10.0, -1.0), Vec3::Z, 4.0, 12.0).unwrap();
            boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap()
        })
    };
    let tetrahedron = || {
        let p = [Vec3::ZERO, Vec3::X * 10.0, Vec3::Y * 10.0, Vec3::Z * 10.0];
        crate::mesh_body(&p, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap()
    };
    let rays = [
        ([-5.0, 10.0, 5.0], [1.0, 0.0, 0.0]),
        ([10.0, 10.0, 20.0], [0.0, 0.0, -1.0]),
        ([20.0, 10.0, 20.0], [0.0, 0.0, -1.0]),
        ([10.0, 10.0, 5.0], [0.0, 0.0, 0.0]),
        ([10.0, 10.0, 5.0], [0.0, 3.0, 0.0]),
        ([90.0, 90.0, 20.0], [0.0, 0.0, -1.0]),
    ];
    let points = [
        Vec3::new(20.0, 10.0, 5.0),
        Vec3::new(10.0, 10.0, 5.0),
        Vec3::new(14.0, 10.0, 5.0),
        Vec3::new(f64::NAN, 0.0, 0.0),
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(20.0, 10.0, 10.0),
    ];
    let builds: [(&str, &dyn Fn() -> Body); 4] = [("box", &boxed), ("cylinder", &round), ("holed plate", &holed), ("mesh", &tetrahedron)];
    for (name, build) in builds {
        let body = build();
        let mut queries = body.queries();
        for pass in 0..2 {
            for ((o, d), p) in rays.into_iter().zip(points) {
                let alone = build();
                assert_eq!(hits(queries.face_hits_by_ray(o, d)), hits(alone.face_hits_by_ray(o, d)), "{name}, pass {pass}: ray {o:?} {d:?}");
                assert_eq!(queries.classify_point(p), alone.classify_point(p), "{name}, pass {pass}: {p:?}");
            }
        }
    }
    // The plate along x at mid height: in at 0, the two holes' walls, out at 40.
    let plate = holed();
    let distances: Vec<f64> = plate.queries().face_hits_by_ray(rays[0].0, rays[0].1).unwrap().iter().map(|h| h.distance).collect();
    for (got, want) in distances.iter().zip([5.0, 11.0, 19.0, 31.0, 39.0, 45.0]) {
        assert!((got - want).abs() < 1e-6, "{distances:?}");
    }
    assert_eq!(distances.len(), 6, "{distances:?}");
}

/// A point just inside a cylinder's wall is inside it wherever the cylinder's seam lies (#16748). A
/// ray from it along +x crosses the wall at a grazing angle near the cylinder's silhouette; where
/// the seam put the patch boundaries so that one patch held both of the line's roots, the ray
/// missed the wall it leaves by and the point read as outside (a 0.1 round of a primitive
/// cylinder's rim was refused as too large). Points 0.03 mm inside a radius 10 wall, every half
/// degree round it, for the seams a primitive (0.6131 rad) and others have.
#[test]
fn points_just_inside_a_cylinder_wall_are_inside_at_any_seam() {
    use crate::{PointClass::Inside, build::extrude};
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    for seam in [0.0_f64, 10.0, 20.0, 35.13, 45.0, 60.0, 90.0, 130.0] {
        let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 10.0, seam.to_radians()), holes: vec![] };
        let body = extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap();
        let points: Vec<Vec3> = (0..720)
            .map(|i| {
                let a = (f64::from(i) * 0.5).to_radians();
                Vec3::new(9.97 * a.det_cos(), 9.97 * a.det_sin(), 10.0)
            })
            .collect();
        let outside: Vec<f64> =
            body.classify_points(&points).unwrap().into_iter().enumerate().filter(|(_, c)| *c != Inside).map(|(i, _)| i as f64 * 0.5).collect();
        assert!(outside.is_empty(), "seam {seam} deg: points at these angles read as not inside: {outside:?}");
    }
}

/// A mesh body's triangles are its shape: on them within the record's tolerance, else inside or
/// outside by the rays' crossings.
#[test]
fn points_classify_against_a_mesh_body() {
    use crate::PointClass::*;
    let p = [Vec3::ZERO, Vec3::X * 10.0, Vec3::Y * 10.0, Vec3::Z * 10.0];
    let m = crate::mesh_body(&p, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
    assert_eq!(m.classify_point(Vec3::new(1.0, 1.0, 1.0)).unwrap(), Inside);
    assert_eq!(m.classify_point(Vec3::new(5.0, 5.0, 5.0)).unwrap(), Outside);
    assert_eq!(m.classify_point(Vec3::new(1.0, 1.0, 0.0)).unwrap(), OnBoundary);
    assert_eq!(m.classify_point(Vec3::X * 10.0).unwrap(), OnBoundary);
    let points = [Vec3::new(1.0, 1.0, 1.0), Vec3::new(5.0, 5.0, 5.0), Vec3::new(1.0, 1.0, 0.0), Vec3::X * 10.0];
    assert_eq!(m.classify_points(&points).unwrap(), [Inside, Outside, OnBoundary, OnBoundary]);
}

#[test]
fn point_lies_on_face_answers_through_solidcore() {
    // The query itself is tested in solidcore-ops (`tests/measure.rs`); this is the wrapper.
    let body = cube(10.0);
    let found = (0..body.record().faces.len()).filter_map(|f| body.point_lies_on_face(f, Vec3::new(10.0, 3.0, -4.0), 1e-6).ok().flatten()).count();
    assert_eq!(found, 1);
    assert_eq!(body.point_lies_on_face(99, Vec3::ZERO, 1e-6).unwrap(), None);
}

/// A cube's six faces asked in one go: each answer is a point of its own face with the direction
/// out of the cube there, in the order asked.
#[test]
fn points_inside_faces_come_with_their_normals() {
    let body = cube(10.0);
    let faces: Vec<usize> = (0..6).rev().collect();
    let found = body.points_inside_faces(&faces).unwrap();
    assert_eq!(found.len(), 6);
    for (&face, found) in faces.iter().zip(&found) {
        let (p, n) = found.expect("a point and a normal");
        assert!((p.dot(n) - 10.0).abs() < 1e-9, "face {face}: {p:?} {n:?}");
        assert!(p.dist(body.point_inside_face(face).unwrap()) < 1e-9, "face {face}");
        assert!(n.dist(body.face_normal_at(face, p).unwrap().unwrap()) < 1e-12, "face {face}");
    }
    assert!(body.points_inside_faces(&[99]).is_err());
}

/// A body that lost and gained faces numbers them with gaps, and its copy does not: each face still
/// gets its own point and normal, as when it is asked for alone. A stop reaches the work.
#[test]
fn points_inside_faces_are_each_faces_own_and_stop() {
    let corner = box_solid(Vec3::new(2.0, 3.0, 4.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let body = boolean(&nested_island(), &corner, BoolOp::Cut).unwrap().unwrap();
    let faces: Vec<usize> = (0..body.record().faces.len()).collect();
    let found = body.points_inside_faces(&faces).unwrap();
    for (&face, found) in faces.iter().zip(&found) {
        let (p, n) = found.expect("a point and a normal");
        assert!(p.dist(body.point_inside_face(face).unwrap()) < 1e-9, "face {face}: {p:?}");
        assert!(n.dist(body.face_normal_at(face, p).unwrap().unwrap()) < 1e-12, "face {face}: {n:?}");
    }
    let (answer, stopped) = solidcraft_smlib::stop::within_polls(1, || body.points_inside_faces(&faces));
    assert!(stopped && matches!(answer, Err(crate::KernelError::Stopped(_))), "{answer:?}");
}

#[test]
fn face_normal_at_answers_through_solidcore() {
    // The query itself is tested in solidcore-ops (`measure.rs`); this is the wrapper. On the
    // cube's x = +10 face the normal points out of the material, along +X.
    let body = cube(10.0);
    let on = Vec3::new(10.0, 3.0, -4.0);
    let normals: Vec<Vec3> = (0..body.record().faces.len()).filter_map(|f| body.face_normal_at(f, on).unwrap()).collect();
    assert_eq!(normals.len(), 1, "{normals:?}");
    assert!(normals[0].dist(Vec3::X) < 1e-12, "{normals:?}");
    // Off every face, an index past the faces and a point that is not a number: no normal.
    assert!((0..body.record().faces.len()).all(|f| body.face_normal_at(f, Vec3::new(11.0, 3.0, -4.0)).unwrap().is_none()));
    assert_eq!(body.face_normal_at(99, on).unwrap(), None);
    assert_eq!(body.face_normal_at(0, Vec3::new(f64::NAN, 0.0, 0.0)).unwrap(), None);
}

#[test]
fn face_normals_at_matches_single_queries_including_invalid_entries() {
    let body = cube(10.0);
    let on = Vec3::new(10.0, 3.0, -4.0);
    let off = Vec3::new(11.0, 3.0, -4.0);
    assert_eq!(body.face_normals_at(&[]).unwrap(), Vec::<Option<Vec3>>::new());
    let mut queries: Vec<(usize, Vec3)> = (0..body.record().faces.len()).map(|f| (f, on)).collect();
    queries.push((0, off));
    queries.push((99, on));
    queries.push((0, Vec3::new(f64::NAN, 0.0, 0.0)));
    queries.push((0, Vec3::new(f64::INFINITY, 0.0, 0.0)));
    let batched = body.face_normals_at(&queries).unwrap();
    assert_eq!(batched.len(), queries.len());
    for ((face, pt), got) in queries.iter().zip(&batched) {
        let single = body.face_normal_at(*face, *pt).unwrap();
        match (got, single) {
            (Some(a), Some(b)) => assert!(a.dist(b) < 1e-12, "face {face}: {a:?} vs {b:?}"),
            (None, None) => {}
            other => panic!("face {face} at {pt:?}: {other:?}"),
        }
    }
    assert_eq!(batched.iter().flatten().count(), 1, "{batched:?}");

    // Cancellation propagates as Stopped consistently whether or not the ops form is cached.
    let stop = crate::Stop::new();
    stop.stop();
    let uncached = cube(10.0);
    let (stopped_uncached, stopped_cached) = stop.within(|| {
        let token = solidcraft_smlib::stop::token().unwrap();
        solidcore_ops::cancel::within(&token, || (uncached.face_normals_at(&[(0, on)]), body.face_normals_at(&[(0, on)])))
    });
    assert!(matches!(stopped_uncached, Err(crate::KernelError::Stopped(_))), "{stopped_uncached:?}");
    assert!(matches!(stopped_cached, Err(crate::KernelError::Stopped(_))), "{stopped_cached:?}");
}

#[test]
fn face_forward_cached_matches_shell_orientations() {
    let raw = cube(20.0);
    let pocket = box_solid(Vec3::new(5.0, 5.0, -5.0), Vec3::new(15.0, 15.0, 25.0)).unwrap();
    let holed = boolean(&raw, &pocket, BoolOp::Cut).unwrap().unwrap();
    let cloned = holed.clone();
    let mirrored =
        crate::transform_matrix(&holed, [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
    for body in [&holed, &cloned, &mirrored] {
        let count = body.record().faces.len();
        for index in 0..count {
            let expected = body
                .record()
                .shells
                .iter()
                .filter_map(|s| match s {
                    solidcore_record::brep::Shell::Faces { faces, .. } => Some(faces),
                    _ => None,
                })
                .flatten()
                .find(|f| f.face as usize == index)
                .is_none_or(|f| f.forward);
            assert_eq!(body.face_forward(index), expected, "face {index}");
        }
        assert!(body.face_forward(count + 10));
    }
}

/// Principal curvatures signed by the outward normal, positive round the material: a cylinder
/// of radius 5 reads [1/5, 0] on its side and 0 on its caps; a bore of radius 5 cut through a
/// cube reads [0, -1/5]; a torus R20 r5 about z reads [1/5, 1/25] on its outer side, a saddle
/// [1/5, -1/15] on its inner side. Off every face: none.
#[test]
fn face_principal_curvatures_are_signed_by_the_outward_normal() {
    let near = |got: Option<[f64; 2]>, want: [f64; 2]| got.is_some_and(|[a, b]| (a - want[0]).abs() < 1e-12 && (b - want[1]).abs() < 1e-12);
    let at = |body: &Body, p: Vec3| -> Vec<[f64; 2]> {
        (0..body.record().faces.len()).filter_map(|f| body.face_principal_curvatures_at(f, p).unwrap()).collect()
    };
    let rod = crate::cylinder(Vec3::new(0.0, 0.0, -20.0), Vec3::Z, 5.0, 40.0).unwrap();
    let side = at(&rod, Vec3::new(5.0, 0.0, 0.0));
    assert!(side.len() == 1 && near(side.first().copied(), [0.2, 0.0]), "{side:?}");
    let cap = at(&rod, Vec3::new(1.0, 1.0, 20.0));
    assert!(cap.len() == 1 && near(cap.first().copied(), [0.0, 0.0]), "{cap:?}");
    let bored = boolean(&cube(10.0), &rod, BoolOp::Cut).unwrap().unwrap();
    let bore = at(&bored, Vec3::new(0.0, 5.0, 0.0));
    assert!(bore.len() == 1 && near(bore.first().copied(), [0.0, -0.2]), "{bore:?}");
    let ring = crate::torus(Vec3::ZERO, 20.0, 5.0).unwrap();
    let outer = at(&ring, Vec3::new(25.0, 0.0, 0.0));
    assert!(outer.len() == 1 && near(outer.first().copied(), [0.2, 1.0 / 25.0]), "{outer:?}");
    let inner = at(&ring, Vec3::new(-15.0, 0.0, 0.0));
    assert!(inner.len() == 1 && near(inner.first().copied(), [0.2, -1.0 / 15.0]), "{inner:?}");
    assert!(at(&ring, Vec3::new(26.0, 0.0, 0.0)).is_empty());
}

/// A ball of radius 5 less everything above z = 3: its sphere faces end at the circle of radius 4
/// there. The contour seen along (0.8, -0.6, 0), the circle of radius 5 in the plane of x = (0.6, 0.8,
/// 0) and z, meets that rim where 5 sin t = 3: at asin 0.6 and pi less it, away from the rim's
/// vertex. A whole ball's faces have no rim, and a mesh body has no exact form.
#[test]
fn outline_cuts_answer_through_solidcore() {
    // The query itself is tested in solidcore-ops (`tests/measure.rs`); this is the wrapper.
    use std::f64::consts::{PI, TAU};
    let above = box_solid(Vec3::new(-10.0, -10.0, 3.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let cut = boolean(&sphere(Vec3::ZERO, 5.0).unwrap(), &above, BoolOp::Cut).unwrap().unwrap();
    let on_sphere = |b: &Body| -> Vec<usize> {
        (0..b.record().faces.len()).filter(|f| matches!(crate::face_surface(b, *f), Some(crate::FaceSurface::Sphere { .. }))).collect()
    };
    let (x, y) = (Vec3::new(0.6, 0.8, 0.0), Vec3::Z);
    let contour = Curve::Circle { frame: brep::Frame { origin: Vec3::ZERO.into(), x_axis: x.into(), y_axis: y.into() }, radius: 5.0 };
    let normal = x.cross(y);
    let mut cuts = cut.outline_cuts(&on_sphere(&cut), &contour, [0.0, TAU], Vec3::ZERO, normal).unwrap();
    cuts.sort_by(f64::total_cmp);
    let low = 0.6f64.det_asin();
    assert!(cuts.len() == 2 && (cuts[0] - low).abs() < 1e-9 && (cuts[1] - (PI - low)).abs() < 1e-9, "{cuts:?}");
    let ball = sphere(Vec3::ZERO, 5.0).unwrap();
    assert_eq!(ball.outline_cuts(&on_sphere(&ball), &contour, [0.0, TAU], Vec3::ZERO, normal).unwrap(), Vec::<f64>::new());
    let p = [Vec3::ZERO, Vec3::X * 10.0, Vec3::Y * 10.0, Vec3::Z * 10.0];
    let mesh = crate::mesh_body(&p, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
    assert!(mesh.outline_cuts(&[0], &contour, [0.0, TAU], Vec3::ZERO, normal).is_err());
}

/// solidcore-ops' calls on a body run with the kernel's fix set: by the time a body has its
/// solidcore-ops form, the session has been told the fixes the modelling runs with.
#[test]
fn a_bodys_solidcore_ops_form_runs_with_the_kernels_fixes() {
    let body = crate::build::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
    assert!(body.ops_body().is_some());
    assert_eq!(solidcore_ops::session::fixes(), crate::smlib_trace::fixes());
}

/// When `solidcore-ops` refuses to import a B-rep body's record, exact queries surface that
/// refusal reason instead of claiming the exact body is not an exact body (which is reserved
/// for mesh bodies).
#[test]
fn ops_refusal_on_exact_body_surfaces_reason_not_mesh_error() {
    let p = [Vec3::ZERO, Vec3::X * 10.0, Vec3::Y * 10.0, Vec3::Z * 10.0];
    let mesh = crate::mesh_body(&p, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
    let mesh_err = mesh.classify_points_with_normals(&[Vec3::ZERO], None).unwrap_err();
    assert!(matches!(&mesh_err, KernelError::Invalid(msg) if msg == "point classification needs an exact body"), "{mesh_err:?}");

    let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    body.ops.refuse(OpsRefusal { why: "surface derive failed".into(), internal: false });
    let err = body.classify_points_with_normals(&[Vec3::new(5.0, 5.0, 5.0)], None).unwrap_err();
    assert!(matches!(&err, KernelError::Failed(msg) if msg.contains("surface derive failed") && !msg.contains("needs an exact body")), "{err:?}");
    let ray_err = body.fire_ray(Vec3::new(-5.0, 5.0, 5.0), Vec3::X).unwrap_err();
    assert!(matches!(&ray_err, KernelError::Failed(msg) if msg.contains("surface derive failed")), "{ray_err:?}");
}

/// A 100 x 100 x 1 mm plate on z = 0, and a point on its top (z = 1), 1 mm from the front wall
/// (y = 0): the point is 0 mm from the top and 1 mm from the wall, but the wall's display
/// triangles have corners and middles nearer to it than any of the top's.
fn plate_and_a_point_on_its_top() -> (Body, Vec3) {
    (box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 1.0)).unwrap(), Vec3::new(50.0, 1.0, 1.0))
}

/// A face pick takes the face the point lies on, by exact distance; on a body whose record
/// solidcore-ops refuses, it says why and gives no other face.
#[test]
fn a_face_pick_on_a_refused_record_says_why() {
    let (plate, at) = plate_and_a_point_on_its_top();
    let face = crate::surfaces::nearest_face(&plate, at).unwrap();
    assert!(plate.point_lies_on_face(face, at, 1e-9).unwrap().is_some());

    let (refused, _) = plate_and_a_point_on_its_top();
    refused.ops.refuse(OpsRefusal { why: "surface derive failed".into(), internal: false });
    let why = crate::surfaces::nearest_face(&refused, at).unwrap_err();
    assert!(matches!(&why, KernelError::Failed(m) if m.contains("surface derive failed")), "{why:?}");
}

/// The plate with the back edge of its bottom 1.04 mm loose: over the kernel's 1 mm limit, so it
/// measures no face of the body. (The record is made here: a stored or imported body comes back
/// with 1 mm at most, `native::within_tolerance_limit`.) Unstitch at the point on the top says so
/// and takes no face off, not the front wall. Without a pick it takes all six faces apart, and a
/// pick on one of those pieces is its only face, whether the kernel takes the piece or not.
#[test]
fn unstitch_at_a_point_on_a_body_with_a_loose_edge_says_why() {
    let (plate, at) = plate_and_a_point_on_its_top();
    let mut record = plate.record().clone();
    let loose = record
        .edges
        .iter()
        .position(|e| {
            e.vertices.into_iter().all(|v| {
                let [_, y, z] = record.vertices[v as usize].point;
                y == 100.0 && z == 0.0
            })
        })
        .unwrap();
    record.edges[loose].tolerance = 1.04;
    for v in record.edges[loose].vertices {
        record.vertices[v as usize].tolerance = 1.04;
    }
    let body = Body::from_record(record).unwrap();
    let why = crate::unstitch(&body, &[at]).map(|(pieces, _)| pieces[0].exact_bounds()).unwrap_err();
    assert!(matches!(&why, KernelError::Failed(m) if m.contains("tolerance")), "{why:?}");
    let (pieces, rest) = crate::unstitch(&body, &[]).unwrap();
    assert!(pieces.len() == 6 && pieces.iter().all(|p| (p.face_count(), p.edge_count()) == (1, 4)) && rest.is_none());
    assert!(pieces.iter().any(|p| p.ops_body().is_none()), "a piece with the loose edge is refused too");
    for piece in &pieces {
        assert_eq!(crate::surfaces::nearest_face(piece, at).unwrap(), 0);
    }
}

/// A point that is not finite is on no face, and the error is about the point.
#[test]
fn a_face_pick_at_a_point_that_is_not_finite_is_refused() {
    let (plate, _) = plate_and_a_point_on_its_top();
    let why = crate::surfaces::nearest_face(&plate, Vec3::new(50.0, f64::NAN, 1.0)).unwrap_err();
    assert!(matches!(&why, KernelError::Invalid(m) if m.contains("not finite")), "{why:?}");
}

/// Two rays through one kept session hit, to the bit, what each hits of a body built afresh.
#[test]
fn two_rays_through_one_kept_session_hit_as_two_fresh_ones() {
    let build = || crate::cylinder(Vec3::new(10.0, 10.0, 0.0), Vec3::Z, 4.0, 10.0).unwrap();
    let bits =
        |h: Vec<solidcraft_kernel_api::FaceHit>| h.iter().map(|h| (h.face, h.point.map(f64::to_bits), h.distance.to_bits())).collect::<Vec<_>>();
    let body = build();
    let mut queries = body.queries();
    for (o, d) in [([-5.0, 10.0, 5.0], [1.0, 0.0, 0.0]), ([11.0, 11.0, 20.0], [0.0, 0.0, -1.0])] {
        let kept = bits(queries.face_hits_by_ray(o, d).unwrap());
        assert_eq!(kept.len(), 2, "ray {o:?} {d:?}");
        assert_eq!(kept, bits(build().face_hits_by_ray(o, d).unwrap()), "ray {o:?} {d:?}");
    }
}

/// A stopped job's ray stops, in a kept session and alone, and the session answers again after.
#[test]
fn a_stopped_job_stops_a_ray() {
    let body = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
    let mut queries = body.queries();
    let (o, d) = ([10.0, 10.0, 20.0], [0.0, 0.0, -1.0]);
    // (asked once first, so the stop meets the ray and not the making of the body's exact form)
    assert_eq!(queries.face_hits_by_ray(o, d).unwrap().len(), 2);
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    let kept = stop.within(|| queries.face_hits_by_ray(o, d));
    assert!(matches!(kept, Err(KernelError::Stopped(_))), "{kept:?}");
    let alone = stop.within(|| body.face_hits_by_ray(o, d));
    assert!(matches!(alone, Err(KernelError::Stopped(_))), "{alone:?}");
    assert_eq!(queries.face_hits_by_ray(o, d).unwrap().len(), 2);
}

/// A stop reaches the search for a point inside one face too, which calls solidcore-ops directly.
#[test]
fn a_stopped_job_stops_a_point_inside_a_face() {
    let body = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
    // (asked once first, as for the ray above)
    let inside = body.point_inside_face(0).unwrap();
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    let kept = stop.within(|| body.point_inside_face(0));
    assert!(matches!(kept, Err(KernelError::Stopped(_))), "{kept:?}");
    assert_eq!(body.point_inside_face(0).unwrap(), inside);
}

/// A plate 20 thick with a 10 mm hole drilled 12 deep from the top at its middle: the 118 degree
/// point ends 5 / tan(59 degrees) below z = 8.
fn drilled_plate() -> (Body, f64) {
    let point = 5.0 / 59f64.to_radians().det_tan();
    let drill = crate::revolve_about_axis(Vec3::new(20.0, 20.0, 20.0), Vec3::Z, &[[0.0, 0.0], [5.0, 0.0], [5.0, 12.0], [0.0, 12.0 + point]]);
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
    (boolean(&plate, &drill[0], BoolOp::Cut).unwrap().unwrap(), 8.0 - point)
}

/// The tip of a drilled hole lies on the boundary and has no single normal: where it lies is told
/// all the same, in any order and alone, and only the normal is refused.
#[test]
fn a_drill_tip_is_located_without_a_normal() {
    use solidcraft_kernel_api::points::PointLocation::{Inside, On, Outside};
    let (body, tip) = drilled_plate();
    let at = [tip - 1e-3, tip, tip + 1e-3].map(|z| Vec3::new(20.0, 20.0, z));
    assert_eq!(body.locate_points(&at).unwrap(), [Inside, On, Outside]);
    let back: Vec<Vec3> = at.iter().rev().copied().collect();
    assert_eq!(body.locate_points(&back).unwrap(), [Outside, On, Inside]);
    for (p, place) in at.into_iter().zip([Inside, On, Outside]) {
        assert_eq!(body.locate_points(&[p]).unwrap(), [place]);
    }
    assert_eq!(body.locate_points(&[]).unwrap(), []);
    let refused = body.classify_points_with_normals(&at[1..2], None);
    assert!(matches!(&refused, Err(crate::KernelError::Invalid(why)) if why.contains("no single outward normal")), "{refused:?}");
    assert!(matches!(body.locate_points(&[Vec3::new(f64::NAN, 0.0, 0.0)]), Err(crate::KernelError::Invalid(_))));
}

/// Stopped work is a stop, not a class and not a failure of its own, with normals and without; a
/// region the kernel is unsure of is named as that.
#[test]
fn locating_points_passes_on_a_stop_and_an_unsure_region() {
    use solidcraft_kernel_api::points::PointLocation;
    let (body, tip) = drilled_plate();
    let at = [Vec3::new(20.0, 20.0, tip - 1e-3), Vec3::new(20.0, 20.0, 12.0)];
    let (answer, stopped) = solidcraft_smlib::stop::within_polls(1, || body.locate_points(&at));
    assert!(stopped && matches!(answer, Err(crate::KernelError::Stopped(_))), "{answer:?}");
    let (answer, stopped) = solidcraft_smlib::stop::within_polls(1, || body.classify_points_with_normals(&at, None));
    assert!(stopped && matches!(answer, Err(crate::KernelError::Stopped(_))), "{answer:?}");
    assert_eq!(crate::body::point_location(solidcore_ops::PointLocation::Unsure { region: 3 }), PointLocation::Undecided);
}
