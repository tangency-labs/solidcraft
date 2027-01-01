//! Closed mesh fixtures use explicit input triangles, independent of a display tessellator.

use solidcore_kernel::math::det;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcore_kernel::surface::face_surface::{face_surface, record_face};
use solidcore_kernel::surface::surface::{Surface, SurfaceKind};
use solidcore_kernel::topology::face;

use super::*;

/// The mesh welded as [`reconstruct`] welds it, strips closed.
fn weld(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<TriMesh> {
    super::weld(positions, triangles, tolerance, Strips::Close)
}

fn convert(k: &mut Kernel, mesh: &TriMesh, tolerance: f64) -> Result<Brep> {
    reconstruct(k, &mesh.positions, &mesh.triangles, tolerance).map(|result| result.body)
}

fn cap_at(mesh: &mut TriMesh, outlines: &[&[Vec2]], height: f64) {
    let mut points = Vec::new();
    let mut ranges = Vec::new();
    for outline in outlines {
        let start = points.len();
        points.extend(outline.iter().map(|p| p.to_array()));
        ranges.push(start..points.len());
    }
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions
        .extend(points.iter().map(|p| Vec3::new(p[0], p[1], height)));
    let triangles = cap::triangulate(&points, &ranges).unwrap();
    mesh.triangles
        .extend(triangles.iter().map(|t| t.map(|i| i + offset)));
}

fn walls(mesh: &mut TriMesh, outline: &[Vec2], lo: f64, hi: f64, skip_bottom_edge: bool) {
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    for p in outline {
        mesh.positions
            .extend([Vec3::new(p.x, p.y, lo), Vec3::new(p.x, p.y, hi)]);
    }
    for (i, (a, b)) in outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .enumerate()
    {
        if skip_bottom_edge && a.y == 0. && b.y == 0. {
            continue;
        }
        let i = offset + 2 * u32::try_from(i).unwrap();
        let j = if i + 2 == mesh.positions.len() as u32 {
            offset
        } else {
            i + 2
        };
        mesh.triangles.extend([[i, j, j + 1], [i, j + 1, i + 1]]);
    }
}

fn prism(outlines: &[&[Vec2]], height: f64) -> TriMesh {
    let mut mesh = TriMesh::default();
    cap_at(&mut mesh, outlines, 0.);
    cap_at(&mut mesh, outlines, height);
    for outline in outlines {
        walls(&mut mesh, outline, 0., height, false);
    }
    mesh
}

fn rectangle(x: f64, y: f64, width: f64, depth: f64) -> [Vec2; 4] {
    [
        Vec2::new(x, y),
        Vec2::new(x + width, y),
        Vec2::new(x + width, y + depth),
        Vec2::new(x, y + depth),
    ]
}

fn circular_points(center: Vec2, radius: f64, count: usize, phase: f64) -> Vec<Vec2> {
    (0..count)
        .map(|i| {
            let angle = (i as f64 + phase) * TAU / count as f64;
            center + Vec2::new(det::cos(angle), det::sin(angle)) * radius
        })
        .collect()
}

fn move_mesh(mesh: &mut TriMesh, angle: f64, offset: Vec3, f32_input: bool) {
    let normal = normalize(Vec3::new(1., 2., 3.)).unwrap();
    for p in &mut mesh.positions {
        let q = *p * det::cos(angle)
            + normal.cross(*p) * det::sin(angle)
            + normal * (normal.dot(*p) * (1. - det::cos(angle)))
            + offset;
        *p = if f32_input {
            Vec3::new(
                f64::from(q.x as f32),
                f64::from(q.y as f32),
                f64::from(q.z as f32),
            )
        } else {
            q
        };
    }
}

fn cylinders(body: &Brep) -> usize {
    body.face_list()
        .iter()
        .filter(|&&id| matches!(face::surface(body, id).unwrap().map(Surface::kind), Some(SurfaceKind::Cone(c)) if c.is_cylinder()))
        .count()
}

fn surface_kinds(body: &Brep) -> Vec<&'static str> {
    body.face_list()
        .iter()
        .map(
            |&id| match face::surface(body, id).unwrap().map(Surface::kind) {
                Some(SurfaceKind::Cone(c)) if c.is_cylinder() => "cylinder",
                Some(SurfaceKind::Plane(_)) => "plane",
                Some(SurfaceKind::SurfOfExtrusion(_)) => "extrusion",
                Some(SurfaceKind::BSpline(_)) => "spline",
                _ => "other",
            },
        )
        .collect()
}

fn assert_volume(k: &mut Kernel, body: &mut Brep, expected: f64, tolerance: f64) {
    assert!(native::is_valid(k, body).unwrap());
    let volume = native::volume(k, body).unwrap().unwrap();
    assert!(
        (volume - expected).abs() < tolerance,
        "{volume} of {expected}"
    );
}

#[test]
fn reconstructs_planes_holes_and_round_walls_in_arbitrary_orientation() {
    let outer = [
        [0., 0.],
        [40., 0.],
        [40., 20.],
        [20., 20.],
        [20., 30.],
        [0., 30.],
    ]
    .map(Vec2::from_array);
    let hole = circular_points(Vec2::new(10., 10.), 4., 96, 0.);
    let mut mesh = prism(&[&outer, &hole], 15.);
    move_mesh(&mut mesh, 0.73, Vec3::new(31., -17., 9.), false);
    let mut k = Kernel::default();
    let mut body = convert(&mut k, &mesh, 0.05).unwrap();
    assert_volume(&mut k, &mut body, (1000. - PI * 16.) * 15., 1e-6);
    assert_eq!(cylinders(&body), 1);
    assert!(body.face_list().len() < 15);
}

#[test]
fn hinted_caps_keep_straight_sides_across_different_subdivisions() {
    let outer = [
        Vec2::new(0., 0.),
        Vec2::new(40., 0.),
        Vec2::new(40., 20.),
        Vec2::new(20., 20.),
        Vec2::new(20., 30.),
        Vec2::new(0., 30.),
    ];
    let subdivide = |counts: [usize; 6]| {
        outer
            .iter()
            .zip(outer.iter().cycle().skip(1))
            .zip(counts)
            .enumerate()
            .flat_map(|(edge, ((&a, &b), n))| {
                (0..n).map(move |i| {
                    let t = i as f64 / n as f64;
                    (a + (b - a) * t, (edge as f64 + t) / 6.)
                })
            })
            .collect::<Vec<_>>()
    };
    let circle = |count| {
        circular_points(Vec2::new(10., 10.), 4., count, 0.)
            .into_iter()
            .enumerate()
            .map(|(i, p)| (p, i as f64 / count as f64))
            .collect::<Vec<_>>()
    };
    let lower = subdivide([11, 2, 3, 2, 2, 10]);
    let upper = subdivide([7, 2, 2, 2, 4, 7]);
    let lower_circle = circle(64);
    let upper_circle = circle(68);
    assert_eq!((lower.len(), upper.len()), (30, 24));
    let coordinates = |ring: &[(Vec2, f64)]| ring.iter().map(|&(p, _)| p).collect::<Vec<_>>();
    let (lower_points, upper_points) = (coordinates(&lower), coordinates(&upper));
    let (lower_hole, upper_hole) = (coordinates(&lower_circle), coordinates(&upper_circle));
    let mut mesh = TriMesh::default();
    cap_at(&mut mesh, &[&lower_points, &lower_hole], 0.);
    cap_at(&mut mesh, &[&upper_points, &upper_hole], 15.);
    // Triangulate between the independently sampled rings by their original perimeter order.
    let bridge = |mesh: &mut TriMesh, lower: &[(Vec2, f64)], upper: &[(Vec2, f64)]| {
        let offset = mesh.positions.len() as u32;
        mesh.positions
            .extend(lower.iter().map(|(p, _)| Vec3::new(p.x, p.y, 0.)));
        mesh.positions
            .extend(upper.iter().map(|(p, _)| Vec3::new(p.x, p.y, 15.)));
        let (mut i, mut j) = (0, 0);
        while i < lower.len() || j < upper.len() {
            let a = offset + (i % lower.len()) as u32;
            let b = offset + lower.len() as u32 + (j % upper.len()) as u32;
            let next_lower = if i < lower.len() {
                lower.get(i + 1).map_or(1., |p| p.1)
            } else {
                f64::INFINITY
            };
            let next_upper = if j < upper.len() {
                upper.get(j + 1).map_or(1., |p| p.1)
            } else {
                f64::INFINITY
            };
            if next_lower <= next_upper {
                let c = offset + ((i + 1) % lower.len()) as u32;
                mesh.triangles.push([a, c, b]);
                i += 1;
            } else {
                let c = offset + lower.len() as u32 + ((j + 1) % upper.len()) as u32;
                mesh.triangles.push([a, c, b]);
                j += 1;
            }
        }
    };
    bridge(&mut mesh, &lower, &upper);
    bridge(&mut mesh, &lower_circle, &upper_circle);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Analytic);
    let mut body = result.body;
    assert_eq!(body.face_list().len(), 9);
    assert_eq!(cylinders(&body), 1);
    assert_volume(&mut k, &mut body, (1000. - 16. * PI) * 15., 1e-6);
}

#[test]
fn planar_boxes_are_exact_and_coarse_polygons_are_not_rounded() {
    let mesh = prism(&[&rectangle(0., 0., 10., 20.)], 30.);
    let mut k = Kernel::default();
    let mut body = convert(&mut k, &mesh, 0.01).unwrap();
    assert_eq!(body.face_list().len(), 6);
    assert_volume(&mut k, &mut body, 6000., 1e-6);
    let points = circular_points(Vec2::ZERO, 10., 6, 0.);
    assert_eq!(fit_loop(&points, 1., 1e-6).segs.len(), 6);
    let points = circular_points(Vec2::ZERO, 10., 16, 0.);
    assert_eq!(fit_loop(&points, 0.001, 1e-6).segs.len(), 16);
    assert_exact_circle(&fit_loop(&points, 0.2, 1e-6), Vec2::ZERO, 10.);
}

fn assert_exact_circle(fitted: &Loop2, center: Vec2, radius: f64) {
    let [
        Seg2::Arc {
            center: c,
            radius: r,
            sweep,
            ..
        },
    ] = fitted.segs.as_slice()
    else {
        panic!("not one arc: {fitted:?}")
    };
    assert!(
        c.dist(center) < 1e-9 && (r - radius).abs() < 1e-9,
        "centre {c:?}, radius {r}"
    );
    assert!((sweep.abs() - TAU).abs() < 1e-9, "sweep {sweep}");
}

