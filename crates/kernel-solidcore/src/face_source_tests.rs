use crate::{FaceSource, extrude, transform_matrix};
use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

fn assert_exact_planes(body: &crate::Body) {
    let mesh = body.mesh(&crate::MeshTolerance::chord(0.001)).unwrap();
    for (index, _) in body.face_sources().unwrap().iter().enumerate() {
        let Some(plane) = body.face_plane(index) else { continue };
        let mut count = 0;
        for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
            if *face as usize != index {
                continue;
            }
            for point in mesh.tri(triangle).unwrap() {
                assert!((point - plane.origin).dot(plane.normal()).abs() < 1e-7);
                count += 1;
            }
        }
        assert!(count > 0);
        let normal = body.faces(0.001).unwrap()[index].plane_normal.unwrap();
        assert!(normal.dot(plane.normal()) > 0.999999);
    }
}

#[test]
fn box_certificates_are_six_construction_roles_with_dimension_stable_axes() {
    for (a, b) in [
        (Vec3::new(2., 3., 4.), Vec3::new(12., 23., 34.)),
        (Vec3::new(12., 23., 34.), Vec3::new(2., 3., 4.)),
        (Vec3::new(2., -8., 4.), Vec3::new(22., 43., 54.)),
        // A side far shorter than the body (a 0.3 mm label of a metre): its walls' edges lie
        // closer together than the sweep's body-sized nearness, and each keeps its own role.
        (Vec3::new(500., -0.3, 1400.), Vec3::new(1500., 0., 1800.)),
        // Far thinner than the body's flatness tolerance (0.1 µm in 14 mm): each cap is in its
        // own plane only.
        (Vec3::ZERO, Vec3::new(10., 10., 1e-4)),
        // As thin in x or y: the edges of the thin walls and their neighbours lie closer together
        // than that tolerance, and each wall is still swept from its own side alone.
        (Vec3::ZERO, Vec3::new(1e-4, 10., 10.)),
        (Vec3::ZERO, Vec3::new(2e-4, 10., 10.)),
        (Vec3::ZERO, Vec3::new(10., 2e-5, 10.)),
        (Vec3::new(1000., -2000., 30.), Vec3::new(1000.0001, -1990., 40.)),
    ] {
        let body = crate::box_solid(a, b).unwrap().with_box_certificate(42).unwrap();
        let mut roles = std::collections::HashSet::new();
        for (index, source) in body.face_sources().unwrap().iter().enumerate() {
            let Some(FaceSource::Box { producer, axis, high, plane }) = source else { panic!("uncertified box face") };
            assert_eq!(*producer, Some(42));
            assert!(roles.insert((*axis, *high)));
            let unit = [Vec3::X, Vec3::Y, Vec3::Z][*axis as usize];
            let bound = if *high { a.max(b) } else { a.min(b) };
            assert_eq!(plane.origin, unit * bound.dot(unit));
            assert!(plane.normal().dist(unit * if *high { 1. } else { -1. }) < 1e-12);
            assert_eq!(body.face_plane(index), Some(*plane));
        }
        assert_eq!(roles.len(), 6);
        assert_exact_planes(&body);
    }
}