#[test]
fn invalid_mesh_reports_edge_counts_and_a_location() {
    let mut k = Kernel::default();
    let open = [Vec3::ZERO, Vec3::X, Vec3::Y];
    let error = reconstruct(&mut k, &open, &[[0, 1, 2]], 0.05).unwrap_err();
    assert!(
        matches!(
            error,
            SolidError::MeshTopology { open: 3, nonmanifold: 0, inconsistent: 0, start, end }
                if start == [0., 0., 0.] && end == [1., 0., 0.]
        ),
        "{error}"
    );
    let mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    let mut duplicate = mesh.clone();
    duplicate.triangles.push(duplicate.triangles[0]);
    let error = convert(&mut k, &duplicate, 0.05).unwrap_err();
    assert!(
        matches!(
            error,
            SolidError::MeshTopology {
                open: 0,
                nonmanifold: 3,
                ..
            }
        ),
        "{error}"
    );
    // Exercise a same-direction pair without depending on the earlier orientation repair.
    let edges = BTreeMap::from([((0, 1), (2, 2)), ((0, 2), (2, 0))]);
    let mesh = TriMesh {
        positions: open.to_vec(),
        triangles: vec![],
    };
    let error = check_edge_uses(&mesh, &edges).unwrap_err();
    assert!(
        matches!(
            error,
            SolidError::MeshTopology {
                open: 0,
                nonmanifold: 0,
                inconsistent: 1,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn refuses_open_and_hostile_inputs() {
    let mut k = Kernel::default();
    let open = [Vec3::ZERO, Vec3::X, Vec3::Y];
    assert!(reconstruct(&mut k, &open, &[[0, 1, 2]], 0.05).is_err());
    assert!(reconstruct(&mut k, &open, &[[0, 1, u32::MAX]], 0.05).is_err());
    let mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    let mut nonmanifold = mesh.clone();
    nonmanifold.triangles.push(nonmanifold.triangles[0]);
    assert!(convert(&mut k, &nonmanifold, 0.05).is_err());
    for tolerance in [f64::NAN, f64::INFINITY, -1., 0., 2.] {
        assert!(convert(&mut k, &mesh, tolerance).is_err());
    }
    for coordinate in [f64::NAN, f64::INFINITY, f64::MAX, 1e9, 1e30] {
        let mesh = TriMesh {
            positions: vec![Vec3::new(coordinate, 0., 0.)],
            triangles: vec![],
        };
        assert!(convert(&mut k, &mesh, 0.05).is_err());
    }
}

#[test]
fn a_zero_area_triangle_is_dropped() {
    let mut mesh = prism(&[&rectangle(0., 0., 20., 10.)], 5.);
    let first = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions
        .extend([Vec3::ZERO, Vec3::new(10., 0., 0.), Vec3::new(20., 0., 0.)]);
    mesh.triangles.push([first, first + 1, first + 2]);
    let mut k = Kernel::default();
    let mut body = convert(&mut k, &mesh, 0.01).unwrap();
    assert_eq!(body.face_list().len(), 6);
    assert_volume(&mut k, &mut body, 1000., 1e-6);
    let sliver = [Vec3::ZERO, Vec3::X, Vec3::new(2., 0., 0.)];
    let error = reconstruct(&mut k, &sliver, &[[0, 1, 2]], 0.05)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no triangle of any area"), "{error}");
}

#[test]
fn mesh_budget_is_checked_before_welding() {
    let mut k = Kernel::default();
    let triangles = vec![[0, 1, 2]; MAX_TRIANGLES + 1];
    let error = reconstruct(&mut k, &[], &triangles, 0.05)
        .unwrap_err()
        .to_string();
    assert!(error.contains("200000 triangles"), "{error}");
    let positions = vec![Vec3::ZERO; MAX_TRIANGLES * 3 + 1];
    let error = reconstruct(&mut k, &positions, &[], 0.05)
        .unwrap_err()
        .to_string();
    assert!(error.contains("600000 vertices"), "{error}");
}

#[test]
fn fitting_cannot_open_a_hole_through_a_nearby_wall() {
    let outer = polygon(&rectangle(-1., -1., 2., 2.));
    let points = circular_points(Vec2::ZERO, 1.02, 12, 0.5);
    let inner = polygon(&points);
    let fitted = fit_loop(&points, 0.05, 1e-6);
    assert_exact_circle(&fitted, Vec2::ZERO, 1.02);
    assert!(
        !certify_nesting(
            &mut Kernel::default(),
            &[outer.clone(), inner],
            &[outer, fitted],
            1e-6,
            3.
        )
        .unwrap()
    );
}

fn perforated_plate(rows: usize, cols: usize) -> TriMesh {
    let outer = rectangle(0., 0., cols as f64 * 4. + 2., rows as f64 * 4. + 2.);
    let holes: Vec<_> = (0..rows)
        .flat_map(|r| {
            (0..cols).map(move |c| rectangle(c as f64 * 4. + 2., r as f64 * 4. + 2., 2., 2.))
        })
        .collect();
    let outlines: Vec<_> = std::iter::once(outer.as_slice())
        .chain(holes.iter().map(<[Vec2; 4]>::as_slice))
        .collect();
    prism(&outlines, 3.)
}

#[test]
fn many_holes_keep_the_source_facets_when_analytic_work_is_bounded() {
    let mesh = perforated_plate(20, 20);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_list().len(), 1606);
    let mut body = result.body;
    assert!(
        (native::volume(&mut k, &mut body).unwrap().unwrap() - (82. * 82. - 400. * 4.) * 3.).abs()
            < 1e-6
    );
    let mesh = perforated_plate(7, 7);
    let mut body = convert(&mut k, &mesh, 0.05).unwrap();
    assert_volume(&mut k, &mut body, (30. * 30. - 49. * 4.) * 3., 1e-6);
}

fn notch() -> Vec<Vec2> {
    let mut points = vec![Vec2::ZERO, Vec2::new(20., 0.), Vec2::new(20., 12.)];
    points.extend((0..=48).map(|i| {
        let angle = -f64::from(i) * PI / 48.;
        Vec2::new(10. + 4. * det::cos(angle), 12. + 4. * det::sin(angle))
    }));
    points.push(Vec2::new(0., 12.));
    points
}

#[test]
fn restores_a_partial_circular_notch_without_faceting_its_wall() {
    let profile = notch();
    let mesh = prism(&[&profile], 5.);
    let fitted = fit_loop(&profile, 0.05, mesh.size() * 1e-7);
    assert!(
        fitted.segs.iter().any(|s| matches!(s, Seg2::Arc { .. })),
        "{fitted:?}"
    );
    let mut k = Kernel::default();
    let mut body = convert(&mut k, &mesh, 0.05).unwrap();
    assert_eq!(cylinders(&body), 1, "{:?}", surface_kinds(&body));
    assert!(body.face_list().len() < 12, "{}", body.face_list().len());
    for &id in body.face_list() {
        let surface = face::surface(&body, id).unwrap().unwrap();
        if !matches!(surface.kind(), SurfaceKind::Cone(c) if c.is_cylinder()) {
            continue;
        }
        let domain = face::uv_domain(&body, id).unwrap();
        let record = record_face(&k, surface, &domain).unwrap();
        assert!(
            matches!(
                &record.surface,
                solidcore_kernel::eval::Surface::Cylinder { .. }
            ),
            "{record:?}"
        );
        assert!(record.nurbs.is_some());
        let rebuilt = face_surface(
            &k,
            &record.surface,
            record.nurbs.as_ref(),
            record.domain,
            &[],
        )
        .unwrap();
        assert_eq!(
            record_face(&k, &rebuilt.surface, &rebuilt.uv_domain).unwrap(),
            record
        );
    }
    assert_volume(&mut k, &mut body, (240. - 8. * PI) * 5., 0.01);
}

#[test]
fn reconstructs_a_plate_with_perpendicular_notched_extrusions() {
    let plate = rectangle(0., 0., 40., 28.);
    let left = rectangle(4., 4., 20., 4.);
    let right = rectangle(4., 20., 20., 4.);
    let mut source = TriMesh::default();
    cap_at(&mut source, &[&plate], 0.);
    cap_at(&mut source, &[&plate, &left, &right], 3.);
    walls(&mut source, &plate, 0., 3., false);
    let profile = notch();
    for y in [4., 20.] {
        let mut upper = TriMesh::default();
        cap_at(&mut upper, &[&profile], 0.);
        cap_at(&mut upper, &[&profile], 4.);
        walls(&mut upper, &profile, 0., 4., true);
        let offset = u32::try_from(source.positions.len()).unwrap();
        source.positions.extend(
            upper
                .positions
                .iter()
                .map(|p| Vec3::new(4. + p.x, y + p.z, 3. + p.y)),
        );
        source
            .triangles
            .extend(upper.triangles.iter().map(|t| t.map(|i| i + offset)));
    }
    for rotated in [false, true] {
        let mut mesh = source.clone();
        if rotated {
            move_mesh(&mut mesh, 0.4, Vec3::new(11., -7., 5.), true);
        }
        let mut k = Kernel::default();
        let mut body = convert(&mut k, &mesh, 0.05)
            .unwrap_or_else(|error| panic!("rotated={rotated}: {error:?}"));
        assert!(cylinders(&body) >= 2, "{:?}", surface_kinds(&body));
        assert!(body.face_list().len() < 50);
        assert_volume(&mut k, &mut body, 3360. + 8. * (240. - 8. * PI), 0.1);
    }
}

/// Build a stepped cylindrical mesh whose two sections use different angular sampling phases.
fn phase_shifted_stepped_cylinder() -> TriMesh {
    let n = 96usize;
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for (radius, z, phase) in [(12., 0., 0.), (12., 4., 0.3), (8., 4., 0.7), (8., 9., 0.1)] {
        for i in 0..n {
            let angle = (i as f64 + phase) * TAU / n as f64;
            positions.push(Vec3::new(
                f64::from((radius * det::cos(angle)) as f32),
                f64::from((radius * det::sin(angle)) as f32),
                z,
            ));
        }
    }
    for layer in 0..3 {
        for i in 0..n {
            let a = (layer * n + i) as u32;
            let b = (layer * n + (i + 1) % n) as u32;
            let c = ((layer + 1) * n + (i + 1) % n) as u32;
            let d = ((layer + 1) * n + i) as u32;
            triangles.extend([[a, b, c], [a, c, d]]);
        }
    }
    positions.extend([Vec3::ZERO, Vec3::new(0., 0., 9.)]);
    for i in 0..n {
        triangles.push([(4 * n) as u32, ((i + 1) % n) as u32, i as u32]);
        triangles.push([
            (4 * n + 1) as u32,
            (3 * n + i) as u32,
            (3 * n + (i + 1) % n) as u32,
        ]);
    }
    TriMesh {
        positions,
        triangles,
    }
}

#[test]
fn reconstructs_a_stepped_cylinder_with_different_tessellation_phases() {
    let mesh = phase_shifted_stepped_cylinder();
    let mut k = Kernel::default();
    let mut body = convert(&mut k, &mesh, 0.05).unwrap();
    assert!(body.face_list().len() < 16, "{}", body.face_list().len());
    assert_eq!(cylinders(&body), 2);
    assert_volume(&mut k, &mut body, 896. * PI, 0.03);
}

#[test]
fn rotated_f32_stepped_cylinder_preserves_the_analytic_shape() {
    let mut mesh = phase_shifted_stepped_cylinder();
    move_mesh(&mut mesh, 0.43, Vec3::new(13., -9., 7.), true);
    let mut k = Kernel::default();
    let mut body = convert(&mut k, &mesh, 0.05).unwrap();
    assert!(body.face_list().len() < 16);
    assert_volume(&mut k, &mut body, 896. * PI, 0.03);
}

#[test]
fn radial_damage_outside_tolerance_is_not_fitted() {
    let mut mesh = phase_shifted_stepped_cylinder();
    mesh.positions[0].x += 0.4;
    let mut k = Kernel::default();
    let original = weld(&mesh.positions, &mesh.triangles, 0.05)
        .unwrap()
        .volume();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    let mut body = result.body;
    assert!((native::volume(&mut k, &mut body).unwrap().unwrap() - original).abs() < 1e-5);
}

/// A cap with a square hole keeps its boundary indices, excludes the hole and has area 100 - 16.
#[test]
fn cap_triangulation_preserves_holes_and_boundary_indices() {
    let points = [
        [0., 0.],
        [10., 0.],
        [10., 10.],
        [0., 10.],
        [3., 3.],
        [7., 3.],
        [7., 7.],
        [3., 7.],
    ];
    let triangles = cap::triangulate(&points, &[0..4, 4..8]).unwrap();
    assert_eq!(triangles.len(), 8);
    let mut area = 0.;
    for t in &triangles {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert!(cross > 0.);
        area += cross * 0.5;
        let center = [(a[0] + b[0] + c[0]) / 3., (a[1] + b[1] + c[1]) / 3.];
        assert!(!(center[0] > 3. && center[0] < 7. && center[1] > 3. && center[1] < 7.));
    }
    assert!((area - 84.).abs() < 1e-12);
    for r in [0..4, 4..8] {
        for a in r.clone() {
            let b = r.start + (a + 1 - r.start) % r.len();
            assert_eq!(
                triangles
                    .iter()
                    .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
                    .filter(|&(u, v)| (u as usize == a && v as usize == b)
                        || (u as usize == b && v as usize == a))
                    .count(),
                1
            );
        }
    }
}

/// Invalid ranges, non-finite coordinates and crossing boundaries never produce a partial cap.
#[test]
fn cap_triangulation_refuses_invalid_boundaries() {
    let crossing = [[0., 0.], [4., 4.], [0., 4.], [4., 0.]];
    assert!(cap::triangulate(&crossing, std::slice::from_ref(&(0..4))).is_none());
    assert!(cap::triangulate(&crossing, std::slice::from_ref(&(0..5))).is_none());
    assert!(cap::triangulate(&crossing, std::slice::from_ref(&(0..2))).is_none());
    assert!(
        cap::triangulate(
            &[[f64::NAN, 0.], [1., 0.], [0., 1.]],
            std::slice::from_ref(&(0..3))
        )
        .is_none()
    );
}

/// Each convex face is triangulated independently; conversion welds the shared corners.
fn polyhedron(faces: &[Vec<Vec3>], inside: Vec3) -> TriMesh {
    let mut mesh = TriMesh::default();
    for face in faces {
        let offset = mesh.positions.len() as u32;
        mesh.positions.extend(face);
        for i in 1..face.len() - 1 {
            let mut t = [offset, offset + i as u32, offset + i as u32 + 1];
            let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
            if (b - a).cross(c - a).dot((a + b + c) / 3. - inside) < 0. {
                t.swap(1, 2);
            }
            mesh.triangles.push(t);
        }
    }
    mesh
}

fn octahedron(radius: f64) -> TriMesh {
    let mut faces = Vec::new();
    for z in [-radius, radius] {
        for i in 0..4 {
            let a = f64::from(i) * PI / 2.;
            let b = f64::from(i + 1) * PI / 2.;
            faces.push(vec![
                Vec3::new(0., 0., z),
                Vec3::new(radius * det::cos(a), radius * det::sin(a), 0.),
                Vec3::new(radius * det::cos(b), radius * det::sin(b), 0.),
            ]);
        }
    }
    polyhedron(&faces, Vec3::ZERO)
}

#[test]
fn a_rounded_mesh_keeps_its_facets_and_exact_polygonal_volume() {
    let mesh = octahedron(10.);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_list().len(), 8);
    assert!(surface_kinds(&result.body).iter().all(|&s| s == "plane"));
    let mut body = result.body;
    assert_volume(&mut k, &mut body, 4000. / 3., 1e-7);
}

#[test]
fn a_chamfered_part_keeps_one_face_per_flat() {
    let p = |x, y, z| Vec3::new(x, y, z);
    let faces = vec![
        vec![
            p(0., 0., 0.),
            p(20., 0., 0.),
            p(20., 10., 0.),
            p(10., 20., 0.),
            p(0., 20., 0.),
        ],
        vec![
            p(0., 0., 0.),
            p(0., 0., 20.),
            p(0., 10., 20.),
            p(0., 20., 10.),
            p(0., 20., 0.),
        ],
        vec![
            p(0., 0., 0.),
            p(20., 0., 0.),
            p(20., 0., 10.),
            p(10., 0., 20.),
            p(0., 0., 20.),
        ],
        vec![p(20., 0., 0.), p(20., 10., 0.), p(20., 0., 10.)],
        vec![p(0., 20., 0.), p(10., 20., 0.), p(0., 20., 10.)],
        vec![p(0., 0., 20.), p(10., 0., 20.), p(0., 10., 20.)],
        vec![
            p(20., 10., 0.),
            p(10., 20., 0.),
            p(0., 20., 10.),
            p(0., 10., 20.),
            p(10., 0., 20.),
            p(20., 0., 10.),
        ],
    ];
    let mesh = polyhedron(&faces, p(5., 5., 5.));
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_list().len(), 7);
    assert_volume(&mut k, &mut { result.body }, 4000., 1e-6);
}

#[test]
fn subdivided_coplanar_rims_keep_every_shared_edge() {
    let p = |x, y, z| Vec3::new(x, y, z);
    let mut mesh = TriMesh::default();
    for (o, u, v) in [
        (p(0., 0., 0.), p(0., 10., 0.), p(20., 0., 0.)),
        (p(0., 0., 4.), p(20., 0., 0.), p(0., 10., 0.)),
        (p(0., 0., 0.), p(0., 0., 4.), p(0., 10., 0.)),
        (p(20., 0., 0.), p(0., 10., 0.), p(0., 0., 4.)),
        (p(0., 0., 0.), p(20., 0., 0.), p(0., 0., 4.)),
        (p(0., 10., 0.), p(0., 0., 4.), p(20., 0., 0.)),
    ] {
        let n = mesh.positions.len() as u32;
        mesh.positions.extend([
            o,
            o + u * 0.5,
            o + u,
            o + u + v * 0.5,
            o + u + v,
            o + u * 0.5 + v,
            o + v,
            o + v * 0.5,
            o + (u + v) * 0.5,
        ]);
        for i in 0..8 {
            mesh.triangles.push([n + 8, n + i, n + (i + 1) % 8]);
        }
    }
    let mut k = Kernel::default();
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    let mut body = faceted::build(&mut k, &welded).unwrap().body;
    assert_eq!(body.face_list().len(), 6);
    assert_eq!(body.edge_list().len(), 24);
    assert_volume(&mut k, &mut body, 800., 1e-7);
}

#[test]
fn a_collinear_sliver_is_resolved_without_opening_a_closed_mesh() {
    let positions = vec![
        Vec3::ZERO,
        Vec3::new(10., 0., 0.),
        Vec3::new(0., 10., 0.),
        Vec3::new(0., 0., 10.),
        Vec3::new(5., 0., 0.),
    ];
    let oriented = |mut t: [u32; 3]| {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        if (b - a)
            .cross(c - a)
            .dot((a + b + c) / 3. - Vec3::new(2.5, 2.5, 2.5))
            < 0.
        {
            t.swap(1, 2);
        }
        t
    };
    let abc = oriented([0, 1, 2]);
    let abd = oriented([0, 1, 3]);
    let k = (0..3)
        .find(|&k| {
            [abc[k], abc[(k + 1) % 3]]
                .iter()
                .all(|v| *v == 0 || *v == 1)
        })
        .unwrap();
    let (x, y) = (abc[k], abc[(k + 1) % 3]);
    let k = (0..3)
        .find(|&k| abd[k] == y && abd[(k + 1) % 3] == x)
        .unwrap();
    let r = abd[(k + 2) % 3];
    let mut triangles = vec![
        abc,
        oriented([0, 2, 3]),
        oriented([1, 2, 3]),
        [y, 4, r],
        [4, x, r],
    ];
    let mut kernel = Kernel::default();
    assert!(reconstruct(&mut kernel, &positions, &triangles, 0.05).is_err());
    triangles.push([x, 4, y]);
    let result = reconstruct(&mut kernel, &positions, &triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_volume(&mut kernel, &mut { result.body }, 1000. / 6., 1e-7);
}

/// A tetrahedron whose side `0`-`1` one face runs whole and the other split at two points, the
/// gap closed by two collinear slivers. One sliver's long side is a short side of the other, so it
/// has no triangle to split until the other is resolved, whichever order they are listed in (#25747).
#[test]
fn chained_collinear_slivers_are_resolved_in_either_order() {
    let positions = [
        Vec3::ZERO,
        Vec3::new(4., 0., 0.),
        Vec3::new(0., 4., 0.),
        Vec3::new(0., 0., 4.),
        Vec3::new(1., 0., 0.),
        Vec3::new(2., 0., 0.),
    ];
    let solid = [
        [0, 2, 1],
        [0, 3, 2],
        [1, 2, 3],
        [0, 4, 3],
        [4, 5, 3],
        [5, 1, 3],
    ];
    // `outer` lies on the whole side; `inner`'s long side is `outer`'s short side `0`-`5`.
    let (outer, inner) = ([0, 1, 5], [0, 5, 4]);
    for slivers in [[outer, inner], [inner, outer]] {
        let triangles: Vec<_> = solid.into_iter().chain(slivers).collect();
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &positions, &triangles, 0.05).unwrap();
        assert_eq!(result.kind, ReconstructionKind::Faceted);
        assert_eq!(result.body.face_list().len(), 4);
        assert_volume(&mut k, &mut { result.body }, 64. / 6., 1e-7);
    }
}

/// A 10 mm cube and, beside it, a speck as a decimated scan leaves them: a closed tetrahedron
/// 0.12 mm long and 3.6e-6 mm across, whose corner `m` lies on its side `c`-`d` and within the
/// weld distance of its side `c`-`a`. The mesh is 24.7 mm across, so corners weld within
/// 2.47e-6 mm: `m` is 1.8e-6 mm off `c`-`a`, which makes `a m c` and `c m d` slivers, while `a`
/// is 3.6e-6 mm off `c`-`d`, so `a c d` and `a d m` are kept. Both slivers have their long side
/// on `a c d`. Whichever splits it first leaves a half on the other's three corners, which was
/// then split at its own corner into triangles of two corners, and the cube was refused with
/// "degenerate triangle". The speck bounds no volume: the cube converts as it does alone, and
/// no triangle of the speck is left, with either kept triangle wound either way.
#[test]
fn a_speck_whose_corner_lies_on_two_of_its_sides_is_dropped_in_either_order() {
    let l = 0.1;
    let (c, a, d, m) = (8, 9, 10, 11);
    let mut positions: Vec<_> = [
        [0., 0., 0.],
        [10., 0., 0.],
        [10., 10., 0.],
        [0., 10., 0.],
        [0., 0., 10.],
        [10., 0., 10.],
        [10., 10., 10.],
        [0., 10., 10.],
    ]
    .map(|[x, y, z]| Vec3::new(x, y, z))
    .into();
    positions.extend([
        Vec3::new(20., 0., 0.),
        Vec3::new(20. + l, 3.6e-6, 0.),
        Vec3::new(20. + 1.2 * l, 0., 0.),
        Vec3::new(20. + 0.5 * l, 0., 0.),
    ]);
    let cube = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let (on_ca, on_cd) = ([a, m, c], [c, m, d]);
    // A scan's speck is not always wound one way: either kept triangle may run backwards.
    for kept in [
        [[a, c, d], [a, d, m]],
        [[a, c, d], [a, m, d]],
        [[a, d, c], [a, d, m]],
        [[a, d, c], [a, m, d]],
    ] {
        for slivers in [[on_ca, on_cd], [on_cd, on_ca]] {
            let triangles: Vec<_> = cube.into_iter().chain(kept).chain(slivers).collect();
            // Nothing of the speck is left for the later steps, whichever way it was wound.
            let welded = weld(&positions, &triangles, 0.05).unwrap();
            assert_eq!(
                welded.triangles.len(),
                12,
                "kept {kept:?}, slivers {slivers:?}"
            );
            let mut k = Kernel::default();
            let result = reconstruct(&mut k, &positions, &triangles, 0.05)
                .unwrap_or_else(|e| panic!("kept {kept:?}, slivers {slivers:?}: {e:?}"));
            assert_eq!(result.kind, ReconstructionKind::Analytic);
            assert_eq!(result.body.face_list().len(), 6);
            assert_volume(&mut k, &mut { result.body }, 1000., 1e-7);
        }
    }
}

/// A 30 x 20 x 10 mm box whose edge `y = 0, z = 10` is split at `top` by the top face and at
/// `front` by the front face, the two joined by the zero-area triangles of `strip`, each given by
/// the `x` of its corners along that edge.
fn box_with_split_edge(
    top: &[f64],
    front: &[f64],
    strip: &[[f64; 3]],
) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut positions = Vec::new();
    for z in [0., 10.] {
        for (x, y) in [(0., 0.), (30., 0.), (30., 20.), (0., 20.)] {
            positions.push(Vec3::new(x, y, z));
        }
    }
    let mut at = |x: f64| -> u32 {
        let p = Vec3::new(x, 0., 10.);
        let i = positions.iter().position(|q| *q == p).unwrap_or_else(|| {
            positions.push(p);
            positions.len() - 1
        });
        u32::try_from(i).unwrap()
    };
    let mut triangles = vec![
        [0, 3, 2],
        [0, 2, 1],
        [4, 6, 7],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
        [0, 1, 5],
    ];
    // `4, 6, 7` is the top's other half; the rest of the top fans from corner 6.
    let top: Vec<u32> = [0.]
        .iter()
        .chain(top)
        .chain(&[30.])
        .map(|&x| at(x))
        .collect();
    triangles.extend(top.windows(2).map(|w| [6, w[0], w[1]]));
    let front: Vec<u32> = [0.]
        .iter()
        .chain(front)
        .chain(&[30.])
        .map(|&x| at(x))
        .collect();
    triangles.extend(front.windows(2).map(|w| [0, w[1], w[0]]));
    triangles.extend(strip.iter().map(|t| t.map(&mut at)));
    (positions, triangles)
}

/// The box's volume is 30 x 20 x 10 = 6000 mm3 and it has six faces however its edge is split.
/// In the first case the two middle slivers share the long side `6`-`24`, which no other
/// triangle runs (#38555).
#[test]
fn a_strip_split_at_different_points_on_each_side_closes() {
    type Case = (&'static [f64], &'static [f64], &'static [[f64; 3]]);
    let cases: [Case; 5] = [
        (
            &[6., 12.],
            &[18., 24.],
            &[
                [0., 18., 6.],
                [6., 18., 24.],
                [6., 24., 12.],
                [12., 24., 30.],
            ],
        ),
        (&[10.], &[20.], &[[0., 20., 10.], [10., 20., 30.]]),
        (
            &[8., 24.],
            &[16., 20.],
            &[
                [0., 16., 8.],
                [8., 16., 20.],
                [8., 20., 24.],
                [24., 20., 30.],
            ],
        ),
        (&[6.], &[], &[[0., 30., 6.]]),
        (
            &[5., 10., 15., 20.],
            &[],
            &[
                [0., 30., 5.],
                [5., 30., 10.],
                [10., 30., 15.],
                [15., 30., 20.],
            ],
        ),
    ];
    for (top, front, strip) in cases {
        let (positions, triangles) = box_with_split_edge(top, front, strip);
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &positions, &triangles, 0.05).unwrap();
        assert_eq!(result.body.face_list().len(), 6, "{top:?} {front:?}");
        assert_volume(&mut k, &mut { result.body }, 6000., 1e-6);
    }
}

/// A strip joins sides, it fills nothing: the box split at 10 and 20 with the top's facet over 10
/// to 30 missing stays open, though the strip runs along the gap. Open are that facet's sides to
/// corner 6, from 10 and from 30, and the front's stretches 10 to 20 and 20 to 30, which no other
/// facet with area runs: four edges.
#[test]
fn a_strip_beside_a_missing_facet_does_not_close_the_gap() {
    let strip = [[0., 20., 10.], [10., 20., 30.]];
    let (positions, mut triangles) = box_with_split_edge(&[10.], &[20.], &strip);
    let corner = |x: f64| {
        let p = Vec3::new(x, 0., 10.);
        u32::try_from(positions.iter().position(|q| *q == p).unwrap()).unwrap()
    };
    let missing = [6, corner(10.), corner(30.)];
    let before = triangles.len();
    triangles.retain(|t| *t != missing);
    assert_eq!(triangles.len(), before - 1);
    let mut k = Kernel::default();
    let error = reconstruct(&mut k, &positions, &triangles, 0.05).unwrap_err();
    assert!(
        matches!(
            error,
            SolidError::MeshTopology {
                open: 4,
                nonmanifold: 0,
                inconsistent: 0,
                ..
            }
        ),
        "{error}"
    );
}

/// A repaired mesh's strips are left as they are: the box whose strip closes above is refused for
/// its open edges, and one without a strip still converts.
#[test]
fn strips_left_open_refuse_the_mesh_for_its_open_edges() {
    let strip = [
        [0., 18., 6.],
        [6., 18., 24.],
        [6., 24., 12.],
        [12., 24., 30.],
    ];
    let (positions, triangles) = box_with_split_edge(&[6., 12.], &[18., 24.], &strip);
    let mut k = Kernel::default();
    let refused = reconstruct_leaving_strips_open(&mut k, &positions, &triangles, 0.05);
    assert!(
        matches!(
            refused,
            Err(ReconstructionError::Kernel(SolidError::MeshTopology {
                open: 1..,
                nonmanifold: 0,
                ..
            }))
        ),
        "{refused:?}"
    );
    let (positions, triangles) = box_with_split_edge(&[], &[], &[]);
    let made = reconstruct_leaving_strips_open(&mut k, &positions, &triangles, 0.05).unwrap();
    assert_eq!(made.body.face_list().len(), 6);
    assert_volume(&mut k, &mut { made.body }, 6000., 1e-6);
}

/// The same box with its corner at `x = 12` raised 1 mm: the triangles there have area, so they
/// are faces, not a strip. Moving a corner up 1 mm adds a third of the area, seen from above, of
/// the loop of its neighbours `(30, 20)`, `(6, 0)`, `(24, 0)`, `(30, 0)`, which is 240 mm2:
/// 80 mm3 more than the box.
#[test]
fn a_bent_edge_keeps_its_triangles() {
    let (mut positions, triangles) = box_with_split_edge(
        &[6., 12.],
        &[18., 24.],
        &[
            [0., 18., 6.],
            [6., 18., 24.],
            [6., 24., 12.],
            [12., 24., 30.],
        ],
    );
    let raised = Vec3::new(12., 0., 10.);
    for p in positions.iter_mut().filter(|p| **p == raised) {
        p.z = 11.;
    }
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &positions, &triangles, 0.05).unwrap();
    assert_volume(&mut k, &mut { result.body }, 6080., 1e-6);
}

/// A closed tetrahedron with a fin on one edge: two triangles on the same three corners, running
/// opposite ways. The fin adds no surface and no volume, so it is removed and the tetrahedron
/// converts. The same triangle given twice the same way is not a fin, and stays refused.
#[test]
fn a_fin_of_two_opposite_triangles_is_removed() {
    let positions = vec![
        Vec3::ZERO,
        Vec3::new(10., 0., 0.),
        Vec3::new(0., 10., 0.),
        Vec3::new(0., 0., 10.),
        Vec3::new(5., 3., 3.),
    ];
    let oriented = |mut t: [u32; 3]| {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        if (b - a)
            .cross(c - a)
            .dot((a + b + c) / 3. - Vec3::new(2.5, 2.5, 2.5))
            < 0.
        {
            t.swap(1, 2);
        }
        t
    };
    let tetrahedron = vec![
        oriented([0, 1, 2]),
        oriented([0, 1, 3]),
        oriented([0, 2, 3]),
        oriented([1, 2, 3]),
    ];
    let mut k = Kernel::default();
    let mut fin = tetrahedron.clone();
    fin.extend([[0, 1, 4], [1, 0, 4]]);
    let result = reconstruct(&mut k, &positions, &fin, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_list().len(), 4);
    assert_volume(&mut k, &mut { result.body }, 1000. / 6., 1e-7);
    let mut twice = tetrahedron;
    twice.extend([[0, 1, 4], [0, 1, 4]]);
    let error = reconstruct(&mut k, &positions, &twice, 0.05).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("closed and consistently oriented")
    );
}

/// The solid's faces, edges, vertices and loops.
fn topology_counts(body: &Brep) -> [usize; 4] {
    let loops = body
        .face_list()
        .iter()
        .map(|&id| body.face(id).unwrap().loops.len())
        .sum();
    [
        body.face_list().len(),
        body.edge_list().len(),
        body.vertex_list().len(),
        loops,
    ]
}

/// The triangles from each starting point on, forwards and backwards: a fold's two sides come in
/// either order, next to each other or apart.
fn triangle_orders(triangles: &[[u32; 3]]) -> Vec<Vec<[u32; 3]>> {
    let backwards: Vec<_> = triangles.iter().rev().copied().collect();
    (0..triangles.len())
        .flat_map(|first| {
            [triangles, &backwards].map(|order| {
                let mut order = order.to_vec();
                order.rotate_left(first);
                order
            })
        })
        .collect()
}

/// A pyramid on a concave quadrilateral, its base split along the outside diagonal: the 10 mm2
/// triangle lies on the 40 mm2 one and faces the other way. The two cancel to the concave
/// quadrilateral of 30 mm2, one face (#33613). With the four sides and the apex 6 mm above, that
/// is 5 faces on 8 edges and 5 vertices, and 30 * 6 / 3 = 60 mm3. With the fold's corner 1e-5 mm
/// in from the diagonal the base is 5 * (8 - 1e-5) mm2; its two sides apart were refused.
#[test]
fn a_fold_in_a_flat_face_cancels_to_the_area_that_is_left() {
    let triangles = [
        [0, 2, 3],
        [0, 1, 2],
        [1, 0, 4],
        [2, 1, 4],
        [3, 2, 4],
        [0, 3, 4],
    ];
    for corner in [2., 1e-5] {
        let positions = [
            Vec3::ZERO,
            Vec3::new(5., 8., 0.),
            Vec3::new(10., 0., 0.),
            Vec3::new(5., corner, 0.),
            Vec3::new(5., 4., 6.),
        ];
        for order in triangle_orders(&triangles) {
            let name = format!("corner at {corner}: {order:?}");
            let mut k = Kernel::default();
            let result = reconstruct(&mut k, &positions, &order, 0.05)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(result.kind, ReconstructionKind::Faceted, "{name}");
            assert_eq!(topology_counts(&result.body), [5, 8, 5, 5], "{name}");
            assert_eq!(regions_and_shells(&mut k, &result.body), (2, 2), "{name}");
            assert_volume(&mut k, &mut { result.body }, 10. * (8. - corner), 1e-7);
        }
    }
}

/// The pyramid of [`a_fold_in_a_flat_face_cancels_to_the_area_that_is_left`] about 1e9 mm from the
/// origin, where a product of two coordinates has a last digit of 64 or 128 mm2. At these places
/// such products, summed round the 30 mm2 that is left, lose its sign, though not that of the
/// triangles apart. It still converts to the same 5 faces.
#[test]
fn a_fold_far_from_the_origin_cancels_too() {
    let triangles = [
        [0, 2, 3],
        [0, 1, 2],
        [1, 0, 4],
        [2, 1, 4],
        [3, 2, 4],
        [0, 3, 4],
    ];
    for offset in [
        Vec3::new(533_456_978., -597_846_874., 0.),
        Vec3::new(925_953_215., 374_281_865., 0.),
        Vec3::new(-963_440_274., 640_909_627., 0.),
    ] {
        let positions = [
            Vec3::ZERO,
            Vec3::new(5., 8., 0.),
            Vec3::new(10., 0., 0.),
            Vec3::new(5., 2., 0.),
            Vec3::new(5., 4., 6.),
        ]
        .map(|p| p + offset);
        for order in triangle_orders(&triangles) {
            let name = format!("at {offset:?}: {order:?}");
            let mut k = Kernel::default();
            let result = reconstruct(&mut k, &positions, &order, 0.05)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(topology_counts(&result.body), [5, 8, 5, 5], "{name}");
        }
    }
}

/// A pyramid 6 mm high on a 10 mm square whose base is a fan about one point of its plane. The
/// fan's signed areas add up to the square wherever the point lies. Beside one side of the
/// square one triangle of the fan folds back, beside a corner two do, and what sticks out is
/// covered once each way. With the point inside the square nothing folds, and that fan converted
/// before too. The base is the square, in any position: 5 faces, 8 edges, 5 vertices, 200 mm3.
#[test]
fn a_flat_fan_about_a_point_outside_its_face_is_that_face() {
    for (x, y) in [(3., 4.), (4., -3.), (13., 14.)] {
        for (angle, offset) in [(0., Vec3::ZERO), (0.7, Vec3::new(20., -30., 40.))] {
            let mut mesh = TriMesh {
                positions: vec![
                    Vec3::ZERO,
                    Vec3::new(10., 0., 0.),
                    Vec3::new(10., 10., 0.),
                    Vec3::new(0., 10., 0.),
                    Vec3::new(5., 5., 6.),
                    Vec3::new(x, y, 0.),
                ],
                triangles: Vec::new(),
            };
            move_mesh(&mut mesh, angle, offset, false);
            for i in 0..4 {
                let j = (i + 1) % 4;
                mesh.triangles.extend([[j, i, 5], [i, j, 4]]);
            }
            for order in triangle_orders(&mesh.triangles) {
                let name = format!("({x}, {y}) turned {angle}: {order:?}");
                let mut k = Kernel::default();
                let result = reconstruct(&mut k, &mesh.positions, &order, 0.05)
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(result.kind, ReconstructionKind::Faceted, "{name}");
                assert_eq!(topology_counts(&result.body), [5, 8, 5, 5], "{name}");
                assert_eq!(regions_and_shells(&mut k, &result.body), (2, 2), "{name}");
                // About the point inside the square nothing folds.
                let folds = (x, y) != (3., 4.);
                assert_eq!(result.face_numbers.is_some(), folds, "{name}");
                assert_volume(&mut k, &mut { result.body }, 200., 1e-7);
            }
        }
    }
}

/// The pyramid with a pit in its base, 2 mm square and 1 mm deep, one side of the ring between
/// them a fan about a point over the pit. The fan's triangle on the pit's side folds back over
/// the pit, and the ring is one face with one hole: 9 faces, 16 edges, 10 vertices, 10 loops,
/// 200 - 2 * 2 * 1 / 3 mm3.
#[test]
fn a_fold_over_a_hole_keeps_the_hole() {
    let mut positions = Vec::new();
    for (lo, hi) in [(0., 10.), (4., 6.)] {
        positions.extend([
            Vec3::new(lo, lo, 0.),
            Vec3::new(hi, lo, 0.),
            Vec3::new(hi, hi, 0.),
            Vec3::new(lo, hi, 0.),
        ]);
    }
    positions.extend([
        Vec3::new(5., 5., 6.),
        Vec3::new(5., 5., 1.),
        Vec3::new(5., 4.5, 0.),
    ]);
    let (apex, pit, fan) = (8, 9, 10);
    // The ring's first side as a fan, counterclockwise seen from below.
    let mut triangles = vec![[1, 0, fan], [0, 4, fan], [4, 5, fan], [5, 1, fan]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        triangles.extend([[i, j, apex], [j + 4, i + 4, pit]]);
        if i > 0 {
            triangles.extend([[j, i, i + 4], [j, i + 4, j + 4]]);
        }
    }
    for order in triangle_orders(&triangles) {
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &positions, &order, 0.05)
            .unwrap_or_else(|e| panic!("{order:?}: {e}"));
        assert_eq!(result.kind, ReconstructionKind::Faceted, "{order:?}");
        assert_eq!(topology_counts(&result.body), [9, 16, 10, 10], "{order:?}");
        assert_eq!(
            regions_and_shells(&mut k, &result.body),
            (2, 2),
            "{order:?}"
        );
        assert_volume(&mut k, &mut { result.body }, 200. - 4. / 3., 1e-7);
    }
}