#[test]
fn cap_roles_follow_exact_offset_planes_and_canonical_profile_memberships() {
    let outer = Loop2::polygon(&[Vec2::new(-10., -10.), Vec2::new(10., -10.), Vec2::new(10., 10.), Vec2::new(-10., 10.)]);
    let h1 = Loop2::circle(Vec2::new(-4., 0.), 1.);
    let h2 = Loop2::circle(Vec2::new(4., 0.), 2.);
    let plane = Plane::new(Vec3::new(30., 40., 50.), Vec3::Y, Vec3::Z).unwrap();
    for (start, end) in [(-9., -2.), (7., -3.), (2., 11.)] {
        for holes in [vec![h1.clone(), h2.clone()], vec![h2.clone().reversed(), h1.clone().reversed()]] {
            let region = Region2 { outer: outer.clone().reversed(), holes };
            let raw = extrude(&plane, std::slice::from_ref(&region), start, end).unwrap().remove(0);
            let signatures: Vec<_> = raw
                .face_sources()
                .unwrap()
                .iter()
                .map(|source| match source {
                    Some(FaceSource::ExtrudeCap { .. }) => {
                        Some((vec!["l4".into(), "l1".into(), "l3".into(), "l2".into()], vec![vec!["c2".into()], vec!["c1".into()]]))
                    }
                    _ => None,
                })
                .collect();
            let body = raw.with_extrude_cap_certificates(42, 11, &signatures).unwrap();
            let mut caps = std::collections::HashSet::new();
            for source in body.face_sources().unwrap().iter().flatten() {
                if let FaceSource::CertifiedExtrudeCap { producer, sketch, high, outer, holes, plane: cap } = source {
                    assert_eq!((*producer, *sketch), (42, 11));
                    assert!(caps.insert(*high));
                    assert_eq!(outer, &["l1", "l2", "l3", "l4"]);
                    assert_eq!(holes, &[vec!["c1"], vec!["c2"]]);
                    assert!(cap.origin.dist(plane.origin + plane.normal() * if *high { start.max(end) } else { start.min(end) }) < 1e-10);
                    assert!(cap.normal().dot(plane.normal()) * if *high { 1. } else { -1. } > 0.999999);
                }
            }
            assert_eq!(caps.len(), 2);
            assert_exact_planes(&body);
            let expected = (400. - 5. * std::f64::consts::PI) * (end - start).abs();
            assert!((body.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap().measure().volume - expected).abs() < 0.03);
        }
    }
}

#[test]
fn construction_planes_follow_reflected_and_sheared_affine_images() {
    let body = crate::box_solid(Vec3::new(2., 3., 4.), Vec3::new(12., 23., 34.)).unwrap().with_box_certificate(42).unwrap();
    for m in [
        [[0., 2., 0., 0.], [-1., 0., 0., 0.], [0., 0., 3., 0.], [25., 30., 40., 1.]],
        [[-1., 0., 0., 0.], [0.4, 2., 0., 0.], [0., 0.3, 1., 0.], [8., 9., 10., 1.]],
    ] {
        let placed = transform_matrix(&body, m).unwrap();
        // SMLib numbers the placed faces afresh: each is matched with the face its history names.
        let history = placed.history().unwrap();
        let originals = body.face_sources().unwrap();
        for (f, transformed) in placed.face_sources().unwrap().iter().enumerate() {
            let [crate::history::FaceOrigin::Face { operand: 0, face }] = history.faces[f].origins.as_slice() else {
                panic!("face {f} has no one origin")
            };
            let original = &originals[*face];
            let (
                Some(FaceSource::Box { producer: a, axis: aa, high: ah, plane: ap }),
                Some(FaceSource::Box { producer: b, axis: ba, high: bh, plane: bp }),
            ) = (original, transformed)
            else {
                panic!("box identity changed")
            };
            assert_eq!((a, aa, ah), (b, ba, bh));
            let p = ap.origin;
            let expected = Vec3::new(
                m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
                m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
                m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
            );
            assert!(bp.origin.dist(expected) < 1e-10);
        }
        assert_exact_planes(&placed);
    }
}

#[test]
fn material_changes_preserve_only_unchanged_planar_support_certificates() {
    let base = crate::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap().with_box_certificate(42).unwrap();
    let tool = crate::box_solid(Vec3::new(5., -1., -1.), Vec3::new(11., 11., 11.)).unwrap();
    let cut = crate::boolean(&base, &tool, crate::BoolOp::Cut).unwrap().unwrap();
    assert!((cut.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap().measure().volume - 500.).abs() < 1e-8);
    // Unchanged uniquely certified supports retain their role; a newly cut
    // support must never inherit the removed opposite wall's source identity.
    let mut retained = 0;
    let mut new_wall = 0;
    for index in 0..cut.face_count() {
        let actual = cut.planar_face(index).unwrap();
        let source = cut.face_sources().and_then(|s| s.get(index)).and_then(Option::as_ref);
        if let Some(FaceSource::Box { producer: Some(42), axis, high, .. }) = source {
            assert!(!(*axis == 0 && *high));
            let canonical = cut.face_plane(index).unwrap();
            assert!(actual.normal().dot(canonical.normal()) > 1. - 1e-10);
            assert!(actual.height(canonical.origin).abs() < 1e-10);
            retained += 1;
        }
        if actual.normal().x > 0.9 {
            assert!((actual.origin.x - 5.).abs() < 1e-10);
            assert!(!matches!(source, Some(FaceSource::Box { producer: Some(_), .. })));
            new_wall += 1;
        }
    }
    assert_eq!((retained, new_wall), (5, 1));
}