/// A cube with one edge chamfered 5e-6 mm across: the chamfer is a face of its own, thinner than
/// the kernel's tolerance, and its plane's box must still keep its opposite sides apart.
#[test]
fn a_face_thinner_than_the_kernel_tolerance_keeps_a_valid_plane() {
    let w = 5e-6;
    let p = |x, y, z| Vec3::new(x, y, z);
    let side = |x| {
        vec![
            p(x, 0., 0.),
            p(x, 10., 0.),
            p(x, 10., 10. - w),
            p(x, 10. - w, 10.),
            p(x, 0., 10.),
        ]
    };
    let faces = vec![
        vec![
            p(0., 0., 0.),
            p(10., 0., 0.),
            p(10., 10., 0.),
            p(0., 10., 0.),
        ],
        vec![
            p(0., 0., 10.),
            p(10., 0., 10.),
            p(10., 10. - w, 10.),
            p(0., 10. - w, 10.),
        ],
        vec![
            p(0., 0., 0.),
            p(10., 0., 0.),
            p(10., 0., 10.),
            p(0., 0., 10.),
        ],
        vec![
            p(0., 10., 0.),
            p(10., 10., 0.),
            p(10., 10., 10. - w),
            p(0., 10., 10. - w),
        ],
        vec![
            p(0., 10. - w, 10.),
            p(10., 10. - w, 10.),
            p(10., 10., 10. - w),
            p(0., 10., 10. - w),
        ],
        side(0.),
        side(10.),
    ];
    let mesh = polyhedron(&faces, p(5., 5., 5.));
    let mut k = Kernel::default();
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    let mut body = faceted::build(&mut k, &welded).unwrap().body;
    assert_eq!(body.face_list().len(), 7);
    // The cube less a prism 10 mm long on a right triangle with legs w.
    assert_volume(&mut k, &mut body, 1000. - 5. * w * w, 1e-9);
}

#[test]
fn faceted_cavities_and_disjoint_shells_retain_their_material() {
    let mut source = octahedron(10.);
    for (mut part, offset, cavity) in [
        (octahedron(2.), Vec3::ZERO, true),
        (octahedron(3.), Vec3::new(30., 0., 0.), false),
    ] {
        let n = source.positions.len() as u32;
        source
            .positions
            .extend(part.positions.iter().map(|p| *p + offset));
        if cavity {
            for t in &mut part.triangles {
                t.swap(1, 2);
            }
        }
        source
            .triangles
            .extend(part.triangles.iter().map(|t| t.map(|i| i + n)));
    }
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &source.positions, &source.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_volume(
        &mut k,
        &mut { result.body },
        4. / 3. * (1000. - 8. + 27.),
        1e-6,
    );
}

#[test]
fn partial_cylinders_do_not_depend_on_or_change_sweep_fixes() {
    let mesh = prism(&[&notch()], 5.);
    for enabled in [false, true] {
        let mut k = Kernel::default();
        k.fixes.linear_sweep_arc_is_cylinder = enabled;
        let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
        assert_eq!(result.kind, ReconstructionKind::Analytic);
        assert_eq!(cylinders(&result.body), 1);
        assert_eq!(k.fixes.linear_sweep_arc_is_cylinder, enabled);
        assert_volume(&mut k, &mut { result.body }, (240. - 8. * PI) * 5., 0.01);
    }
}

#[test]
fn an_analytic_cap_budget_keeps_the_original_closed_facets() {
    let outline = circular_points(Vec2::ZERO, 10., MAX_BOUNDARY + 1, 0.);
    let mesh = prism(&[&outline], 3.);
    assert!(mesh.triangles.len() < MAX_TRIANGLES);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert!(surface_kinds(&result.body).iter().all(|&s| s == "plane"));
}

#[test]
fn a_fitted_hole_that_crosses_a_near_wall_keeps_its_source_facets() {
    let outer = rectangle(-1., -1., 2., 2.);
    let hole = circular_points(Vec2::ZERO, 1.02, 12, 0.5);
    let mesh = prism(&[&outer, &hole], 3.);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_list().len(), 18);
    let expected = (4. - 6. * det::powi(1.02f64, 2) * det::sin(PI / 6.)) * 3.;
    assert_volume(&mut k, &mut { result.body }, expected, 1e-7);
}

#[test]
fn many_closed_components_are_not_an_analytic_component_budget_refusal() {
    let mut mesh = TriMesh::default();
    for i in 0..33 {
        let part = octahedron(1.);
        let offset = mesh.positions.len() as u32;
        mesh.positions.extend(
            part.positions
                .iter()
                .map(|p| *p + Vec3::new(f64::from(i) * 4., 0., 0.)),
        );
        mesh.triangles
            .extend(part.triangles.iter().map(|t| t.map(|j| j + offset)));
    }
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_list().len(), 33 * 8);
    assert_volume(&mut k, &mut { result.body }, 44., 1e-6);
}

#[test]
fn uncertain_or_invalid_analytic_loops_are_not_source_refusals() {
    let first = polygon(&rectangle(0., 0., 4., 4.));
    let touching = polygon(&rectangle(0., 1., 1., 1.));
    assert!(geometry::contains_loop(&first, &touching).is_none());
    assert!(
        !certify_nesting(
            &mut Kernel::default(),
            &[first.clone(), touching.clone()],
            &[first.clone(), touching.clone()],
            1e-6,
            6.
        )
        .unwrap()
    );
    assert!(
        nest_regions(
            &[first.clone(), touching.clone()],
            &[first.clone(), touching]
        )
        .unwrap()
        .is_none()
    );
    let other = polygon(&rectangle(6., 0., 2., 2.));
    let crossing = polygon(&[
        Vec2::new(0., 0.),
        Vec2::new(4., 4.),
        Vec2::new(0., 4.),
        Vec2::new(4., 0.),
    ]);
    assert!(
        !certify_nesting(
            &mut Kernel::default(),
            &[first, other.clone()],
            &[crossing, other],
            1e-6,
            10.
        )
        .unwrap()
    );
}

#[test]
fn uncertain_analytic_volume_keeps_cancellation_and_internal_errors_distinct() {
    let mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    let mut k = Kernel::default();
    let mut body = convert(&mut k, &mesh, 0.05).unwrap();
    let region = solidcore_kernel::topology::brep::regions(&body, None)
        .unwrap()
        .into_iter()
        .find(|&r| Some(r) != body.infinite_region())
        .unwrap();
    body.region_mut(region).unwrap().is_void = solidcore_kernel::error::SM_UNSURE;
    assert!(native::volume(&mut k, &mut body).unwrap().is_none());
    assert!(!native::is_valid(&mut k, &mut body).unwrap());
    let token = solidcore_kernel::kernel::CancelToken::new();
    token.cancel();
    k.set_cancel_token(token);
    assert!(
        native::volume(&mut k, &mut body)
            .unwrap_err()
            .is_cancelled()
    );
    assert!(
        native::is_valid(&mut k, &mut body)
            .unwrap_err()
            .is_cancelled()
    );
    k.clear_cancel_token();
    let unexpected = SolidError::boolean(
        "boolean::merge::p2::make_faceuse",
        solidcore_kernel::error::boolean::BooleanFailure::NoRadialEdgeUse,
    );
    let error = native::certificate::<()>(Err(unexpected)).unwrap_err();
    assert!(matches!(
        error.failure().map(|failure| &failure.reason),
        Some(solidcore_kernel::error::Reason::Boolean(
            solidcore_kernel::error::boolean::BooleanFailure::NoRadialEdgeUse
        ))
    ));
}

#[test]
fn representable_large_offsets_keep_the_source_geometry() {
    let mut mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    for p in &mut mesh.positions {
        p.x += 1_000_000_000.;
    }
    let mut k = Kernel::default();
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(welded.volume(), 1000.);
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.body.face_list().len(), 6);
    assert!(
        result
            .body
            .vertex_list()
            .iter()
            .all(|&v| result.body.vertex(v).unwrap().point.x >= 1_000_000_000.)
    );
}

/// Repeated F32 shoulder normals are one geometric constraint, not a new X direction
/// obtained by normalizing the small difference between two Z normals.
#[test]
fn nearparallel_shoulders_do_not_promote_normal_noise_to_a_constraint() {
    for sign in [-1., 1.] {
        let noisy = normalize(Vec3::Z * sign + Vec3::X * 1e-8).unwrap();
        for first in [Vec3::Z, -Vec3::Z] {
            let tangent = parts::shoulder_direction(Vec3::X, &[first, noisy], 10., 1e-6).unwrap();
            assert!(
                tangent.distance(Vec3::X) < 1e-14,
                "{first:?}, {noisy:?}: {tangent:?}"
            );
            let normal = parts::shoulder_direction(noisy, &[first], 10., 1e-6).unwrap();
            assert!(normal.distance(Vec3::Z * sign) < 1e-14, "{normal:?}");
            let same = parts::shoulder_direction(normal, &[first, noisy], 10., 1e-6).unwrap();
            assert!(same.distance(normal) < 1e-14);
        }
    }
    let oblique = normalize(Vec3::X + Vec3::Z).unwrap();
    assert!(
        parts::shoulder_direction(oblique, &[Vec3::Z], 10., 1e-6)
            .unwrap()
            .distance(oblique)
            < 1e-14
    );
    let normal = parts::shoulder_direction(Vec3::Z, &[Vec3::Z], 10., 1e-6).unwrap();
    assert!(normal.distance(Vec3::Z) < 1e-14);
}

/// Two independently sampled F32 shoulders use their shared cut-direction family
/// throughout recursive recovery, while all three walls remain certified cylinders.
#[test]
fn rotated_f32_parallel_shoulders_keep_their_analytic_contacts() {
    let n = 96usize;
    let mut mesh = TriMesh::default();
    for (radius, z, phase) in [
        (12., 0., 0.),
        (12., 4., 0.3),
        (10., 4., 0.7),
        (10., 7., 0.1),
        (8., 7., 0.8),
        (8., 10., 0.2),
    ] {
        for i in 0..n {
            let angle = (i as f64 + phase) * TAU / n as f64;
            mesh.positions.push(Vec3::new(
                f64::from((radius * det::cos(angle)) as f32),
                f64::from((radius * det::sin(angle)) as f32),
                z,
            ));
        }
    }
    for layer in 0..5 {
        for i in 0..n {
            let a = (layer * n + i) as u32;
            let b = (layer * n + (i + 1) % n) as u32;
            let c = ((layer + 1) * n + (i + 1) % n) as u32;
            let d = ((layer + 1) * n + i) as u32;
            mesh.triangles.extend([[a, b, c], [a, c, d]]);
        }
    }
    mesh.positions.extend([Vec3::ZERO, Vec3::new(0., 0., 10.)]);
    for i in 0..n {
        mesh.triangles
            .push([(6 * n) as u32, ((i + 1) % n) as u32, i as u32]);
        mesh.triangles.push([
            (6 * n + 1) as u32,
            (5 * n + i) as u32,
            (5 * n + (i + 1) % n) as u32,
        ]);
    }
    move_mesh(&mut mesh, 0.43, Vec3::new(13., -9., 7.), true);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Analytic);
    assert_eq!(cylinders(&result.body), 3);
    assert!(result.body.face_list().len() < 24);
    assert_volume(&mut k, &mut { result.body }, 1068. * PI, 0.04);
}

/// Add the surface patch bounded by `outlines` (an outline and its holes, in the patch's own 2D
/// coordinates) as its constrained triangulation, each node placed in 3D by `place`.
fn patch(mesh: &mut TriMesh, outlines: &[Vec<Vec2>], place: impl Fn(Vec2) -> Vec3) {
    let refs: Vec<&[Vec2]> = outlines.iter().map(Vec::as_slice).collect();
    let mut flat = TriMesh::default();
    cap_at(&mut flat, &refs, 0.);
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions
        .extend(flat.positions.iter().map(|p| place(Vec2::new(p.x, p.y))));
    mesh.triangles
        .extend(flat.triangles.iter().map(|t| t.map(|i| i + offset)));
}

/// tangency-labs/solidcore#3405: a block 60 long in X, `depth` in Y and `height` in Z, bored
/// through along X (diameter 10, axis at half the depth) and along Y (diameter 8, axis at
/// x = 30), from explicit triangles. Crossing, both axes are at half the height: the Y bore cuts
/// two openings into the X bore's wall, and each half of the Y bore runs from a face of the
/// block to one of them. Apart (40 deep and 30 high), the X bore is at z = 8 and the Y bore at
/// z = 22 (z 3 to 13 and 18 to 26). The X bore's wall is cut along X at 192 equal steps of
/// angle, and at the four angles where an opening comes to a point.
fn bored_block(crossing: bool, depth: f64, height: f64) -> TriMesh {
    let (big, small) = (5., 4.);
    let (x_axis_z, y_axis_z) = if crossing {
        (height / 2., height / 2.)
    } else {
        (8., 22.)
    };
    // A point of the X bore's wall from its length round the bore and its x.
    let on_x_bore = |p: Vec2| {
        let angle = p.x / big;
        Vec3::new(
            p.y,
            depth / 2. + big * det::cos(angle),
            x_axis_z + big * det::sin(angle),
        )
    };
    // Each angle round the X bore, with the half length along X of the opening there, if any.
    let mut angles: Vec<(f64, Option<f64>)> = (0..=192)
        .map(|i| {
            let angle = f64::from(i) * TAU / 192.;
            let across = big * det::sin(angle);
            let opening = (crossing && across.abs() < small)
                .then(|| (det::powi(small, 2) - det::powi(across, 2)).sqrt());
            (angle, opening)
        })
        .collect();
    if crossing {
        let tip = det::asin(small / big);
        angles.extend([tip, PI - tip, PI + tip, TAU - tip].map(|angle| (angle, Some(0.))));
        angles.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let mut mesh = TriMesh::default();
    for (&(a, at_a), &(b, at_b)) in angles.iter().zip(angles.iter().skip(1)) {
        let (a, b) = (a * big, b * big);
        if let (Some(wa), Some(wb)) = (at_a, at_b) {
            let low = [(a, 0.), (b, 0.), (b, 30. - wb), (a, 30. - wa)];
            let high = [(a, 30. + wa), (b, 30. + wb), (b, 60.), (a, 60.)];
            for piece in [low, high] {
                let outline = piece.map(|(s, x)| Vec2::new(s, x)).to_vec();
                patch(&mut mesh, &[outline], on_x_bore);
            }
        } else {
            // One side of the strip may end at the point of an opening.
            let point = |s: f64, opening: Option<f64>| opening.map(|_| Vec2::new(s, 30.));
            let mut outline = vec![Vec2::new(a, 0.), Vec2::new(b, 0.)];
            outline.extend(point(b, at_b));
            outline.extend([Vec2::new(b, 60.), Vec2::new(a, 60.)]);
            outline.extend(point(a, at_a));
            patch(&mut mesh, &[outline], on_x_bore);
        }
    }
    let ring: Vec<_> = angles
        .iter()
        .skip(1)
        .map(|&(angle, _)| angle * big)
        .collect();
    for x in [0., 60.] {
        let hole = ring
            .iter()
            .map(|&s| {
                let p = on_x_bore(Vec2::new(s, x));
                Vec2::new(p.y, p.z)
            })
            .collect();
        patch(
            &mut mesh,
            &[rectangle(0., 0., depth, height).to_vec(), hole],
            |p| Vec3::new(x, p.x, p.y),
        );
    }
    // The Y bore's walls, each from a rim to its end on the face y = 0 or y = depth.
    let mut walls = Vec::new();
    if crossing {
        for (near, end) in [(0., depth), (PI, 0.)] {
            let mut opening: Vec<_> = angles
                .iter()
                .skip(1)
                .filter_map(|&(angle, w)| {
                    let turn = (angle - near + PI).rem_euclid(TAU) - PI;
                    w.filter(|_| turn.abs() < FRAC_PI_2)
                        .map(|w| (turn, angle, w))
                })
                .collect();
            opening.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut rim: Vec<_> = opening
                .iter()
                .map(|&(_, angle, w)| on_x_bore(Vec2::new(angle * big, 30. - w)))
                .collect();
            rim.extend(
                opening
                    .iter()
                    .rev()
                    .filter(|&&(_, _, w)| w > 0.)
                    .map(|&(_, angle, w)| on_x_bore(Vec2::new(angle * big, 30. + w))),
            );
            walls.push((rim, end, None));
        }
    } else {
        let rim = circular_points(Vec2::new(30., y_axis_z), small, 96, 0.)
            .iter()
            .map(|p| Vec3::new(p.x, 0., p.y))
            .collect();
        walls.push((rim, depth, Some(0.)));
    }
    for (rim, end, start) in walls {
        let far: Vec<_> = rim.iter().map(|p| Vec3::new(p.x, end, p.z)).collect();
        let offset = u32::try_from(mesh.positions.len()).unwrap();
        let n = u32::try_from(rim.len()).unwrap();
        mesh.positions.extend(rim.iter().chain(&far));
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.triangles.extend([
                [offset + i, offset + j, offset + n + j],
                [offset + i, offset + n + j, offset + n + i],
            ]);
        }
        for y in std::iter::once(end).chain(start) {
            let hole = far.iter().map(|p| Vec2::new(p.x, p.z)).collect();
            patch(
                &mut mesh,
                &[rectangle(0., 0., 60., height).to_vec(), hole],
                |p| Vec3::new(p.x, y, p.y),
            );
        }
    }
    for z in [0., height] {
        patch(&mut mesh, &[rectangle(0., 0., 60., depth).to_vec()], |p| {
            Vec3::new(p.x, p.y, z)
        });
    }
    mesh
}