#[test]
fn canonical_revolve_axis_is_per_profile_and_independent_of_input_axis_sign() {
    for x in [-4., 4.] {
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(x - 1., 0.), Vec2::new(x + 1., 0.), Vec2::new(x + 1., 2.), Vec2::new(x - 1., 2.)]),
            holes: vec![],
        };
        let axis = crate::canonical_revolve_axis(&Plane::XY, &region, Vec2::default(), Vec2::Y).unwrap();
        assert_eq!(axis, crate::canonical_revolve_axis(&Plane::XY, &region, Vec2::default(), -Vec2::Y).unwrap());
        assert!(axis.cross(Plane::XY.to_world(region.centroid())).dot(Vec3::Z) > 0.);
        assert_eq!(axis, Vec3::Y * if x < 0. { 1. } else { -1. });
    }
}

#[test]
fn linear_side_frame_stays_fixed_when_endpoints_and_depth_change() {
    for (lo, hi, start, end) in [(3., 23., 0., 7.), (-9., 43., -3., 19.)] {
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::new(2., lo), Vec2::new(12., lo), Vec2::new(12., hi), Vec2::new(2., hi)]), holes: vec![] };
        let body = extrude(&Plane::XY, &[region], start, end).unwrap().remove(0);
        let plane = body
            .face_sources()
            .unwrap()
            .iter()
            .enumerate()
            .find_map(|(index, source)| match source {
                Some(FaceSource::ExtrudeSide { segment: Seg2::Line { a, b }, .. }) if a.x == 2. && b.x == 2. => body.face_plane(index),
                _ => None,
            })
            .unwrap();
        assert_eq!(plane.origin, Vec3::X * 2.);
        assert_eq!(plane.x, -Vec3::Y);
        assert_eq!(plane.normal(), -Vec3::X);
    }
}

#[test]
fn reflected_hole_walls_and_low_caps_keep_exact_outward_planes() {
    let outer = Loop2::polygon(&[Vec2::new(-10., -10.), Vec2::new(10., -10.), Vec2::new(10., 10.), Vec2::new(-10., 10.)]);
    let hole = Loop2::polygon(&[Vec2::new(-3., -2.), Vec2::new(3., -2.), Vec2::new(3., 2.), Vec2::new(-3., 2.)]);
    let body = extrude(&Plane::XY, &[Region2 { outer, holes: vec![hole] }], -4., 7.).unwrap().remove(0);
    let reflected = transform_matrix(&body, [[-1., 0., 0., 0.], [0., 2., 0., 0.], [0.2, 0., 1., 0.], [30., 40., 50., 1.]]).unwrap();
    assert_exact_planes(&reflected);
    assert_eq!(
        reflected.face_sources().unwrap().iter().filter(|source| matches!(source, Some(FaceSource::ExtrudeSide { plane: Some(_), .. }))).count(),
        8
    );
    assert_eq!(
        reflected.face_sources().unwrap().iter().filter(|source| matches!(source, Some(FaceSource::ExtrudeCap { high: false, .. }))).count(),
        1
    );
}

#[test]
fn side_basis_and_attached_coordinates_stay_continuous_through_vertical() {
    let mut previous = None;
    for epsilon in [1e-6, -1e-6] {
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(epsilon, 10.), Vec2::new(-5., 10.), Vec2::new(-5., 0.)]), holes: vec![] };
        let body = extrude(&Plane::XY, &[region], 0., 5.).unwrap().remove(0);
        let plane = body
            .face_sources()
            .unwrap()
            .iter()
            .enumerate()
            .find_map(|(index, source)| match source {
                Some(FaceSource::ExtrudeSide { segment: Seg2::Line { a, b }, .. }) if a.dist(Vec2::ZERO) < 1e-12 && b.y == 10. && b.x == epsilon => {
                    body.face_plane(index)
                }
                _ => None,
            })
            .unwrap();
        assert!(plane.x.dot(Vec3::Y) > 0.999999);
        assert_eq!(plane.y, Vec3::Z);
        let attached = plane.to_world(Vec2::new(3., 2.));
        assert!(attached.dist(Vec3::new(epsilon * 0.3, 3., 2.)) < 1e-10);
        if let Some(old) = previous {
            assert!(attached.dist(old) < 1e-6);
        }
        previous = Some(attached);
        assert_exact_planes(&body);
    }
}