/// Round every coordinate to f32, as STL stores it.
fn to_f32(mesh: &mut TriMesh) {
    for p in &mut mesh.positions {
        *p = Vec3::new(
            f64::from(p.x as f32),
            f64::from(p.y as f32),
            f64::from(p.z as f32),
        );
    }
}

/// The f32 bound of the bored blocks' volume: f32 moves each vertex by at most
/// sqrt(3) * 60 * 2^-24 (a coordinate's half unit in the last place below 64), and a circle
/// fitted through three such vertices a third of the way round each other by at most three
/// times that. Over the solid's area, less than its six sides' and the two bores' walls, that
/// bounds the volume.
fn f32_volume_bound() -> f64 {
    let area = 2. * (60. * 40. + 60. * 30. + 40. * 30.) + PI * (10. * 60. + 8. * 40.);
    f32_circle_bound() * area
}

/// How far f32 moves a circle fitted to the bored blocks' vertices, as [`f32_volume_bound`]
/// derives it: three times sqrt(3) * 60 * 2^-24.
fn f32_circle_bound() -> f64 {
    3. * 3f64.sqrt() * 60. * f64::from(f32::EPSILON) / 2.
}

/// Each cylinder of `body` lies on one of `bores` (a point of its axis, the axis direction and
/// the radius), within `bound` along the 60 mm of the block, and each bore has one.
fn assert_bores(k: &Kernel, body: &Brep, bores: &[(Vec3, Vec3, f64)], bound: f64, what: &str) {
    let mut found = vec![false; bores.len()];
    for &id in body.face_list() {
        let surface = face::surface(body, id).unwrap().unwrap();
        if !matches!(surface.kind(), SurfaceKind::Cone(c) if c.is_cylinder()) {
            continue;
        }
        let domain = face::uv_domain(body, id).unwrap();
        let record = record_face(k, surface, &domain).unwrap();
        let solidcore_kernel::eval::Surface::Cylinder { frame, radius } = &record.surface else {
            panic!("{what}: {record:?}");
        };
        let [o, x, y] =
            [frame.origin, frame.x_axis, frame.y_axis].map(|v| Vec3::new(v[0], v[1], v[2]));
        let ends = [o, o + x.cross(y) * 60.];
        let bore = bores.iter().position(|&(point, direction, r)| {
            (radius - r).abs() <= bound
                && ends
                    .iter()
                    .all(|&p| (p - point).cross(direction).length() <= bound)
        });
        let Some(bore) = bore else {
            panic!("{what}: a cylinder off every bore: {:?}", record.surface);
        };
        found[bore] = true;
    }
    assert!(found.iter().all(|&f| f), "{what}: {found:?}");
}

/// The regions and shells of a body: a solid with one connected boundary and no cavity has two
/// regions (the solid and the space round it) and a shell on each side of its boundary.
fn regions_and_shells(k: &mut Kernel, body: &Brep) -> (usize, usize) {
    let regions = solidcore_kernel::topology::brep::regions(body, None)
        .unwrap()
        .len();
    let shells = solidcore_kernel::topology::brep::p1::shells(k, body, None)
        .unwrap()
        .len();
    (regions, shells)
}

/// The material two perpendicular cylinders of radii `big` and `small` share when their axes
/// meet: 8 times the integral over 0..small of sqrt(small² - t²) sqrt(big² - t²) dt. With
/// t = small sin(u) the integrand is smooth, and Simpson's rule on 2000 steps takes it.
fn crossing_cylinders_volume(big: f64, small: f64) -> f64 {
    let steps = 2000;
    let h = FRAC_PI_2 / f64::from(steps);
    let f = |u: f64| {
        det::powi(small, 2)
            * det::powi(det::cos(u), 2)
            * (det::powi(big, 2) - det::powi(small * det::sin(u), 2)).sqrt()
    };
    let sum: f64 = (0..=steps)
        .map(|i| {
            let weight = if i == 0 || i == steps {
                1.
            } else if i % 2 == 1 {
                4.
            } else {
                2.
            };
            weight * f(f64::from(i) * h)
        })
        .sum();
    8. * sum * h / 3.
}

fn planes(body: &Brep) -> usize {
    surface_kinds(body)
        .iter()
        .filter(|&&kind| kind == "plane")
        .count()
}

/// tangency-labs/solidcore#3405: a block bored through on two axes is an exact solid, each bore
/// one cylinder and each side one plane, as a block bored on one axis is. Every solid here has
/// one boundary: two regions and two shells. Apart, it has the block's 12 edges and 8 corners,
/// and each bore its two end circles and one seam with their two vertices: 18 edges, 12
/// vertices. Crossing, the Y bore is two faces, one each side of the X bore, and each has its
/// end circle, its seam (a tool's seam starts on top, z = 19, clear of the X bore's top seam on
/// z = 20) and the closed curve where it meets the X bore, one vertex on each: 12 + 3 + 6 = 21
/// edges, 8 + 2 + 4 = 14 vertices. With 15 loops (the planes' 10, the X bore's outline and two
/// openings, one per Y half) that is V - E + F - (L - F) = 14 - 21 + 9 - 6 = -4 = 2 (1 - 3),
/// genus 3, as a cross of tunnels with four mouths has.
#[test]
fn a_block_bored_on_two_axes_gets_exact_cylinders_and_planes() {
    let block = 60. * 40. * 30.;
    let bores = PI * 25. * 60. + PI * 16. * 40.;
    for (crossing, f32_input) in [(false, false), (true, false), (true, true)] {
        let mut mesh = bored_block(crossing, 40., 30.);
        if f32_input {
            to_f32(&mut mesh);
        }
        let what = format!("crossing={crossing} f32={f32_input}");
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
        assert_eq!(result.kind, ReconstructionKind::Analytic, "{what}");
        let mut body = result.body;
        let (bore_faces, edges, vertices, expected) = if crossing {
            (3, 21, 14, block - bores + crossing_cylinders_volume(5., 4.))
        } else {
            (2, 12 + 2 * 3, 8 + 2 * 2, block - bores)
        };
        assert_eq!(planes(&body), 6, "{what}: {:?}", surface_kinds(&body));
        assert_eq!(
            cylinders(&body),
            bore_faces,
            "{what}: {:?}",
            surface_kinds(&body)
        );
        assert_eq!(body.face_list().len(), 6 + bore_faces, "{what}");
        assert_eq!(body.edge_list().len(), edges, "{what}");
        assert_eq!(body.vertex_list().len(), vertices, "{what}");
        assert_eq!(regions_and_shells(&mut k, &body), (2, 2), "{what}");
        let bound = if f32_input { f32_volume_bound() } else { 1e-6 };
        assert_volume(&mut k, &mut body, expected, bound);
        let (x_z, y_z) = if crossing { (15., 15.) } else { (8., 22.) };
        let bores = [
            (Vec3::new(0., 20., x_z), Vec3::X, 5.),
            (Vec3::new(30., 0., y_z), Vec3::Y, 4.),
        ];
        let bound = if f32_input { f32_circle_bound() } else { 1e-9 };
        assert_bores(&k, &body, &bores, bound, &what);
    }
}

/// tangency-labs/solidcore#3405: the same 60 x 40 x 30 block bored along X (diameter 10, axis
/// y = 20, z = 15) and along Z (diameter 8, axis x = 30, y = 20): the crossing block 30 deep and
/// 40 high, turned so its Y bore runs along Z. The Z extrusion comes first (its caps have the
/// largest area), and its bore keeps the seam its fitted circle starts with, on x = 34, y = 20.
/// The X tool's seam runs on top of the X bore, y = 20, z = 20, and both pass through
/// (34, 20, 20), a point of the curve where the bores meet; rounded to f32 they miss each other
/// there by about 1e-7, far inside the kernel's tolerance, so they meet in one vertex either way.
/// The solid has the block's 12 edges and 8 corners; four end circles, each with its seam's
/// vertex; the Z bore's seam in two pieces, one each side of the X bore, ending on (34, 20, 10)
/// and (34, 20, 20); the X bore's seam in two pieces, ending on (26, 20, 20) and (34, 20, 20);
/// and the two curves where the bores meet, the upper split by those two vertices:
/// 12 + 4 + 2 + 2 + 3 = 23 edges and 8 + 4 + 3 = 15 vertices. With 14 loops (the planes' 10,
/// the X bore's outline, which runs through the upper opening, and its lower opening, one per
/// Z half) V - E + F - (L - F) = 15 - 23 + 9 - 5 = -4, genus 3 as in the X and Y crossing.
#[test]
fn a_block_bored_along_x_and_z_gets_exact_cylinders_and_planes() {
    let block = 60. * 40. * 30.;
    let bores = PI * 25. * 60. + PI * 16. * 30.;
    for f32_input in [false, true] {
        let mut mesh = bored_block(true, 30., 40.);
        for p in &mut mesh.positions {
            *p = Vec3::new(p.x, p.z, p.y);
        }
        if f32_input {
            to_f32(&mut mesh);
        }
        let what = format!("f32={f32_input}");
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
        assert_eq!(result.kind, ReconstructionKind::Analytic, "{what}");
        let mut body = result.body;
        assert_eq!(planes(&body), 6, "{what}: {:?}", surface_kinds(&body));
        assert_eq!(cylinders(&body), 3, "{what}: {:?}", surface_kinds(&body));
        assert_eq!(body.face_list().len(), 9, "{what}");
        assert_eq!(body.edge_list().len(), 23, "{what}");
        assert_eq!(body.vertex_list().len(), 15, "{what}");
        assert_eq!(regions_and_shells(&mut k, &body), (2, 2), "{what}");
        let expected = block - bores + crossing_cylinders_volume(5., 4.);
        let bound = if f32_input { f32_volume_bound() } else { 1e-6 };
        assert_volume(&mut k, &mut body, expected, bound);
        let bores = [
            (Vec3::new(0., 20., 15.), Vec3::X, 5.),
            (Vec3::new(30., 20., 0.), Vec3::Z, 4.),
        ];
        let bound = if f32_input { f32_circle_bound() } else { 1e-9 };
        assert_bores(&k, &body, &bores, bound, &what);
    }
}

/// A kernel failure status building the intersection keeps the source's facets rather than
/// refusing a mesh the conversion took before (the B-rep Boolean's `NoRadialEdgeUse`, which the
/// X and Y bores of the tests met before the tool seams were turned), while an unported call or
/// a stop the caller asked for stays an error.
#[test]
fn a_kernel_failure_building_a_crossed_solid_keeps_the_facets_and_cancellation_stops() {
    let failure = SolidError::boolean(
        "boolean::merge::p2::make_faceuse",
        solidcore_kernel::error::boolean::BooleanFailure::NoRadialEdgeUse,
    );
    assert!(matches!(
        crossed::refusal(Err(failure)),
        Ok(Err(crossed::Refused::Failed(error))) if matches!(
            error.failure().map(|failure| &failure.reason),
            Some(solidcore_kernel::error::Reason::Boolean(
                solidcore_kernel::error::boolean::BooleanFailure::NoRadialEdgeUse
            ))
        )
    ));
    assert!(matches!(
        crossed::refusal(Ok(None)),
        Ok(Err(crossed::Refused::NotAnIntersection))
    ));
    // An unported call stands for no failure status: it stays an error.
    let unported = SolidError::unported("SmBrep::Unknown", "boolean.merge");
    assert!(crossed::refusal(Err(unported)).is_err());
    let block = bored_block(true, 40., 30.);
    let mesh = weld(&block.positions, &block.triangles, 0.05).unwrap();
    let mut k = Kernel::default();
    let token = solidcore_kernel::kernel::CancelToken::new();
    token.cancel();
    k.set_cancel_token(token);
    assert!(
        crossed::reconstruct(&mut k, &mesh, 0.05)
            .unwrap_err()
            .is_cancelled()
    );
}

/// tangency-labs/solidcore#3405: a 60 x 40 x 30 block bored along Y (diameter 8, axis x = 30,
/// z = 15) with a groove along X in its top: straight sides at y = 19 and y = 21 from z = 30
/// down to 29 and a round bottom of radius 1 about y = 20, z = 29. The block is the extrusion of
/// its bored Y section (which comes first, its caps having the larger area) cut by the X
/// extrusion of its grooved section, which has no hole, so the solid built from them would fill
/// the groove. The groove's 60 x (2 + pi / 2), about 214 mm3, is less than the source's area
/// times the tolerance (over 10000 mm2 times 0.05), so the volume certificate alone would take
/// that solid; the groove's triangles lie on no cap or wall it is built from, so the source
/// keeps its facets.
#[test]
fn a_groove_across_a_bored_block_keeps_its_facets() {
    // The groove's round bottom from y = 21 down round to y = 19, in 32 steps.
    let bottom: Vec<Vec2> = (0..=32)
        .map(|i| {
            let angle = -PI * f64::from(i) / 32.;
            Vec2::new(20. + det::cos(angle), 29. + det::sin(angle))
        })
        .collect();
    let groove: Vec<Vec2> = std::iter::once(Vec2::new(21., 30.))
        .chain(bottom)
        .chain(std::iter::once(Vec2::new(19., 30.)))
        .collect();
    let mut section = vec![Vec2::new(0., 0.), Vec2::new(40., 0.), Vec2::new(40., 30.)];
    section.extend(groove.iter().copied());
    section.push(Vec2::new(0., 30.));
    let mut mesh = TriMesh::default();
    for x in [0., 60.] {
        patch(&mut mesh, &[section.clone()], |p| Vec3::new(x, p.x, p.y));
    }
    // The groove's sides and bottom: strips along X between consecutive section points.
    for (a, b) in groove.iter().zip(groove.iter().skip(1)) {
        let offset = u32::try_from(mesh.positions.len()).unwrap();
        mesh.positions.extend(
            [(*a, 0.), (*b, 0.), (*b, 60.), (*a, 60.)].map(|(p, x)| Vec3::new(x, p.x, p.y)),
        );
        mesh.triangles.extend([
            [offset, offset + 1, offset + 2],
            [offset, offset + 2, offset + 3],
        ]);
    }
    for (y, depth) in [(0., 19.), (21., 19.)] {
        patch(&mut mesh, &[rectangle(0., y, 60., depth).to_vec()], |p| {
            Vec3::new(p.x, p.y, 30.)
        });
    }
    patch(&mut mesh, &[rectangle(0., 0., 60., 40.).to_vec()], |p| {
        Vec3::new(p.x, p.y, 0.)
    });
    // The Y bore's wall and the faces y = 0 and y = 40 it opens on.
    let rim = circular_points(Vec2::new(30., 15.), 4., 96, 0.);
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    let n = u32::try_from(rim.len()).unwrap();
    for y in [0., 40.] {
        mesh.positions
            .extend(rim.iter().map(|p| Vec3::new(p.x, y, p.y)));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.triangles.extend([
            [offset + i, offset + j, offset + n + j],
            [offset + i, offset + n + j, offset + n + i],
        ]);
    }
    for y in [0., 40.] {
        patch(
            &mut mesh,
            &[rectangle(0., 0., 60., 30.).to_vec(), rim.clone()],
            |p| Vec3::new(p.x, y, p.y),
        );
    }
    let mut k = Kernel::default();
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    // Both extrusions are read, so what refuses the solid is the triangles' certificate.
    for axis in [Vec3::X, Vec3::Y] {
        assert!(
            super::prism(&mut k, &welded, axis, 0.05, Sides::Any)
                .unwrap()
                .is_some()
        );
    }
    let refused = crossed::reconstruct(&mut k, &welded, 0.05).unwrap();
    assert!(
        matches!(refused, Err(crossed::Refused::NotAnIntersection)),
        "{refused:?}"
    );
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    let source = welded.volume();
    assert_volume(&mut k, &mut { result.body }, source, source * 1e-8);
}