#[test]
fn constructed_annulus_sides_follow_exact_source_edges() {
    let ring = Region2 { outer: Loop2::circle(Vec2::default(), 10.), holes: vec![Loop2::circle(Vec2::default(), 9.).reversed()] };
    for (start, end) in [(0., 7.), (-7., 0.), (-7., 7.)] {
        let bodies = extrude(&Plane::XY, std::slice::from_ref(&ring), start, end).unwrap();
        let body = &bodies[0];
        let sources = body.face_sources().unwrap();
        assert_eq!(sources.len(), body.face_count());
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.001)).unwrap();
        let mut inner = 0;
        let mut outer = 0;
        for (index, source) in sources.iter().enumerate() {
            let Some(FaceSource::ExtrudeSide { segment: Seg2::Arc { radius, .. }, .. }) = source else { continue };
            if (*radius - 10.).abs() < 1e-12 {
                outer += 1;
            } else {
                assert!((*radius - 9.).abs() < 1e-12);
                inner += 1;
            }
            let mut vertices = 0;
            for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
                if *face as usize != index {
                    continue;
                }
                for point in mesh.tri(triangle).unwrap() {
                    assert!((point.x.det_hypot(point.y) - radius).abs() < 1e-8, "face {index}, source {radius}, {point:?}");
                    vertices += 1;
                }
            }
            assert!(vertices > 0);
        }
        assert_eq!((outer, inner), (1, 1), "each full circle sweeps one side face");
        assert_eq!(sources.iter().filter(|source| matches!(source, Some(FaceSource::ExtrudeCap { .. }))).count(), 2);
    }
}

#[test]
fn constructed_side_identity_survives_affine_placement_without_recognition() {
    let region = Region2 { outer: Loop2::circle(Vec2::default(), 10.), holes: vec![] };
    let bodies = extrude(&Plane::named("XY").unwrap(), &[region], 0., 7.).unwrap();
    let source = &bodies[0];
    let placed = transform_matrix(source, [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [25., 30., 40., 1.]]).unwrap();
    for (original, placed) in source.face_sources().unwrap().iter().zip(placed.face_sources().unwrap()) {
        match (original, placed) {
            (Some(FaceSource::ExtrudeSide { segment: a, .. }), Some(FaceSource::ExtrudeSide { segment: b, .. })) => assert_eq!(a, b),
            (Some(FaceSource::ExtrudeCap { high: a, region: ar, .. }), Some(FaceSource::ExtrudeCap { high: b, region: br, .. })) => {
                assert_eq!(a, b);
                assert_eq!(ar, br)
            }
            _ => panic!("source role changed"),
        }
    }
    assert!((placed.size() - source.size()).abs() < 1e-8);
    assert!(placed.faces(0.001).unwrap().iter().all(|face| face.centroid.dist(Vec3::new(25., 30., 43.5)) < 11.));
}

#[test]
fn constructed_large_arc_split_and_reversal_preserve_one_source_segment() {
    let arc = Seg2::Arc { center: Vec2::default(), radius: 10., start: 0., sweep: std::f64::consts::PI * 5. / 3. };
    let outline = Loop2 { segs: vec![arc, Seg2::Line { a: arc.end(), b: arc.start() }] };
    for outline in [outline.clone(), outline.reversed()] {
        let body = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0., 7.).unwrap().remove(0);
        let sources = body.face_sources().unwrap();
        let arcs: Vec<_> = sources
            .iter()
            .filter_map(|source| match source {
                Some(FaceSource::ExtrudeSide { segment: Seg2::Arc { radius, sweep, .. }, .. }) => Some((radius, sweep)),
                _ => None,
            })
            .collect();
        assert_eq!(arcs.len(), 1, "the large input arc sweeps one side face");
        assert!(arcs.iter().all(|(radius, sweep)| (**radius - 10.).abs() < 1e-12 && (sweep.abs() - std::f64::consts::PI * 5. / 3.).abs() < 1e-12));
        assert_eq!(sources.iter().filter(|source| matches!(source, Some(FaceSource::ExtrudeSide { segment: Seg2::Line { .. }, .. }))).count(), 1);
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.001)).unwrap();
        for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
            if matches!(sources[*face as usize], Some(FaceSource::ExtrudeSide { segment: Seg2::Arc { .. }, .. })) {
                assert!(mesh.tri(triangle).unwrap().iter().all(|point| (point.x.det_hypot(point.y) - 10.).abs() < 1e-7));
            }
        }
    }
}

/// A certified block cut by, or joined with, a spherical shell (r 18.5 to 40) through both its
/// spheres: booleans with a tool that has a void (#451) keep the sources of the block's ends,
/// which they leave as they were.
#[test]
fn hollow_tool_booleans_keep_planar_support_certificates() {
    use std::f64::consts::{PI, TAU};
    let ring = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(18.5, 0.), b: Vec2::new(40., 0.) },
                Seg2::Arc { center: Vec2::ZERO, radius: 40., start: 0., sweep: PI },
                Seg2::Line { a: Vec2::new(-40., 0.), b: Vec2::new(-18.5, 0.) },
                Seg2::Arc { center: Vec2::ZERO, radius: 18.5, start: PI, sweep: -PI },
            ],
        },
        holes: vec![],
    };
    let shell = crate::revolve(&Plane::XY, &[ring], Vec2::ZERO, Vec2::X, TAU).unwrap().remove(0);
    assert_eq!(shell.shell_count(), 2, "a solid with a void");
    let block = crate::box_solid(Vec3::new(8., -4., -4.), Vec3::new(50., 4., 4.)).unwrap().with_box_certificate(42).unwrap();
    for op in [crate::BoolOp::Cut, crate::BoolOp::Union] {
        let r = crate::boolean(&block, &shell, op).unwrap().unwrap();
        let ends: Vec<f64> = (0..r.face_count())
            .filter(|i| {
                matches!(r.face_sources().and_then(|s| s.get(*i)).and_then(Option::as_ref), Some(FaceSource::Box { producer: Some(42), axis: 0, .. }))
            })
            .map(|i| r.planar_face(i).unwrap().origin.x)
            .collect();
        assert!([8., 50.].iter().all(|x| ends.iter().any(|e| (e - x).abs() < 1e-9)), "{op:?}: {ends:?}");
        assert_exact_planes(&r);
    }
}

/// A certified block (40 by 40 by 10) joined with an open cone surface (radius 6 at z 0, 10 at
/// z 100) that stands on the block's bottom and crosses its top (#15570). The union is two
/// shells: the block, its top split along the circle where the cone crosses it (radius 6.4), and
/// the cone above the top, whose cut edge lies on that circle. The top's halves share the block's
/// source, but that circle is where the cone meets the block, not a construction split: it stays
/// an edge. By hand: the block's 6 faces, 12 edges and 8 corners, the top's inner disc with its
/// circle and the circle's one vertex, the cone's wall with its cut edge, its seam, its rim and
/// their two vertices: 8 faces, 16 edges, 11 vertices.
#[test]
fn union_with_a_surface_crossing_a_certified_face_keeps_the_circle_it_meets_it_along() {
    use std::f64::consts::TAU;
    let block = crate::box_solid(Vec3::new(-20., -20., 0.), Vec3::new(20., 20., 10.)).unwrap().with_box_certificate(42).unwrap();
    let ring = |radius: f64| vec![Seg2::Arc { center: Vec2::ZERO, radius, start: 0., sweep: TAU }];
    let top = Plane::new(Vec3::new(0., 0., 100.), Vec3::X, Vec3::Y).unwrap();
    let cone = crate::loft_sheet(&[(Plane::XY, ring(6.)), (top, ring(10.))]).unwrap();
    let r = crate::boolean(&block, &cone, crate::BoolOp::Union).unwrap().unwrap();
    assert_eq!((r.shell_count(), r.face_count(), r.edge_count(), r.vertex_count()), (2, 8, 16, 11));
    let top_faces = (0..r.face_count())
        .filter(|i| {
            matches!(
                r.face_sources().and_then(|s| s.get(*i)).and_then(Option::as_ref),
                Some(FaceSource::Box { producer: Some(42), axis: 2, high: true, .. })
            )
        })
        .count();
    assert_eq!(top_faces, 2, "the block's top, split along the circle the cone crosses it in");
    // The cone's piece above the block is kept (it reaches z 100), and the split is where the
    // cone crosses z 10: radius 6 + (10 - 6) * 10 / 100 = 6.4. That circle has two vertices (the
    // split's and the cone's cut edge's), the rim at z 100 one (radius 10); each within its own
    // tolerance.
    assert!((r.exact_bounds().unwrap().max.z - 100.).abs() <= r.record().tolerance, "{:?}", r.exact_bounds());
    let on = |z: f64, radius: f64| {
        r.record()
            .vertices
            .iter()
            .filter(|v| (v.point[2] - z).abs() <= v.tolerance && (v.point[0].det_hypot(v.point[1]) - radius).abs() <= v.tolerance)
            .count()
    };
    assert_eq!((on(10., 6.4), on(100., 10.)), (2, 1), "{:?}", r.record().vertices);
}