/// The crossed step takes a first outline that turns one way once round, and holes that are one
/// circle each: for those its tests that a triangle lies in the built solid are exact.
#[test]
fn a_crossed_solid_takes_convex_outlines_and_round_holes_only() {
    let loop_of = |points: &[(f64, f64)]| Loop2 {
        segs: points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&(ax, ay), &(bx, by))| Seg2::Line {
                a: Vec2::new(ax, ay),
                b: Vec2::new(bx, by),
            })
            .collect(),
    };
    let straight = 1e-9;
    let square = [(0., 0.), (2., 0.), (2., 2.), (0., 2.)];
    assert!(crossed::convex(&loop_of(&square), straight));
    let backwards: Vec<_> = square.iter().rev().copied().collect();
    assert!(crossed::convex(&loop_of(&backwards), straight));
    // An L: one corner turns the other way.
    let l = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)];
    assert!(!crossed::convex(&loop_of(&l), straight));
    // A spike turns back on itself; a pentagram turns one way twice round.
    let spike = [(0., 0.), (2., 0.), (3., 0.), (2., 0.), (2., 2.), (0., 2.)];
    assert!(!crossed::convex(&loop_of(&spike), straight));
    let star: Vec<_> = (0..5)
        .map(|i| {
            let angle = f64::from(i) * 2. * TAU / 5.;
            (det::cos(angle), det::sin(angle))
        })
        .collect();
    assert!(!crossed::convex(&loop_of(&star), straight));
    // A slot: two lines and two half circles, bulging out, or turned in at its ends.
    for (sweep, convex) in [(PI, true), (-PI, false)] {
        let slot = Loop2 {
            segs: vec![
                Seg2::Line {
                    a: Vec2::new(0., 0.),
                    b: Vec2::new(2., 0.),
                },
                Seg2::Arc {
                    center: Vec2::new(2., 1.),
                    radius: 1.,
                    start: -FRAC_PI_2,
                    sweep,
                },
                Seg2::Line {
                    a: Vec2::new(2., 2.),
                    b: Vec2::new(0., 2.),
                },
                Seg2::Arc {
                    center: Vec2::new(0., 1.),
                    radius: 1.,
                    start: FRAC_PI_2,
                    sweep,
                },
            ],
        };
        assert_eq!(crossed::convex(&slot, straight), convex, "{sweep}");
    }
    let circle = Seg2::Arc {
        center: Vec2::new(1., 2.),
        radius: 3.,
        start: 0.,
        sweep: TAU,
    };
    assert_eq!(
        crossed::circle(&Loop2 { segs: vec![circle] }),
        Some((Vec2::new(1., 2.), 3.))
    );
    let halves = [0., PI].map(|start| Seg2::Arc {
        center: Vec2::new(1., 2.),
        radius: 3.,
        start,
        sweep: PI,
    });
    assert_eq!(
        crossed::circle(&Loop2 {
            segs: halves.to_vec()
        }),
        None
    );
    assert_eq!(crossed::circle(&loop_of(&square)), None);
}

/// A 60 x 40 x 30 block with two bores along X (diameter 10, axes y = 13 and y = 27 at z = 15)
/// and one along Y (diameter 6, axis x = 30, z = 15) that runs from the face y = 0 into the
/// first and from the second out to y = 40, but not through the web between them: the first
/// bore's wall facing y = 40 and the second's facing y = 0 are whole. Each X bore's wall is cut
/// along X at 192 equal steps of angle, and at the two angles where its opening comes to a point.
fn webbed_block() -> TriMesh {
    let (big, small, axis_z) = (5., 3., 15.);
    let mut mesh = TriMesh::default();
    let mut rings = Vec::new();
    let mut walls = Vec::new();
    for (centre, near, end) in [(13., PI, 0.), (27., 0., 40.)] {
        let on_bore = |p: Vec2| {
            let angle = p.x / big;
            Vec3::new(
                p.y,
                centre + big * det::cos(angle),
                axis_z + big * det::sin(angle),
            )
        };
        // The turn from the side the opening faces, within half a turn either way.
        let turn = |angle: f64| (angle - near + PI).rem_euclid(TAU) - PI;
        let mut angles: Vec<(f64, Option<f64>)> = (0..=192)
            .map(|i| {
                let angle = f64::from(i) * TAU / 192.;
                let across = big * det::sin(angle);
                let opening = (turn(angle).abs() < FRAC_PI_2 && across.abs() < small)
                    .then(|| (det::powi(small, 2) - det::powi(across, 2)).sqrt());
                (angle, opening)
            })
            .collect();
        let tip = det::asin(small / big);
        angles.extend([near - tip, near + tip].map(|angle| (angle.rem_euclid(TAU), Some(0.))));
        angles.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (&(a, at_a), &(b, at_b)) in angles.iter().zip(angles.iter().skip(1)) {
            let (a, b) = (a * big, b * big);
            if let (Some(wa), Some(wb)) = (at_a, at_b) {
                let low = [(a, 0.), (b, 0.), (b, 30. - wb), (a, 30. - wa)];
                let high = [(a, 30. + wa), (b, 30. + wb), (b, 60.), (a, 60.)];
                for piece in [low, high] {
                    let outline = piece.map(|(s, x)| Vec2::new(s, x)).to_vec();
                    patch(&mut mesh, &[outline], on_bore);
                }
            } else {
                let point = |s: f64, opening: Option<f64>| opening.map(|_| Vec2::new(s, 30.));
                let mut outline = vec![Vec2::new(a, 0.), Vec2::new(b, 0.)];
                outline.extend(point(b, at_b));
                outline.extend([Vec2::new(b, 60.), Vec2::new(a, 60.)]);
                outline.extend(point(a, at_a));
                patch(&mut mesh, &[outline], on_bore);
            }
        }
        rings.push(
            angles
                .iter()
                .skip(1)
                .map(|&(angle, _)| angle * big)
                .collect::<Vec<_>>(),
        );
        let mut opening: Vec<_> = angles
            .iter()
            .skip(1)
            .filter_map(|&(angle, w)| {
                w.filter(|_| turn(angle).abs() < FRAC_PI_2)
                    .map(|w| (turn(angle), angle, w))
            })
            .collect();
        opening.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut rim: Vec<_> = opening
            .iter()
            .map(|&(_, angle, w)| on_bore(Vec2::new(angle * big, 30. - w)))
            .collect();
        rim.extend(
            opening
                .iter()
                .rev()
                .filter(|&&(_, _, w)| w > 0.)
                .map(|&(_, angle, w)| on_bore(Vec2::new(angle * big, 30. + w))),
        );
        walls.push((rim, end));
    }
    for x in [0., 60.] {
        let mut outlines = vec![rectangle(0., 0., 40., 30.).to_vec()];
        for (ring, centre) in rings.iter().zip([13., 27.]) {
            outlines.push(
                ring.iter()
                    .map(|&s| {
                        let angle = s / big;
                        Vec2::new(
                            centre + big * det::cos(angle),
                            axis_z + big * det::sin(angle),
                        )
                    })
                    .collect(),
            );
        }
        patch(&mut mesh, &outlines, |p| Vec3::new(x, p.x, p.y));
    }
    for (rim, end) in walls {
        let far: Vec<_> = rim.iter().map(|p| Vec3::new(p.x, end, p.z)).collect();
        let offset = u32::try_from(mesh.positions.len()).unwrap();
        let n = u32::try_from(rim.len()).unwrap();
        mesh.positions.extend(rim.iter().chain(&far));
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.triangles.extend([
                [offset + i, offset + j, offset + n + j],
                [offset + i, offset + n + j, offset + n + i],
            ]);
        }
        let hole = far.iter().map(|p| Vec2::new(p.x, p.z)).collect();
        patch(
            &mut mesh,
            &[rectangle(0., 0., 60., 30.).to_vec(), hole],
            |p| Vec3::new(p.x, end, p.y),
        );
    }
    for z in [0., 30.] {
        patch(&mut mesh, &[rectangle(0., 0., 60., 40.).to_vec()], |p| {
            Vec3::new(p.x, p.y, z)
        });
    }
    mesh
}

/// The block of [`webbed_block`] is no intersection of extrusions: its Y section has the bore
/// through, so the extrusions' intersection has no web. The web is the Y bore's disk (radius 3)
/// times the gap between the X bores' walls, 14 - 2 sqrt(25 - t²) at height t from their axes:
/// 14 · 9π less [`crossing_cylinders_volume`]`(5, 3)`, about 130 mm3, less than the source's
/// area times the tolerance (over 10000 mm2 times 0.05), so the volume certificate alone would
/// take the solid without it. Every source vertex lies inside every extrusion and every
/// triangle on one's cap or wall, but the walls over the web run through the Y bore's hole, so
/// the source keeps its facets.
#[test]
fn a_web_across_a_bore_between_two_others_keeps_its_facets() {
    let web = 14. * 9. * PI - crossing_cylinders_volume(5., 3.);
    let mesh = webbed_block();
    let mut k = Kernel::default();
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    let area: f64 = welded
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| welded.positions[i as usize]);
            (b - a).cross(c - a).length() * 0.5
        })
        .sum();
    assert!(web > 100. && web < area * 0.05, "{web} of {area}");
    // Every extrusion is read, so what refuses the solid is the triangles' certificate.
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        assert!(
            super::prism(&mut k, &welded, axis, 0.05, Sides::Any)
                .unwrap()
                .is_some()
        );
    }
    let mut refused = crossed::reconstruct(&mut k, &welded, 0.05).unwrap();
    let built = match &mut refused {
        Ok(body) => native::volume(&mut k, body).unwrap(),
        Err(_) => None,
    };
    assert!(
        matches!(refused, Err(crossed::Refused::NotAnIntersection)),
        "{:?}, built volume {built:?} of the source's {}",
        refused.as_ref().err(),
        welded.volume()
    );
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    let source = welded.volume();
    assert_volume(&mut k, &mut { result.body }, source, source * 1e-8);
}

/// #23180: a dense source tessellation must not use up the analytic fitting budget. Splitting
/// keeps the six planes and the 10 x 20 x 30 box's exact volume.
#[test]
fn a_65496_triangle_mesh_converts_with_the_source_facets() {
    let mut mesh = prism(&[&rectangle(0., 0., 10., 20.)], 30.);
    for _ in 0..6 {
        let source = std::mem::take(&mut mesh.triangles);
        for [a, b, c] in source {
            let first = mesh.positions.len() as u32;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                mesh.positions
                    .push((mesh.positions[u as usize] + mesh.positions[v as usize]) * 0.5);
            }
            let (ab, bc, ca) = (first, first + 1, first + 2);
            mesh.triangles
                .extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
        }
    }
    assert_eq!(mesh.triangles.len(), 49152);
    let source = std::mem::take(&mut mesh.triangles);
    for (i, [a, b, c]) in source.into_iter().enumerate() {
        if i < 8172 {
            let center = mesh.positions.len() as u32;
            mesh.positions.push(
                (mesh.positions[a as usize]
                    + mesh.positions[b as usize]
                    + mesh.positions[c as usize])
                    / 3.,
            );
            mesh.triangles
                .extend([[a, b, center], [b, c, center], [c, a, center]]);
        } else {
            mesh.triangles.push([a, b, c]);
        }
    }
    assert_eq!(mesh.triangles.len(), 65496);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_list().len(), 6);
    assert_volume(&mut k, &mut { result.body }, 6000., 1e-6);

    // The larger budget still needs a closed source, checked before any facet is built.
    mesh.triangles.pop();
    let error = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05)
        .unwrap_err()
        .to_string();
    assert!(error.contains("mesh must be closed"), "{error}");
}

/// A 10 mm cube whose top holds a thin diamond A B C D, split on its 6 mm diagonal A-C into two
/// needles that share A-C, with B and D `h` off it on either side.
fn cube_with_needle_diamond(h: f64) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let positions = vec![
        Vec3::ZERO,
        Vec3::new(10., 0., 0.),
        Vec3::new(10., 10., 0.),
        Vec3::new(0., 10., 0.),
        Vec3::new(0., 0., 10.),
        Vec3::new(10., 0., 10.),
        Vec3::new(10., 10., 10.),
        Vec3::new(0., 10., 10.),
        Vec3::new(2., 5., 10.),
        Vec3::new(4., 5. + h, 10.),
        Vec3::new(8., 5., 10.),
        Vec3::new(6., 5. - h, 10.),
    ];
    // Every triangle runs counterclockwise seen from outside.
    let (a, b, c, d) = (8, 9, 10, 11);
    let top = [
        [4, a, 7],
        [4, 5, d],
        [4, d, a],
        [5, 6, c],
        [5, c, d],
        [7, a, b],
        [7, b, 6],
        [6, b, c],
        [a, c, b],
        [a, d, c],
    ];
    let triangles = CUBE_SIDES.into_iter().chain(top).collect();
    (positions, triangles)
}

/// The bottom and four walls of the 10 mm cube on corners 0 to 7, counterclockwise seen from outside.
const CUBE_SIDES: [[u32; 3]; 10] = [
    [0, 2, 1],
    [0, 3, 2],
    [0, 1, 5],
    [0, 5, 4],
    [1, 2, 6],
    [1, 6, 5],
    [2, 3, 7],
    [2, 7, 6],
    [3, 0, 4],
    [3, 4, 7],
];

/// The 10 mm cube's eight corners and `extra` points after them; its sides, less `without`; and `faces`.
fn cube_with(
    extra: &[Vec3],
    without: &[[u32; 3]],
    faces: &[[u32; 3]],
) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut positions = vec![
        Vec3::ZERO,
        Vec3::new(10., 0., 0.),
        Vec3::new(10., 10., 0.),
        Vec3::new(0., 10., 0.),
        Vec3::new(0., 0., 10.),
        Vec3::new(10., 0., 10.),
        Vec3::new(10., 10., 10.),
        Vec3::new(0., 10., 10.),
    ];
    positions.extend_from_slice(extra);
    (
        positions,
        CUBE_SIDES
            .iter()
            .filter(|t| !without.contains(t))
            .chain(faces)
            .copied()
            .collect(),
    )
}

/// A source with a needle left over on sides the kept triangles already close, and that needle:
/// a stray needle, a fin pair, a needle given twice and a stray needle on a split side. Each
/// failed while every leftover needle was kept.
type NeedleCase = (
    &'static str,
    Vec3,
    &'static [[u32; 3]],
    &'static [[u32; 3]],
    &'static [[u32; 3]],
);

fn needles_on_closed_sides() -> [NeedleCase; 4] {
    // P is 1e-7 off the top's diagonal 4-6; b is 7e-7 off it; M is 5e-7 above the top edge 4-5.
    let p = Vec3::new(5., 5. + 1e-7, 10.);
    let b = Vec3::new(5. - 5e-7, 5. + 5e-7, 10.);
    let m = Vec3::new(5., 0., 10. + 5e-7);
    [
        (
            "a stray needle",
            p,
            &[],
            &[[4, 5, 6], [4, 6, 7], [4, 6, 8]],
            &[[4, 6, 8]],
        ),
        (
            "a fin pair of needles",
            p,
            &[],
            &[[4, 5, 6], [4, 6, 7], [4, 6, 8], [6, 4, 8]],
            &[[4, 6, 8], [6, 4, 8]],
        ),
        // The first copy splits [4, 5, 6] on 4-6; the second finds no triangle left there.
        (
            "a needle given twice",
            b,
            &[],
            &[[4, 5, 6], [4, 8, 7], [8, 6, 7], [4, 6, 8], [4, 6, 8]],
            &[[4, 6, 8]],
        ),
        // The top and the front wall already run 4-5 through M.
        (
            "a stray needle on a split side",
            m,
            &[[0, 5, 4]],
            &[
                [0, 5, 8],
                [0, 8, 4],
                [4, 8, 6],
                [8, 5, 6],
                [4, 6, 7],
                [4, 5, 8],
            ],
            &[[4, 5, 8]],
        ),
    ]
}

/// A needle left over on sides the kept triangles already close is dropped, as it was before
/// needles were kept: the cube converts.
#[test]
fn needles_on_closed_sides_are_dropped() {
    for (name, point, without, faces, _) in needles_on_closed_sides() {
        let (positions, triangles) = cube_with(&[point], without, faces);
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &positions, &triangles, 0.05)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(result.body.face_list().len(), 6, "{name}");
        assert_volume(&mut k, &mut { result.body }, 1000., 1e-7);
    }
}

/// Where the kept triangles close the mesh without the leftover needles, keeping needles changes
/// nothing: the source welds to exactly the mesh it welds to without them, as before #26884.
/// Every case here failed on #26884's code, which kept each leftover needle.
#[test]
fn leftover_needles_change_nothing_where_the_mesh_closes_without_them() {
    for (name, point, without, faces, leftover) in needles_on_closed_sides() {
        let (positions, triangles) = cube_with(&[point], without, faces);
        let mut bare = triangles.clone();
        for needle in leftover {
            let i = bare
                .iter()
                .rposition(|t| t == needle)
                .unwrap_or_else(|| panic!("{name}: {needle:?}"));
            bare.remove(i);
        }
        let with = weld(&positions, &triangles, 0.05).unwrap_or_else(|e| panic!("{name}: {e}"));
        let without = weld(&positions, &bare, 0.05).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(with.positions, without.positions, "{name}");
        assert_eq!(with.triangles, without.triangles, "{name}");
    }
}

/// A group of leftover needles is kept only when every side it touches had at most one kept
/// triangle, ends with exactly two, and at least one side had one; otherwise the whole group is
/// dropped. Each case fails one clause. Corners a b c d e are 0 to 4; the diamond's needles share
/// a-c, and a kept triangle runs each of its four outer sides.
/// A case of [`a_needle_group_is_kept_only_where_it_closes_the_mesh`]: its name, then its edge
/// counts and two triangle lists, as the test reads them.
type NeedleGroupCase<'a> = (
    &'a str,
    &'a [((u32, u32), usize)],
    &'a [[u32; 3]],
    &'a [[u32; 3]],
);