#[test]
fn imported_face_sources_follow_booleans_without_leaking_from_cut_tools_or_merges() {
    let digest = "a".repeat(64);
    let raw_plate = crate::box_solid(Vec3::ZERO, Vec3::new(60., 40., 10.)).unwrap();
    let plate_step = crate::step_export(&[&raw_plate], "plate fixture").unwrap();
    let plate = crate::step_import(&plate_step).unwrap().bodies.remove(0).body.with_import_certificate(&digest, 7).unwrap();
    let top_source = (0..plate.face_count())
        .find_map(|i| {
            let p = plate.planar_face(i)?;
            (p.normal().z > 0.999 && (p.origin.z - 10.).abs() < 1e-9).then(|| plate.face_sources().unwrap()[i].clone())
        })
        .flatten()
        .expect("imported plate top source");
    assert!(matches!(top_source, FaceSource::Imported { producer: Some(7), .. }));

    // 1. Cut a hole through the plate: all 6 imported faces keep their identity, hole wall gets None.
    let hole = crate::cylinder(Vec3::new(45., 20., -1.), Vec3::Z, 3., 12.).unwrap();
    let holed = crate::boolean(&plate, &hole, crate::BoolOp::Cut).unwrap().unwrap();
    let holed_sources = holed.face_sources().expect("imported sources after hole");
    let top_matches: Vec<usize> = (0..holed.face_count()).filter(|&i| holed_sources[i].as_ref() == Some(&top_source)).collect();
    assert_eq!(top_matches.len(), 1, "top face should keep its imported identity after a hole");
    assert_eq!(
        holed_sources.iter().filter(|s| matches!(s, Some(FaceSource::Imported { producer: Some(7), .. }))).count(),
        6,
        "all 6 original imported faces survive a through-hole"
    );
    assert!(holed_sources.iter().any(Option::is_none), "the new cylindrical hole wall has no imported source");

    // 2. Cutting a native box with an imported tool must never leak the tool's imported identity.
    let native = crate::box_solid(Vec3::new(50., -5., -5.), Vec3::new(80., 45., 15.)).unwrap().with_box_certificate(9).unwrap();
    let carved = crate::boolean(&native, &plate, crate::BoolOp::Cut).unwrap().unwrap();
    let leaked = carved.face_sources().into_iter().flatten().any(|s| matches!(s, Some(FaceSource::Imported { .. })));
    assert!(!leaked, "cut cavity walls must never inherit the cutting tool's imported identity");

    // 3. Union with a native boss sitting on the top face keeps both the imported top and box faces.
    let boss = crate::box_solid(Vec3::new(40., 15., 10.), Vec3::new(50., 25., 20.)).unwrap().with_box_certificate(11).unwrap();
    let with_boss = crate::boolean(&plate, &boss, crate::BoolOp::Union).unwrap().unwrap();
    let boss_sources = with_boss.face_sources().expect("sources after union");
    assert!(boss_sources.iter().any(|s| s.as_ref() == Some(&top_source)), "imported top survives a boss union");
    assert!(
        boss_sources.iter().any(|s| matches!(s, Some(FaceSource::Box { producer: Some(11), .. }))),
        "native boss faces keep their box certificate"
    );

    // 4. Union with an adjacent coplanar box that merges their z=10 top faces must drop the merged face's imported identity.
    let extension = crate::box_solid(Vec3::new(60., 0., 0.), Vec3::new(80., 40., 10.)).unwrap().with_box_certificate(12).unwrap();
    let extended = crate::boolean(&plate, &extension, crate::BoolOp::Union).unwrap().unwrap();
    let ext_sources = extended.face_sources().unwrap_or(&[]);
    for i in 0..extended.face_count() {
        if let Some(p) = extended.planar_face(i)
            && p.normal().z > 0.999
            && (p.origin.z - 10.).abs() < 1e-9
        {
            let h = extended.history().unwrap();
            if h.faces[i].origins.len() > 1 {
                assert!(ext_sources.get(i).and_then(Option::as_ref).is_none(), "merged coplanar face must not keep imported source");
            }
        }
    }

    // 5. Split by plane preserves imported faces on both halves while the new split cap gets None.
    let halves = crate::split_by_plane(&plate, &Plane::from_normal(Vec3::new(30., 0., 0.), Vec3::X).unwrap()).unwrap();
    assert_eq!(halves.len(), 2);
    for half in &halves {
        let hs = half.face_sources().expect("imported sources after split");
        assert!(hs.iter().any(|s| s.as_ref() == Some(&top_source)), "each split half keeps the imported top face");
        let cap_none = (0..half.face_count())
            .filter(|&i| half.planar_face(i).is_some_and(|p| p.normal().x.abs() > 0.999 && (p.origin.x - 30.).abs() < 1e-9))
            .all(|i| hs[i].is_none());
        assert!(cap_none, "the new split face has no imported source");
    }

    // 6. Curved imported face (STEP cylinder) keeps its imported identity after a cross-hole cut.
    let raw_cyl = crate::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
    let cyl_step = crate::step_export(&[&raw_cyl], "cyl fixture").unwrap();
    let cyl = crate::step_import(&cyl_step).unwrap().bodies.remove(0).body.with_import_certificate(&digest, 8).unwrap();
    let curved_sources: Vec<FaceSource> =
        (0..cyl.face_count()).filter(|&i| cyl.planar_face(i).is_none()).filter_map(|i| cyl.face_sources().unwrap()[i].clone()).collect();
    assert!(!curved_sources.is_empty());
    let cross_hole = crate::cylinder(Vec3::new(-15., 0., 10.), Vec3::X, 2., 30.).unwrap();
    let holed_cyl = crate::boolean(&cyl, &cross_hole, crate::BoolOp::Cut).unwrap().unwrap();
    let hc_sources = holed_cyl.face_sources().expect("imported sources on holed cylinder");
    for orig in &curved_sources {
        assert!(hc_sources.iter().any(|s| s.as_ref() == Some(orig)), "curved imported face lost after cross-hole");
    }
}

/// #23836: a side whose line was moved to meet the arc before it is named by the line as drawn, the
/// first of two in a row, so that the sketch still finds its curve. So are the arcs.
#[test]
fn a_side_moved_to_meet_the_one_before_is_named_as_drawn() {
    use std::f64::consts::PI;
    let (v, e) = (Vec2::new, 5e-5);
    let segs = vec![
        Seg2::Line { a: v(0.0, -5.0), b: v(20.0, -5.0) },
        Seg2::Arc { center: v(20.0, 0.0), radius: 5.0, start: -PI / 2.0, sweep: PI / 2.0 },
        Seg2::Arc { center: v(20.0, e), radius: 5.0, start: 0.0, sweep: PI / 2.0 },
        Seg2::Line { a: v(20.0 - e, 5.0 + e), b: v(10.0, 5.0 + e) },
        Seg2::Line { a: v(10.0, 5.0 + e), b: v(0.0, 5.0 + e) },
        Seg2::Line { a: v(0.0, 5.0 + e), b: v(0.0, -5.0) },
    ];
    let region = Region2 { outer: Loop2 { segs: segs.clone() }, holes: vec![] };
    let body = crate::extrude_whole_sides(&Plane::XY, &[region], 0.0, 3.0, &|_, _| false).unwrap().remove(0);
    let named: Vec<Seg2> = (body.face_sources().unwrap().iter())
        .filter_map(|s| match s {
            Some(FaceSource::ExtrudeSide { segment, .. }) => Some(*segment),
            _ => None,
        })
        .collect();
    assert_eq!(named.len(), 5, "{named:?}");
    for (i, s) in segs.iter().enumerate() {
        assert_eq!(named.contains(s), i != 4, "segment {i}: {named:?}");
    }
}