#[test]
fn a_needle_group_is_kept_only_where_it_closes_the_mesh() {
    let (a, b, c, d, e) = (0, 1, 2, 3, 4);
    let diamond = [[a, c, b], [a, d, c]];
    let outer = [((a, b), 1), ((b, c), 1), ((a, d), 1), ((c, d), 1)];
    let tetrahedron = [[a, b, c], [a, d, b], [b, d, c], [a, c, d]];
    let cases: [NeedleGroupCase; 7] = [
        (
            "the diamond closes its four outer sides",
            &outer,
            &diamond,
            &diamond,
        ),
        (
            "one needle leaves its long side with one use",
            &outer,
            &diamond[..1],
            &[],
        ),
        // `resolve_slivers` never leaves this state (a needle waits only while its long side has
        // 0 or 2+ users), but the rule must still hold for it.
        (
            "a kept triangle on the long side makes three uses",
            &[
                ((a, b), 1),
                ((b, c), 1),
                ((a, d), 1),
                ((c, d), 1),
                ((a, c), 1),
            ],
            &diamond,
            &[],
        ),
        (
            "a side with two kept triangles is already closed",
            &[((a, b), 1), ((b, c), 2), ((a, d), 1), ((c, d), 1)],
            &diamond,
            &[],
        ),
        (
            "needles that close only each other touch no kept triangle",
            &[],
            &tetrahedron,
            &[],
        ),
        (
            "a stray needle on the diamond's long side drops the whole group",
            &[
                ((a, b), 1),
                ((b, c), 1),
                ((a, d), 1),
                ((c, d), 1),
                ((a, e), 1),
                ((c, e), 1),
            ],
            &[[a, c, b], [a, d, c], [a, c, e]],
            &[],
        ),
        (
            "a group apart from the diamond is judged on its own",
            &[
                ((a, b), 1),
                ((b, c), 1),
                ((a, d), 1),
                ((c, d), 1),
                ((5, 6), 2),
                ((6, 7), 1),
                ((5, 7), 1),
            ],
            &[[a, c, b], [a, d, c], [5, 6, 7]],
            &diamond,
        ),
    ];
    for (name, before, needles, restored) in cases {
        let mut users = BTreeMap::<(u32, u32), Vec<usize>>::new();
        for &((u, v), n) in before {
            users.insert((u.min(v), u.max(v)), (0..n).collect());
        }
        let mut kept = vec![[90, 91, 92]];
        restore_closing_needles(&mut kept, &users, needles.to_vec());
        let mut added = kept.split_off(1);
        added.sort_unstable();
        let mut expected = restored.to_vec();
        expected.sort_unstable();
        assert_eq!(added, expected, "{name}");
    }
}

/// Each arrangement of `extras` among `base`: every order of the extras, put first, last, or
/// spread through the base.
fn placements(base: &[[u32; 3]], extras: &[[u32; 3]]) -> Vec<Vec<[u32; 3]>> {
    fn orders(items: &[[u32; 3]]) -> Vec<Vec<[u32; 3]>> {
        if items.len() <= 1 {
            return vec![items.to_vec()];
        }
        (0..items.len())
            .flat_map(|i| {
                let mut rest = items.to_vec();
                let first = rest.remove(i);
                orders(&rest).into_iter().map(move |mut tail| {
                    tail.insert(0, first);
                    tail
                })
            })
            .collect()
    }
    let mut result = Vec::new();
    for order in orders(extras) {
        result.push(order.iter().chain(base).copied().collect());
        result.push(base.iter().chain(&order).copied().collect());
        let mut spread = base.to_vec();
        for (k, &t) in order.iter().enumerate().rev() {
            spread.insert((k + 1) * base.len() / (order.len() + 1), t);
        }
        result.push(spread);
    }
    result
}

/// Each triangle order, and each corner each triangle starts on, converts alike: slivers wait for
/// the triangle they split in whatever order they come.
#[test]
fn needle_cases_convert_in_any_order() {
    let mut sources: Vec<(String, Vec<Vec3>, Vec<[u32; 3]>)> = needles_on_closed_sides()
        .into_iter()
        .map(|(name, point, without, faces, _)| {
            let (positions, triangles) = cube_with(&[point], without, faces);
            (name.to_string(), positions, triangles)
        })
        .collect();
    for h in [1e-7, 1e-6] {
        let (positions, triangles) = cube_with_needle_diamond(h);
        sources.push((format!("the diamond at h {h}"), positions, triangles));
    }
    for (name, positions, triangles) in sources {
        let n = triangles.len();
        let mut orders: Vec<Vec<[u32; 3]>> = vec![triangles.iter().rev().copied().collect()];
        for shift in [1, 3, 7, n - 1] {
            let mut order = triangles.clone();
            order.rotate_left(shift % n);
            orders.push(order);
        }
        orders.push(
            triangles
                .iter()
                .step_by(2)
                .chain(triangles.iter().skip(1).step_by(2))
                .copied()
                .collect(),
        );
        for turn in 1..3 {
            orders.push(
                triangles
                    .iter()
                    .map(|t| {
                        let mut t = *t;
                        t.rotate_left(turn);
                        t
                    })
                    .collect(),
            );
        }
        for (o, order) in orders.iter().enumerate() {
            let mut k = Kernel::default();
            let result = reconstruct(&mut k, &positions, order, 0.05)
                .unwrap_or_else(|e| panic!("{name}, order {o}: {e}"));
            assert_eq!(result.body.face_list().len(), 6, "{name}, order {o}");
            assert_volume(&mut k, &mut { result.body }, 1000., 1e-7);
        }
    }
    // Three needles in a chain on a top split at a, b1, b2, c, d: no kept triangle runs a-c or
    // a-b2, so all three wait and are kept as one group.
    let h = 1e-6;
    let chain = [
        Vec3::new(2., 5., 10.),
        Vec3::new(3.5, 5. + h, 10.),
        Vec3::new(5., 5. + h, 10.),
        Vec3::new(8., 5., 10.),
        Vec3::new(6., 5. - h, 10.),
    ];
    let (a, b1, b2, c, d) = (8, 9, 10, 11, 12);
    let top = [
        [4, a, 7],
        [7, a, b1],
        [7, b1, b2],
        [7, b2, 6],
        [6, b2, c],
        [5, 6, c],
        [4, 5, d],
        [4, d, a],
        [5, c, d],
    ];
    let needles = [[a, d, c], [a, c, b2], [a, b2, b1]];
    let (positions, base) = cube_with(&chain, &[], &top);
    let welded = weld(
        &positions,
        &base.iter().chain(&needles).copied().collect::<Vec<_>>(),
        0.05,
    )
    .unwrap();
    assert_eq!(welded.triangles.len(), 22);
    for (o, order) in placements(&base, &needles).iter().enumerate() {
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &positions, order, 0.05)
            .unwrap_or_else(|e| panic!("the needle chain, order {o}: {e}"));
        assert_eq!(
            result.body.face_list().len(),
            6,
            "the needle chain, order {o}"
        );
        assert_volume(&mut k, &mut { result.body }, 1000., 1e-7);
    }
    // #25747's chained slivers, one waiting for the other's split, in every placement.
    let positions = [
        Vec3::ZERO,
        Vec3::new(4., 0., 0.),
        Vec3::new(0., 4., 0.),
        Vec3::new(0., 0., 4.),
        Vec3::new(1., 0., 0.),
        Vec3::new(2., 0., 0.),
    ];
    let solid = [
        [0, 2, 1],
        [0, 3, 2],
        [1, 2, 3],
        [0, 4, 3],
        [4, 5, 3],
        [5, 1, 3],
    ];
    for (o, order) in placements(&solid, &[[0, 1, 5], [0, 5, 4]])
        .iter()
        .enumerate()
    {
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &positions, order, 0.05)
            .unwrap_or_else(|e| panic!("#25747, order {o}: {e}"));
        assert_eq!(
            result.kind,
            ReconstructionKind::Faceted,
            "#25747, order {o}"
        );
        assert_eq!(result.body.face_list().len(), 4, "#25747, order {o}");
        assert_volume(&mut k, &mut { result.body }, 64. / 6., 1e-7);
    }
}

/// Two needles that share their long side leave no kept triangle on that side to split, so they
/// stay as they are; dropping both opened the top with four free edges (#26804). Thicker, they
/// were never needles. The body takes a Boolean: a 2 mm by 2 mm by 1 mm deep cut across the
/// diamond leaves 996 mm3.
#[test]
fn two_needles_on_one_long_side_keep_the_mesh_closed() {
    for h in [1e-7, 1e-6, 1e-3] {
        let (positions, triangles) = cube_with_needle_diamond(h);
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &positions, &triangles, 0.05)
            .unwrap_or_else(|e| panic!("h {h}: {e}"));
        assert_eq!(result.body.face_list().len(), 6, "h {h}");
        let mut body = result.body;
        assert_volume(&mut k, &mut body, 1000., 1e-7);
        let (corners, sides) = cube_with(&[], &[], &[[4, 5, 6], [4, 6, 7]]);
        let box_ = corners
            .iter()
            .map(|p| *p * 0.2 + Vec3::new(3., 4., 9.))
            .collect::<Vec<_>>();
        let cutter = reconstruct(&mut k, &box_, &sides, 0.05).unwrap().body;
        let mut cut = native::difference(&mut k, body, cutter)
            .unwrap()
            .unwrap_or_else(|| panic!("h {h}: nothing left"));
        assert_volume(&mut k, &mut cut, 996., 1e-6);
    }
}

/// The diamond's two needles are kept to close the top, so the welded mesh is closed and
/// `reconstruct` makes the analytic cube. Forced through the faceted path, needles flat in the top
/// merge into its face and build; lifted out of it they make a strip too thin for the kernel, which
/// refuses it rather than return it (`CodeRabbit`'s Major on #26884). Lifted within the faceted
/// coplanar tolerance (1e-7 mm) the needles join the top and its loop is refused; above it, up to
/// about 1e-5 mm, the strip is refused as a coincident seam; from about 3e-5 mm it builds. Lifted
/// 1 µm, the diamond is no needle and builds: the tilt alone is not what is refused.
#[test]
fn the_faceted_path_builds_flat_needles_and_refuses_lifted_ones() {
    let loop_ = Some((
        "faceted solid failed topology validation",
        "Loop Orientation",
    ));
    let seam = Some((
        "faceted solid failed geometry validation",
        "Bad Surf Coincidence at Seam",
    ));
    for (h, lifted, refused) in [
        (1e-7, false, None),
        (1e-6, false, None),
        (5e-8, true, loop_),
        (1e-6, true, seam),
        (1e-3, true, None),
    ] {
        let (mut positions, triangles) = cube_with_needle_diamond(h);
        if lifted {
            positions[9] = Vec3::new(4., 5., 10. + h);
            positions[11] = Vec3::new(6., 5., 10. - h);
        }
        let name = format!("h {h}{}", if lifted { ", lifted" } else { "" });
        let welded = weld(&positions, &triangles, 0.05).unwrap();
        let mut uses = BTreeMap::<(u32, u32), usize>::new();
        for &[a, b, c] in &welded.triangles {
            for (u, v) in [(a, b), (b, c), (c, a)] {
                *uses.entry((u.min(v), u.max(v))).or_default() += 1;
            }
        }
        assert!(uses.values().all(|&n| n == 2), "{name}: {uses:?}");
        assert_eq!(welded.triangles.len(), triangles.len(), "{name}");
        let mut k = Kernel::default();
        match faceted::build(&mut k, &welded) {
            Err(ReconstructionError::FacetedValidity { check, detail }) if refused.is_some() => {
                let (stage, text) = refused.unwrap_or_default();
                assert_eq!(check, stage, "{name}");
                let detail = detail.unwrap_or_default();
                assert!(detail.starts_with(text), "{name}: {detail}");
            }
            Ok(mut made) if refused.is_none() => {
                assert_volume(&mut k, &mut made.body, 1000., 1e-6);
            }
            other => panic!("{name}: {other:?}"),
        }
        let result = reconstruct(&mut k, &positions, &triangles, 0.05)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(result.kind, ReconstructionKind::Analytic, "{name}");
        assert_eq!(result.body.face_list().len(), 6, "{name}");
        assert_volume(&mut k, &mut { result.body }, 1000., 1e-6);
    }
}

/// The faceted body built from the flat diamond's needles takes the B-rep Boolean: a 2 mm by 2 mm
/// by 1 mm deep cut across the diamond leaves 996 mm3.
#[test]
fn the_faceted_flat_diamond_takes_a_boolean() {
    for h in [1e-7, 1e-6] {
        let (positions, triangles) = cube_with_needle_diamond(h);
        let welded = weld(&positions, &triangles, 0.05).unwrap();
        let mut k = Kernel::default();
        let body = faceted::build(&mut k, &welded)
            .unwrap_or_else(|e| panic!("h {h}: {e:?}"))
            .body;
        let (corners, sides) = cube_with(&[], &[], &[[4, 5, 6], [4, 6, 7]]);
        let box_ = corners
            .iter()
            .map(|p| *p * 0.2 + Vec3::new(3., 4., 9.))
            .collect::<Vec<_>>();
        let cutter = reconstruct(&mut k, &box_, &sides, 0.05).unwrap().body;
        let mut cut = native::difference(&mut k, body, cutter)
            .unwrap()
            .unwrap_or_else(|| panic!("h {h}: nothing left"));
        assert_volume(&mut k, &mut cut, 996., 1e-6);
    }
}

/// The diamond with d moved to b's side of a-c folds the top by half a nanometre. The needle on d
/// cancels against the triangles it lies on, whichever way it runs, and the top is the cube's
/// square: 6 faces, 12 edges, 8 vertices and 1000 mm3, through the faceted path as through the
/// analytic one. Before #26884 both needles were dropped and the top was open.
#[test]
fn a_needle_folded_onto_its_neighbours_side_cancels() {
    let h = 1e-6;
    let (mut positions, triangles) = cube_with_needle_diamond(h);
    positions[11] = Vec3::new(6., 5. + h / 2., 10.);
    let (a, c, d) = (8, 10, 11);
    let turned: Vec<_> = triangles
        .iter()
        .map(|&t| if t == [a, d, c] { [a, c, d] } else { t })
        .collect();
    for (name, triangles) in [("[a, d, c]", triangles), ("[a, c, d]", turned)] {
        let mut k = Kernel::default();
        let welded = weld(&positions, &triangles, 0.05).unwrap();
        let mut body = faceted::build(&mut k, &welded)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
            .body;
        assert_eq!(topology_counts(&body), [6, 12, 8, 6], "{name}");
        assert_volume(&mut k, &mut body, 1000., 1e-6);
        let result = reconstruct(&mut k, &positions, &triangles, 0.05)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(result.kind, ReconstructionKind::Analytic, "{name}");
        assert_eq!(result.body.face_list().len(), 6, "{name}");
        assert_volume(&mut k, &mut { result.body }, 1000., 1e-6);
    }
}

/// Regression for #34774: a planar group of coplanar triangles whose boundary loops share a single
/// vertex (outer loop touching a hole, or two holes touching each other) must be split into valid
/// non-sharing faces so `faceted::build` succeeds with the exact mesh volume instead of failing
/// validation with "Connected Face Loops: Face Loops must not share a Vertex".
#[test]
fn faceted_rebuilt_planar_face_splits_loops_sharing_a_vertex() {
    let build_sheared_prism = |top_pts: &[(f64, f64)],
                               bot_pts: &[(f64, f64)],
                               top_tris: &[[usize; 3]],
                               bot_tris: &[[usize; 3]],
                               walls: &[(usize, usize, usize, usize)],
                               h: f64,
                               walls_first: bool|
     -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let nb = bot_pts.len();
        let mut positions = Vec::new();
        for &(x, y) in bot_pts {
            positions.push(Vec3::new(x, y, 0.0));
        }
        for &(x, y) in top_pts {
            positions.push(Vec3::new(x, y, h));
        }
        let mut triangles = Vec::new();
        for &[a, b, c] in bot_tris {
            triangles.push([a as u32, c as u32, b as u32]);
        }
        let push_walls = |tris: &mut Vec<[u32; 3]>| {
            for &(b0, b1, t0, t1) in walls {
                tris.push([b0 as u32, b1 as u32, (nb + t1) as u32]);
                tris.push([b0 as u32, (nb + t1) as u32, (nb + t0) as u32]);
            }
        };
        let push_top = |tris: &mut Vec<[u32; 3]>| {
            for &[a, b, c] in top_tris {
                tris.push([(nb + a) as u32, (nb + b) as u32, (nb + c) as u32]);
            }
        };
        if walls_first {
            push_walls(&mut triangles);
            push_top(&mut triangles);
        } else {
            push_top(&mut triangles);
            push_walls(&mut triangles);
        }
        (positions, triangles)
    };

    // Case 1a: outer touches hole at (0, 0, 4) with outgoing neighbours indexed before incoming
    // ones, so `face_loops` emits two distinct loops sharing vertex (0, 0, 4) and validation fails
    // with "Connected Face Loops: Face Loops must not share a Vertex" (#34774).
    // Square [0, 10] x [0, 10] minus diamond (0,0)-(5,2)-(7,7)-(2,5) (area = 21) -> vol = 79 * 4 = 316.
    let c1a_top_pts = [
        (0.0, 0.0),   // 0 (shared by outer and hole on z = 4)
        (10.0, 0.0),  // 1 (outer outgoing: 0 -> 1)
        (2.0, 5.0),   // 2 (hole outgoing:  0 -> 2)
        (10.0, 10.0), // 3
        (0.0, 10.0),  // 4 (outer incoming: 4 -> 0)
        (7.0, 7.0),   // 5
        (5.0, 2.0),   // 6 (hole incoming:  6 -> 0)
    ];
    let c1a_top_tris = [
        [0, 1, 6],
        [1, 3, 6],
        [3, 5, 6],
        [3, 4, 5],
        [4, 2, 5],
        [4, 0, 2],
    ];
    let c1_bot_pts = [
        (0.0, 0.0),   // 0 (outer only on z = 0)
        (10.0, 0.0),  // 1
        (10.0, 10.0), // 2
        (0.0, 10.0),  // 3
        (6.0, 3.0),   // 4 (hole)
        (8.0, 8.0),   // 5 (hole)
        (3.0, 6.0),   // 6 (hole)
        (1.0, 1.0),   // 7 (hole bottom-left, separated from outer (0, 0) by sqrt(2) mm)
    ];
    let c1_bot_tris = [
        [0, 1, 7],
        [1, 4, 7],
        [1, 2, 4],
        [2, 5, 4],
        [2, 3, 5],
        [3, 6, 5],
        [3, 7, 6],
        [3, 0, 7],
    ];
    let c1a_walls = [
        // Put the two walls leaving t0 (0->1 outer, 0->2 hole) first so `weld` indexes t0, t1, t2
        // before t4 and t6, making `face_loops` emit two separate loops sharing t0 (#34774).
        (0, 1, 0, 1),
        (7, 6, 0, 2),
        (1, 2, 1, 3),
        (2, 3, 3, 4),
        (3, 0, 4, 0),
        (6, 5, 2, 5),
        (5, 4, 5, 6),
        (4, 7, 6, 0),
    ];

    // Case 1b: same geometry as 1a with incoming hole vertex indexed before outgoing hole vertex,
    // so `face_loops` previously double-traced the outer loop across the shared vertex.
    let c1b_top_pts = [
        (0.0, 0.0),   // 0 (shared by outer and hole on z = 4)
        (10.0, 0.0),  // 1
        (10.0, 10.0), // 2
        (0.0, 10.0),  // 3
        (5.0, 2.0),   // 4
        (7.0, 7.0),   // 5
        (2.0, 5.0),   // 6
    ];
    let c1b_top_tris = [
        [0, 1, 4],
        [1, 2, 4],
        [2, 5, 4],
        [2, 3, 5],
        [3, 6, 5],
        [3, 0, 6],
    ];
    let c1b_walls = [
        (0, 1, 0, 1),
        (1, 2, 1, 2),
        (2, 3, 2, 3),
        (3, 0, 3, 0),
        (7, 6, 0, 6),
        (6, 5, 6, 5),
        (5, 4, 5, 4),
        (4, 7, 4, 0),
    ];

    // Case 2: outer [0, 12] x [0, 10] with two diamond holes separated at z = 0 ((5.5, 5) and
    // (6.5, 5)) that meet at the single vertex (6, 5, 4) on z = 4, with outgoing hole neighbours
    // indexed before incoming ones so `face_loops` emits two hole loops sharing (6, 5, 4).
    // Volume = (120 - 16) * 4 = 416.
    let c2_top_pts = [
        (6.0, 5.0),   // 0 (shared by both holes on z = 4)
        (4.0, 3.0),   // 1 (left hole outgoing:  0 -> 1)
        (8.0, 7.0),   // 2 (right hole outgoing: 0 -> 2)
        (0.0, 0.0),   // 3
        (6.0, 0.0),   // 4
        (12.0, 0.0),  // 5
        (12.0, 10.0), // 6
        (6.0, 10.0),  // 7
        (0.0, 10.0),  // 8
        (2.0, 5.0),   // 9
        (4.0, 7.0),   // 10 (left hole incoming:  10 -> 0)
        (8.0, 3.0),   // 11 (right hole incoming: 11 -> 0)
        (10.0, 5.0),  // 12
    ];
    let c2_top_tris = [
        [3, 4, 1],
        [4, 0, 1],
        [4, 11, 0],
        [4, 5, 11],
        [3, 1, 9],
        [3, 9, 8],
        [8, 9, 10],
        [8, 10, 7],
        [7, 10, 0],
        [7, 0, 2],
        [7, 2, 6],
        [5, 12, 11],
        [5, 6, 12],
        [6, 2, 12],
    ];
    let c2_bot_pts = [
        (5.5, 5.0),   // 0  left hole right
        (0.0, 0.0),   // 1
        (6.0, 0.0),   // 2
        (12.0, 0.0),  // 3
        (12.0, 10.0), // 4
        (6.0, 10.0),  // 5
        (0.0, 10.0),  // 6
        (1.5, 5.0),   // 7  left hole left
        (3.5, 3.0),   // 8  left hole bottom
        (3.5, 7.0),   // 9  left hole top
        (8.5, 3.0),   // 10 right hole bottom
        (10.5, 5.0),  // 11 right hole right
        (8.5, 7.0),   // 12 right hole top
        (6.5, 5.0),   // 13 right hole left (1 mm away from vertex 0)
    ];
    let c2_bot_tris = [
        [1, 2, 8],
        [2, 0, 8],
        [2, 13, 0],
        [2, 10, 13],
        [2, 3, 10],
        [1, 8, 7],
        [1, 7, 6],
        [6, 7, 9],
        [6, 9, 5],
        [5, 9, 0],
        [5, 0, 13],
        [5, 13, 12],
        [5, 12, 4],
        [3, 11, 10],
        [3, 4, 11],
        [4, 12, 11],
    ];
    let c2_walls = [
        // Put the two hole walls leaving t0 (0->1 left hole, 0->2 right hole) first so `weld`
        // indexes t0, t1, t2 before incoming hole vertices, making `face_loops` emit two hole
        // loops sharing t0.
        (0, 8, 0, 1),
        (13, 12, 0, 2),
        (1, 2, 3, 4),
        (2, 3, 4, 5),
        (3, 4, 5, 6),
        (4, 5, 6, 7),
        (5, 6, 7, 8),
        (6, 1, 8, 3),
        (8, 7, 1, 9),
        (7, 9, 9, 10),
        (9, 0, 10, 0),
        (10, 13, 11, 0),
        (12, 11, 2, 12),
        (11, 10, 12, 11),
    ];

    // Case 3: three-way pinch — outer [0, 12] x [0, 12] plus TWO triangular holes all touching at
    // the single vertex (0, 0, 4) (boundary out-degree 3 on z = 4), separated on z = 0 so the 3D
    // mesh stays 2-manifold.
    // Hole A on z = 4: (0,0)-(8,1)-(6,4) -> area = 0.5 * |8*4 - 1*6| = 13.
    // Hole B on z = 4: (0,0)-(4,6)-(1,8) -> area = 0.5 * |4*8 - 6*1| = 13.
    // Both holes are sheared uniformly by (+1, +1) (A) and (+0.5, +1.5) (B) on z = 0 -> same cross-
    // sectional area 144 - 26 = 118 at every z, so exact volume = 118 * 4 = 472.
    let c3_top_pts = [
        (0.0, 0.0),   // 0 (shared by outer, hole A, and hole B on z = 4)
        (12.0, 0.0),  // 1
        (12.0, 12.0), // 2
        (0.0, 12.0),  // 3
        (8.0, 1.0),   // 4 hole A right
        (6.0, 4.0),   // 5 hole A top
        (4.0, 6.0),   // 6 hole B right
        (1.0, 8.0),   // 7 hole B top
    ];
    let c3_top_tris = [
        [0, 1, 4],
        [1, 2, 4],
        [2, 5, 4],
        [2, 6, 5],
        [0, 5, 6],
        [2, 3, 6],
        [3, 7, 6],
        [3, 0, 7],
    ];
    let c3_bot_pts = [
        (0.0, 0.0),   // 0
        (12.0, 0.0),  // 1
        (12.0, 12.0), // 2
        (0.0, 12.0),  // 3
        (9.0, 2.0),   // 4 hole A right  (+1, +1)
        (7.0, 5.0),   // 5 hole A top    (+1, +1)
        (4.5, 7.5),   // 6 hole B right  (+0.5, +1.5)
        (1.5, 9.5),   // 7 hole B top    (+0.5, +1.5)
        (1.0, 1.0),   // 8 hole A corner (+1, +1)
        (0.5, 1.5),   // 9 hole B corner (+0.5, +1.5)
    ];
    let c3_bot_tris = [
        [0, 1, 8],
        [1, 4, 8],
        [1, 2, 4],
        [2, 5, 4],
        [2, 6, 5],
        [8, 5, 6],
        [8, 6, 9],
        [0, 8, 9],
        [2, 3, 6],
        [3, 7, 6],
        [3, 9, 7],
        [3, 0, 9],
    ];
    let c3_walls = [
        // Put the three walls leaving t0 first so `weld` indexes all three outgoing neighbours first.
        (0, 1, 0, 1),
        (8, 5, 0, 5),
        (9, 7, 0, 7),
        (1, 2, 1, 2),
        (2, 3, 2, 3),
        (3, 0, 3, 0),
        (5, 4, 5, 4),
        (4, 8, 4, 0),
        (7, 6, 7, 6),
        (6, 9, 6, 0),
    ];

    for (name, (positions, triangles), want_vol) in [
        (
            "outer touches hole (two loops share vertex)",
            build_sheared_prism(
                &c1a_top_pts,
                &c1_bot_pts,
                &c1a_top_tris,
                &c1_bot_tris,
                &c1a_walls,
                4.0,
                true,
            ),
            316.0,
        ),
        (
            "outer touches hole (incoming first)",
            build_sheared_prism(
                &c1b_top_pts,
                &c1_bot_pts,
                &c1b_top_tris,
                &c1_bot_tris,
                &c1b_walls,
                4.0,
                false,
            ),
            316.0,
        ),
        (
            "two holes touch (two hole loops share vertex)",
            build_sheared_prism(
                &c2_top_pts,
                &c2_bot_pts,
                &c2_top_tris,
                &c2_bot_tris,
                &c2_walls,
                4.0,
                true,
            ),
            416.0,
        ),
        (
            "three loops touch at one vertex (outer + two holes)",
            build_sheared_prism(
                &c3_top_pts,
                &c3_bot_pts,
                &c3_top_tris,
                &c3_bot_tris,
                &c3_walls,
                4.0,
                true,
            ),
            472.0,
        ),
    ] {
        let mut dir_uses = std::collections::BTreeSet::new();
        for &[a, b, c] in &triangles {
            for (u, v) in [(a, b), (b, c), (c, a)] {
                assert!(
                    dir_uses.insert((u, v)),
                    "{name}: duplicate directed edge ({u}, {v})"
                );
            }
        }
        assert!(
            dir_uses.iter().all(|&(u, v)| dir_uses.contains(&(v, u))),
            "{name}: non-manifold directed edges"
        );
        let welded = weld(&positions, &triangles, 0.05).unwrap();
        let mut k = Kernel::default();
        let mut body = faceted::build(&mut k, &welded)
            .unwrap_or_else(|e| panic!("{name}: faceted::build failed: {e:?}"))
            .body;
        assert_volume(&mut k, &mut body, want_vol, 1e-6);
        let result = reconstruct(&mut k, &positions, &triangles, 0.05)
            .unwrap_or_else(|e| panic!("{name}: reconstruct failed: {e:?}"));
        assert_eq!(result.kind, ReconstructionKind::Faceted, "{name}");
        assert_volume(&mut k, &mut { result.body }, want_vol, 1e-6);
    }
}

/// `part` raised by `lift` and added to `mesh` as a shell of its own.
fn add_shell(mesh: &mut TriMesh, part: &TriMesh, lift: f64) {
    let n = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions
        .extend(part.positions.iter().map(|p| *p + Vec3::new(0., 0., lift)));
    mesh.triangles
        .extend(part.triangles.iter().map(|t| t.map(|i| i + n)));
}

/// A 20 x 20 x 2 plate with a twelve-sided post of radius 6 through or on it. The post's section
/// is 12 / 2 · 6² · sin 30° = 108 mm², so the plate (800 mm³) and a post of height `h` that
/// shares `s` of it with the plate hold 800 + 108 h − 108 s.
#[test]
fn a_post_through_a_plate_is_united_with_it() {
    let plate = prism(&[&rectangle(-10., -10., 20., 20.)], 2.);
    let outline = circular_points(Vec2::ZERO, 6., 12, 0.);
    for (what, lift, height, shared) in [
        ("level with the plate's far side", 0., 8., 2.),
        ("out of both sides", -1., 8., 2.),
        ("flush with both sides", 0., 2., 2.),
        ("ending inside the plate", 1., 8., 1.),
        ("standing on the plate", 2., 8., 0.),
    ] {
        let mut mesh = plate.clone();
        add_shell(&mut mesh, &prism(&[&outline], height), lift);
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
        assert!(!result.overlapping, "{what}");
        let mut body = result.body;
        assert_eq!(regions_and_shells(&mut k, &body), (2, 2), "{what}");
        assert_volume(&mut k, &mut body, 800. + 108. * (height - shared), 1e-6);
    }
}

/// The same plate and posts kept apart, as they were built before facets were united: a post out
/// of both sides counts the 2 mm it shares with the plate twice, and only that is said to overlap.
/// A post that ends 1 mm above the plate's underside is a boss, which the certified planes hold as
/// one solid, before and since: it counts the 1 mm they share once.
#[test]
fn a_post_through_a_plate_stays_its_own_shell_when_asked() {
    let plate = prism(&[&rectangle(-10., -10., 20., 20.)], 2.);
    let outline = circular_points(Vec2::ZERO, 6., 12, 0.);
    for (what, lift, counted, shared) in [
        ("out of both sides", -1., 8., true),
        ("ending inside the plate", 1., 7., false),
        ("clear of the plate", 3., 8., false),
    ] {
        let mut mesh = plate.clone();
        add_shell(&mut mesh, &prism(&[&outline], 8.), lift);
        let mut k = Kernel::default();
        let result = super::convert(
            &mut k,
            &mesh.positions,
            &mesh.triangles,
            0.05,
            Strips::Close,
            Overlaps::Keep,
        )
        .unwrap();
        assert_eq!(result.overlapping, shared, "{what}");
        let mut body = result.body;
        let volume = native::volume(&mut k, &mut body).unwrap().unwrap();
        let expected = 800. + 108. * counted;
        assert!((volume - expected).abs() < 1e-6, "{what}: {volume}");
    }
}

/// A 20 x 20 x 2 plate (800 mm³) with a 6 x 6 x 5 box from half its height, which leaves
/// 36 · 4 = 144 mm³ above it, and one more box that meets one of them along an edge alone:
/// - 6 x 6 x 4.5 from z = 0.5, its corner on the first box's: 36 · 3 = 108 mm³ above the plate.
///   The plate joins the two, so they are one solid with four faces on the edge x = y = 0 from
///   z = 2 to 5.
/// - 3 x 6 x 3 (54 mm³) below and beside the plate, on its lower edge x = 10 only: a solid of
///   its own.
///
/// 0.72.0 left parts that meet so as the mesh's facets, whose numbers its designs name.
#[test]
fn united_parts_may_touch_along_an_edge() {
    let mut boxed = prism(&[&rectangle(-10., -10., 20., 20.)], 2.);
    add_shell(&mut boxed, &prism(&[&rectangle(-6., -6., 6., 6.)], 5.), 1.);
    for (what, part, lift, regions, volume) in [
        (
            "two boxes corner to corner",
            prism(&[&rectangle(0., 0., 6., 6.)], 4.5),
            0.5,
            2,
            800. + 144. + 108.,
        ),
        (
            "a box on the plate's edge",
            prism(&[&rectangle(10., -3., 3., 6.)], 3.),
            -3.,
            3,
            800. + 144. + 54.,
        ),
    ] {
        let mut mesh = boxed.clone();
        add_shell(&mut mesh, &part, lift);
        let mut k = Kernel::default();
        let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
        assert!(!result.overlapping, "{what}");
        assert!(matches!(result.united, Some(PlacesIn::Facets)), "{what}");
        let mut body = result.body;
        assert_eq!(regions_and_shells(&mut k, &body).0, regions, "{what}");
        let got = native::volume(&mut k, &mut body).unwrap().unwrap();
        assert!((got - volume).abs() < 1e-6, "{what}: {got} of {volume}");
    }
}

/// A 10 mm cube with a 6 mm cubic cavity (1000 − 216 = 784 mm³) and a 2 x 2 post from 2 mm
/// below it to 3 mm into the cavity: the post's 28 mm³ share 2 x 2 x 2 = 8 mm³ with the wall,
/// and the cavity stays one.
#[test]
fn a_post_through_the_wall_of_a_hollow_part_is_united_with_it() {
    let mut mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    let mut cavity = prism(&[&rectangle(2., 2., 6., 6.)], 6.);
    for t in &mut cavity.triangles {
        t.swap(1, 2);
    }
    add_shell(&mut mesh, &cavity, 2.);
    add_shell(&mut mesh, &prism(&[&rectangle(4., 4., 2., 2.)], 7.), -2.);
    let mut k = Kernel::default();
    let result = reconstruct(&mut k, &mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert!(!result.overlapping);
    assert_volume(&mut k, &mut { result.body }, 784. + 28. - 8., 1e-6);
}
