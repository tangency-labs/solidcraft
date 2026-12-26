//! Closed mesh fixtures use explicit input triangles, independent of a display tessellator.
//!
//! Dropped with the solidcore pipeline: the tests of its internal steps (the loop fitter,
//! nesting certificates, shoulder directions, the crossed step's convexity, failure-status and
//! uncertain-volume handling, and the sweep fixes): scx_mesh::reconstruct does those steps now.

use scx_num::fmath as det;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use scx_surface::Surface;
use solidcraft_kernel::Body;
use solidcraft_values::Vec2;

use super::*;

/// The old pipeline's most boundary points on one cap before it kept the facets.
const MAX_BOUNDARY: usize = 8192;

/// The mesh welded as [`reconstruct`] welds it, strips closed.
fn weld(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<TriMesh, ReconstructionError> {
    super::weld(positions, triangles, tolerance, Strips::Close)
}

fn convert(mesh: &TriMesh, tolerance: f64) -> Result<Body, ReconstructionError> {
    reconstruct(&mesh.positions, &mesh.triangles, tolerance).map(|result| result.body)
}

fn cap_at(mesh: &mut TriMesh, outlines: &[&[Vec2]], height: f64) {
    let mut points = Vec::new();
    let mut ranges = Vec::new();
    for outline in outlines {
        let start = points.len();
        points.extend(outline.iter().map(|p| [p.x, p.y]));
        ranges.push(start..points.len());
    }
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions.extend(points.iter().map(|p| Vec3::new(p[0], p[1], height)));
    let triangles = cap::triangulate(&points, &ranges).unwrap();
    mesh.triangles.extend(triangles.iter().map(|t| t.map(|i| i + offset)));
}

fn walls(mesh: &mut TriMesh, outline: &[Vec2], lo: f64, hi: f64, skip_bottom_edge: bool) {
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    for p in outline {
        mesh.positions.extend([Vec3::new(p.x, p.y, lo), Vec3::new(p.x, p.y, hi)]);
    }
    for (i, (a, b)) in outline.iter().zip(outline.iter().cycle().skip(1)).enumerate() {
        if skip_bottom_edge && a.y == 0. && b.y == 0. {
            continue;
        }
        let i = offset + 2 * u32::try_from(i).unwrap();
        let j = if i + 2 == mesh.positions.len() as u32 { offset } else { i + 2 };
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
    [Vec2::new(x, y), Vec2::new(x + width, y), Vec2::new(x + width, y + depth), Vec2::new(x, y + depth)]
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
        let q = *p * det::cos(angle) + normal.cross(*p) * det::sin(angle) + normal * (normal.dot(*p) * (1. - det::cos(angle))) + offset;
        *p = if f32_input { Vec3::new(f64::from(q.x as f32), f64::from(q.y as f32), f64::from(q.z as f32)) } else { q };
    }
}

fn cylinders(body: &Body) -> usize {
    let view = body.view().unwrap();
    (0..view.face_count()).filter(|&f| matches!(view.surface(f), Some(Surface::Cylinder(_)))).count()
}

fn surface_kinds(body: &Body) -> Vec<&'static str> {
    let view = body.view().unwrap();
    (0..view.face_count())
        .map(|f| match view.surface(f) {
            Some(Surface::Cylinder(_)) => "cylinder",
            Some(Surface::Plane(_)) => "plane",
            Some(Surface::Procedural(_)) => "extrusion",
            Some(Surface::Nurbs(_)) => "spline",
            _ => "other",
        })
        .collect()
}

fn assert_volume(body: &Body, expected: f64, tolerance: f64) {
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let volume = solidcraft_kernel::measure_mass(body).unwrap().volume;
    assert!((volume - expected).abs() < tolerance, "{volume} of {expected}");
}

/// The faceted body of a welded mesh, built directly.
fn faceted_of(mesh: &TriMesh) -> Body {
    let soup: Vec<[Vec3; 3]> = mesh.triangles.iter().map(|t| t.map(|i| mesh.positions[i as usize])).collect();
    solidcraft_kernel::mesh_fit::faceted(&soup, 0.05).unwrap()
}

#[test]
fn reconstructs_planes_holes_and_round_walls_in_arbitrary_orientation() {
    let outer = [[0., 0.], [40., 0.], [40., 20.], [20., 20.], [20., 30.], [0., 30.]].map(|[x, y]| Vec2::new(x, y));
    let hole = circular_points(Vec2::new(10., 10.), 4., 96, 0.);
    let mut mesh = prism(&[&outer, &hole], 15.);
    move_mesh(&mut mesh, 0.73, Vec3::new(31., -17., 9.), false);
    let body = convert(&mesh, 0.05).unwrap();
    assert_volume(&body, (1000. - PI * 16.) * 15., 1e-6);
    assert_eq!(cylinders(&body), 1);
    assert!(body.face_count() < 15);
}

#[test]
fn hinted_caps_keep_straight_sides_across_different_subdivisions() {
    let outer = [Vec2::new(0., 0.), Vec2::new(40., 0.), Vec2::new(40., 20.), Vec2::new(20., 20.), Vec2::new(20., 30.), Vec2::new(0., 30.)];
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
        circular_points(Vec2::new(10., 10.), 4., count, 0.).into_iter().enumerate().map(|(i, p)| (p, i as f64 / count as f64)).collect::<Vec<_>>()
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
        mesh.positions.extend(lower.iter().map(|(p, _)| Vec3::new(p.x, p.y, 0.)));
        mesh.positions.extend(upper.iter().map(|(p, _)| Vec3::new(p.x, p.y, 15.)));
        let (mut i, mut j) = (0, 0);
        while i < lower.len() || j < upper.len() {
            let a = offset + (i % lower.len()) as u32;
            let b = offset + lower.len() as u32 + (j % upper.len()) as u32;
            let next_lower = if i < lower.len() { lower.get(i + 1).map_or(1., |p| p.1) } else { f64::INFINITY };
            let next_upper = if j < upper.len() { upper.get(j + 1).map_or(1., |p| p.1) } else { f64::INFINITY };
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
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Analytic);
    let body = result.body;
    assert_eq!(body.face_count(), 9);
    assert_eq!(cylinders(&body), 1);
    assert_volume(&body, (1000. - 16. * PI) * 15., 1e-6);
}

#[test]
fn planar_boxes_are_exact_and_coarse_polygons_are_not_rounded() {
    let mesh = prism(&[&rectangle(0., 0., 10., 20.)], 30.);
    let body = convert(&mesh, 0.01).unwrap();
    assert_eq!(body.face_count(), 6);
    assert_volume(&body, 6000., 1e-6);
}

#[test]
fn invalid_mesh_reports_edge_counts_and_a_location() {
    let open = [Vec3::ZERO, Vec3::X, Vec3::Y];
    let error = reconstruct(&open, &[[0, 1, 2]], 0.05).unwrap_err();
    assert!(
        matches!(
            error,
            ReconstructionError::MeshTopology { open: 3, nonmanifold: 0, inconsistent: 0, start, end }
                if start == [0., 0., 0.] && end == [1., 0., 0.]
        ),
        "{error}"
    );
    let mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    let mut duplicate = mesh.clone();
    duplicate.triangles.push(duplicate.triangles[0]);
    let error = convert(&duplicate, 0.05).unwrap_err();
    assert!(matches!(error, ReconstructionError::MeshTopology { open: 0, nonmanifold: 3, .. }), "{error}");
    // Exercise a same-direction pair without depending on the earlier orientation repair.
    let edges = BTreeMap::from([((0, 1), (2, 2)), ((0, 2), (2, 0))]);
    let mesh = TriMesh { positions: open.to_vec(), triangles: vec![] };
    let error = check_edge_uses(&mesh, &edges).unwrap_err();
    assert!(matches!(error, ReconstructionError::MeshTopology { open: 0, nonmanifold: 0, inconsistent: 1, .. }), "{error}");
}

#[test]
fn refuses_open_and_hostile_inputs() {
    let open = [Vec3::ZERO, Vec3::X, Vec3::Y];
    assert!(reconstruct(&open, &[[0, 1, 2]], 0.05).is_err());
    assert!(reconstruct(&open, &[[0, 1, u32::MAX]], 0.05).is_err());
    let mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    let mut nonmanifold = mesh.clone();
    nonmanifold.triangles.push(nonmanifold.triangles[0]);
    assert!(convert(&nonmanifold, 0.05).is_err());
    for tolerance in [f64::NAN, f64::INFINITY, -1., 0., 2.] {
        assert!(convert(&mesh, tolerance).is_err());
    }
    for coordinate in [f64::NAN, f64::INFINITY, f64::MAX, 1e9, 1e30] {
        let mesh = TriMesh { positions: vec![Vec3::new(coordinate, 0., 0.)], triangles: vec![] };
        assert!(convert(&mesh, 0.05).is_err());
    }
}

#[test]
fn a_zero_area_triangle_is_dropped() {
    let mut mesh = prism(&[&rectangle(0., 0., 20., 10.)], 5.);
    let first = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions.extend([Vec3::ZERO, Vec3::new(10., 0., 0.), Vec3::new(20., 0., 0.)]);
    mesh.triangles.push([first, first + 1, first + 2]);
    let body = convert(&mesh, 0.01).unwrap();
    assert_eq!(body.face_count(), 6);
    assert_volume(&body, 1000., 1e-6);
    let sliver = [Vec3::ZERO, Vec3::X, Vec3::new(2., 0., 0.)];
    let error = reconstruct(&sliver, &[[0, 1, 2]], 0.05).unwrap_err().to_string();
    assert!(error.contains("no triangle of any area"), "{error}");
}

#[test]
fn mesh_budget_is_checked_before_welding() {
    let triangles = vec![[0, 1, 2]; MAX_TRIANGLES + 1];
    let error = reconstruct(&[], &triangles, 0.05).unwrap_err().to_string();
    assert!(error.contains("50000 triangles"), "{error}");
    let positions = vec![Vec3::ZERO; MAX_TRIANGLES * 3 + 1];
    let error = reconstruct(&positions, &[], 0.05).unwrap_err().to_string();
    assert!(error.contains("150000 vertices"), "{error}");
}

fn perforated_plate(rows: usize, cols: usize) -> TriMesh {
    let outer = rectangle(0., 0., cols as f64 * 4. + 2., rows as f64 * 4. + 2.);
    let holes: Vec<_> = (0..rows).flat_map(|r| (0..cols).map(move |c| rectangle(c as f64 * 4. + 2., r as f64 * 4. + 2., 2., 2.))).collect();
    let outlines: Vec<_> = std::iter::once(outer.as_slice()).chain(holes.iter().map(<[Vec2; 4]>::as_slice)).collect();
    prism(&outlines, 3.)
}

/// A plate with 400 square holes.
///
/// Test change (round 25, scx sc-911 G14 [181], PF4610): the pin stopped its analytic fit at a
/// fixed count of loops and kept the facets. scx charges the fit to the operation's work budget
/// instead and fits every wall as the plane it is: top, bottom, 4 outer walls and 4 walls per
/// hole, 2 + 4 + 1600 = 1606 faces either way, and the exact volume.
#[test]
fn many_holes_keep_the_source_facets_when_analytic_work_is_bounded() {
    let mesh = perforated_plate(20, 20);
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Analytic);
    assert_eq!(result.body.face_count(), 1606);
    assert_volume(&result.body, (82. * 82. - 400. * 4.) * 3., 1e-6);
    let mesh = perforated_plate(7, 7);
    let body = convert(&mesh, 0.05).unwrap();
    assert_volume(&body, (30. * 30. - 49. * 4.) * 3., 1e-6);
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
    let body = convert(&mesh, 0.05).unwrap();
    assert_eq!(cylinders(&body), 1, "{:?}", surface_kinds(&body));
    assert!(body.face_count() < 12, "{}", body.face_count());
    assert_volume(&body, (240. - 8. * PI) * 5., 0.01);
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
        source.positions.extend(upper.positions.iter().map(|p| Vec3::new(4. + p.x, y + p.z, 3. + p.y)));
        source.triangles.extend(upper.triangles.iter().map(|t| t.map(|i| i + offset)));
    }
    for rotated in [false, true] {
        let mut mesh = source.clone();
        if rotated {
            move_mesh(&mut mesh, 0.4, Vec3::new(11., -7., 5.), true);
        }
        let body = convert(&mesh, 0.05).unwrap_or_else(|error| panic!("rotated={rotated}: {error:?}"));
        assert!(cylinders(&body) >= 2, "{:?}", surface_kinds(&body));
        assert!(body.face_count() < 50);
        assert_volume(&body, 3360. + 8. * (240. - 8. * PI), 0.1);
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
            positions.push(Vec3::new(f64::from((radius * det::cos(angle)) as f32), f64::from((radius * det::sin(angle)) as f32), z));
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
        triangles.push([(4 * n + 1) as u32, (3 * n + i) as u32, (3 * n + (i + 1) % n) as u32]);
    }
    TriMesh { positions, triangles }
}

#[test]
fn reconstructs_a_stepped_cylinder_with_different_tessellation_phases() {
    let mesh = phase_shifted_stepped_cylinder();
    let body = convert(&mesh, 0.05).unwrap();
    assert!(body.face_count() < 16, "{}", body.face_count());
    assert_eq!(cylinders(&body), 2);
    assert_volume(&body, 896. * PI, 0.03);
}

#[test]
fn rotated_f32_stepped_cylinder_preserves_the_analytic_shape() {
    let mut mesh = phase_shifted_stepped_cylinder();
    move_mesh(&mut mesh, 0.43, Vec3::new(13., -9., 7.), true);
    let body = convert(&mesh, 0.05).unwrap();
    assert!(body.face_count() < 16);
    assert_volume(&body, 896. * PI, 0.03);
}

#[test]
fn radial_damage_outside_tolerance_is_not_fitted() {
    let mut mesh = phase_shifted_stepped_cylinder();
    mesh.positions[0].x += 0.4;
    let original = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap().volume();
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_volume(&result.body, original, 1e-5);
}

/// A cap with a square hole keeps its boundary indices, excludes the hole and has area 100 - 16.
#[test]
fn cap_triangulation_preserves_holes_and_boundary_indices() {
    let points = [[0., 0.], [10., 0.], [10., 10.], [0., 10.], [3., 3.], [7., 3.], [7., 7.], [3., 7.]];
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
                    .filter(|&(u, v)| (u as usize == a && v as usize == b) || (u as usize == b && v as usize == a))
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
    assert!(cap::triangulate(&[[f64::NAN, 0.], [1., 0.], [0., 1.]], std::slice::from_ref(&(0..3))).is_none());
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
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_count(), 8);
    assert!(surface_kinds(&result.body).iter().all(|&s| s == "plane"));
    let body = result.body;
    assert_volume(&body, 4000. / 3., 1e-7);
}

#[test]
fn a_chamfered_part_keeps_one_face_per_flat() {
    let p = |x, y, z| Vec3::new(x, y, z);
    let faces = vec![
        vec![p(0., 0., 0.), p(20., 0., 0.), p(20., 10., 0.), p(10., 20., 0.), p(0., 20., 0.)],
        vec![p(0., 0., 0.), p(0., 0., 20.), p(0., 10., 20.), p(0., 20., 10.), p(0., 20., 0.)],
        vec![p(0., 0., 0.), p(20., 0., 0.), p(20., 0., 10.), p(10., 0., 20.), p(0., 0., 20.)],
        vec![p(20., 0., 0.), p(20., 10., 0.), p(20., 0., 10.)],
        vec![p(0., 20., 0.), p(10., 20., 0.), p(0., 20., 10.)],
        vec![p(0., 0., 20.), p(10., 0., 20.), p(0., 10., 20.)],
        vec![p(20., 10., 0.), p(10., 20., 0.), p(0., 20., 10.), p(0., 10., 20.), p(10., 0., 20.), p(20., 0., 10.)],
    ];
    let mesh = polyhedron(&faces, p(5., 5., 5.));
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_count(), 7);
    assert_volume(&result.body, 4000., 1e-6);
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
        mesh.positions.extend([o, o + u * 0.5, o + u, o + u + v * 0.5, o + u + v, o + u * 0.5 + v, o + v, o + v * 0.5, o + (u + v) * 0.5]);
        for i in 0..8 {
            mesh.triangles.push([n + 8, n + i, n + (i + 1) % 8]);
        }
    }
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    let body = faceted_of(&welded);
    assert_eq!(body.face_count(), 6);
    assert_eq!(body.edge_count(), 24);
    assert_volume(&body, 800., 1e-7);
}

#[test]
fn a_collinear_sliver_is_resolved_without_opening_a_closed_mesh() {
    let positions = vec![Vec3::ZERO, Vec3::new(10., 0., 0.), Vec3::new(0., 10., 0.), Vec3::new(0., 0., 10.), Vec3::new(5., 0., 0.)];
    let oriented = |mut t: [u32; 3]| {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        if (b - a).cross(c - a).dot((a + b + c) / 3. - Vec3::new(2.5, 2.5, 2.5)) < 0. {
            t.swap(1, 2);
        }
        t
    };
    let abc = oriented([0, 1, 2]);
    let abd = oriented([0, 1, 3]);
    let k = (0..3).find(|&k| [abc[k], abc[(k + 1) % 3]].iter().all(|v| *v == 0 || *v == 1)).unwrap();
    let (x, y) = (abc[k], abc[(k + 1) % 3]);
    let k = (0..3).find(|&k| abd[k] == y && abd[(k + 1) % 3] == x).unwrap();
    let r = abd[(k + 2) % 3];
    let mut triangles = vec![abc, oriented([0, 2, 3]), oriented([1, 2, 3]), [y, 4, r], [4, x, r]];
    assert!(reconstruct(&positions, &triangles, 0.05).is_err());
    triangles.push([x, 4, y]);
    let result = reconstruct(&positions, &triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_volume(&result.body, 1000. / 6., 1e-7);
}

/// A tetrahedron whose side `0`-`1` one face runs whole and the other split at two points, the
/// gap closed by two collinear slivers. One sliver's long side is a short side of the other, so it
/// has no triangle to split until the other is resolved, whichever order they are listed in (#25747).
#[test]
fn chained_collinear_slivers_are_resolved_in_either_order() {
    let positions = [Vec3::ZERO, Vec3::new(4., 0., 0.), Vec3::new(0., 4., 0.), Vec3::new(0., 0., 4.), Vec3::new(1., 0., 0.), Vec3::new(2., 0., 0.)];
    let solid = [[0, 2, 1], [0, 3, 2], [1, 2, 3], [0, 4, 3], [4, 5, 3], [5, 1, 3]];
    // `outer` lies on the whole side; `inner`'s long side is `outer`'s short side `0`-`5`.
    let (outer, inner) = ([0, 1, 5], [0, 5, 4]);
    for slivers in [[outer, inner], [inner, outer]] {
        let triangles: Vec<_> = solid.into_iter().chain(slivers).collect();
        let result = reconstruct(&positions, &triangles, 0.05).unwrap();
        assert_eq!(result.kind, ReconstructionKind::Faceted);
        assert_eq!(result.body.face_count(), 4);
        assert_volume(&result.body, 64. / 6., 1e-7);
    }
}

/// A 30 x 20 x 10 mm box whose edge `y = 0, z = 10` is split at `top` by the top face and at
/// `front` by the front face, the two joined by the zero-area triangles of `strip`, each given by
/// the `x` of its corners along that edge.
fn box_with_split_edge(top: &[f64], front: &[f64], strip: &[[f64; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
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
    let mut triangles = vec![[0, 3, 2], [0, 2, 1], [4, 6, 7], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7], [0, 1, 5]];
    // `4, 6, 7` is the top's other half; the rest of the top fans from corner 6.
    let top: Vec<u32> = [0.].iter().chain(top).chain(&[30.]).map(|&x| at(x)).collect();
    triangles.extend(top.windows(2).map(|w| [6, w[0], w[1]]));
    let front: Vec<u32> = [0.].iter().chain(front).chain(&[30.]).map(|&x| at(x)).collect();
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
        (&[6., 12.], &[18., 24.], &[[0., 18., 6.], [6., 18., 24.], [6., 24., 12.], [12., 24., 30.]]),
        (&[10.], &[20.], &[[0., 20., 10.], [10., 20., 30.]]),
        (&[8., 24.], &[16., 20.], &[[0., 16., 8.], [8., 16., 20.], [8., 20., 24.], [24., 20., 30.]]),
        (&[6.], &[], &[[0., 30., 6.]]),
        (&[5., 10., 15., 20.], &[], &[[0., 30., 5.], [5., 30., 10.], [10., 30., 15.], [15., 30., 20.]]),
    ];
    for (top, front, strip) in cases {
        let (positions, triangles) = box_with_split_edge(top, front, strip);
        let result = reconstruct(&positions, &triangles, 0.05).unwrap();
        assert_eq!(result.body.face_count(), 6, "{top:?} {front:?}");
        assert_volume(&result.body, 6000., 1e-6);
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
    let error = reconstruct(&positions, &triangles, 0.05).unwrap_err();
    assert!(matches!(error, ReconstructionError::MeshTopology { open: 4, nonmanifold: 0, inconsistent: 0, .. }), "{error}");
}

/// A repaired mesh's strips are left as they are: the box whose strip closes above is refused for
/// its open edges, and one without a strip still converts.
#[test]
fn strips_left_open_refuse_the_mesh_for_its_open_edges() {
    let strip = [[0., 18., 6.], [6., 18., 24.], [6., 24., 12.], [12., 24., 30.]];
    let (positions, triangles) = box_with_split_edge(&[6., 12.], &[18., 24.], &strip);
    let refused = reconstruct_with(&positions, &triangles, 0.05, Strips::LeaveOpen);
    assert!(matches!(refused, Err(ReconstructionError::MeshTopology { open: 1.., nonmanifold: 0, .. })), "{refused:?}");
    let (positions, triangles) = box_with_split_edge(&[], &[], &[]);
    let made = reconstruct_with(&positions, &triangles, 0.05, Strips::LeaveOpen).unwrap();
    assert_eq!(made.body.face_count(), 6);
    assert_volume(&made.body, 6000., 1e-6);
}

/// The same box with its corner at `x = 12` raised 1 mm: the triangles there have area, so they
/// are faces, not a strip. Moving a corner up 1 mm adds a third of the area, seen from above, of
/// the loop of its neighbours `(30, 20)`, `(6, 0)`, `(24, 0)`, `(30, 0)`, which is 240 mm2:
/// 80 mm3 more than the box.
#[test]
fn a_bent_edge_keeps_its_triangles() {
    let (mut positions, triangles) = box_with_split_edge(&[6., 12.], &[18., 24.], &[[0., 18., 6.], [6., 18., 24.], [6., 24., 12.], [12., 24., 30.]]);
    let raised = Vec3::new(12., 0., 10.);
    for p in positions.iter_mut().filter(|p| **p == raised) {
        p.z = 11.;
    }
    let result = reconstruct(&positions, &triangles, 0.05).unwrap();
    assert_volume(&result.body, 6080., 1e-6);
}

/// A closed tetrahedron with a fin on one edge: two triangles on the same three corners, running
/// opposite ways. The fin adds no surface and no volume, so it is removed and the tetrahedron
/// converts. The same triangle given twice the same way is not a fin, and stays refused.
#[test]
fn a_fin_of_two_opposite_triangles_is_removed() {
    let positions = vec![Vec3::ZERO, Vec3::new(10., 0., 0.), Vec3::new(0., 10., 0.), Vec3::new(0., 0., 10.), Vec3::new(5., 3., 3.)];
    let oriented = |mut t: [u32; 3]| {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        if (b - a).cross(c - a).dot((a + b + c) / 3. - Vec3::new(2.5, 2.5, 2.5)) < 0. {
            t.swap(1, 2);
        }
        t
    };
    let tetrahedron = vec![oriented([0, 1, 2]), oriented([0, 1, 3]), oriented([0, 2, 3]), oriented([1, 2, 3])];
    let mut fin = tetrahedron.clone();
    fin.extend([[0, 1, 4], [1, 0, 4]]);
    let result = reconstruct(&positions, &fin, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_count(), 4);
    assert_volume(&result.body, 1000. / 6., 1e-7);
    let mut twice = tetrahedron;
    twice.extend([[0, 1, 4], [0, 1, 4]]);
    let error = reconstruct(&positions, &twice, 0.05).unwrap_err();
    assert!(error.to_string().contains("closed and consistently oriented"));
}

/// A pyramid on a concave quadrilateral, its base split along the outside diagonal: the small
/// triangle lies inside the large one and faces the other way, a fold in the base plane.
/// Listed first, it must not join the large one as if it faced the same way.
///
/// Test change (round 25, scx sc-911 G14 [101], PF4610): the pin kept the two base triangles as
/// two overlapping faces (6 faces). Where they overlap they face opposite ways and cancel, so the
/// base is one face, the concave quadrilateral (0, 0), (5, 2), (10, 0), (5, 8): with the 4
/// sides, 5 faces, a manifold solid. scx cancels the fold exactly. The volume is unchanged.
#[test]
fn coplanar_triangles_facing_opposite_ways_stay_separate_faces() {
    let positions = vec![Vec3::ZERO, Vec3::new(5., 8., 0.), Vec3::new(10., 0., 0.), Vec3::new(5., 2., 0.), Vec3::new(5., 4., 6.)];
    let triangles = vec![[0, 2, 3], [0, 1, 2], [1, 0, 4], [2, 1, 4], [3, 2, 4], [0, 3, 4]];
    let result = reconstruct(&positions, &triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_count(), 5);
    // The base is the 40 mm2 triangle less the 10 mm2 one inside it; the apex is 6 mm above.
    assert_volume(&result.body, 30. * 6. / 3., 1e-7);
}

#[test]
fn faceted_cavities_and_disjoint_shells_retain_their_material() {
    let mut source = octahedron(10.);
    for (mut part, offset, cavity) in [(octahedron(2.), Vec3::ZERO, true), (octahedron(3.), Vec3::new(30., 0., 0.), false)] {
        let n = source.positions.len() as u32;
        source.positions.extend(part.positions.iter().map(|p| *p + offset));
        if cavity {
            for t in &mut part.triangles {
                t.swap(1, 2);
            }
        }
        source.triangles.extend(part.triangles.iter().map(|t| t.map(|i| i + n)));
    }
    let result = reconstruct(&source.positions, &source.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_volume(&result.body, 4. / 3. * (1000. - 8. + 27.), 1e-6);
}

#[test]
fn a_partial_cylinder_is_one_cylinder() {
    let mesh = prism(&[&notch()], 5.);
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Analytic);
    assert_eq!(cylinders(&result.body), 1);
    assert_volume(&result.body, (240. - 8. * PI) * 5., 0.01);
}

/// A cylinder's mesh with a rim of more points than the pin's quiet cap (`MAX_BOUNDARY`).
///
/// Test change (round 25, scx sc-911 G14 [180], PF4610): the pin stopped its analytic fit at a
/// fixed count of boundary points and kept the facets. scx has no such cap: the fit is charged
/// to the operation's work budget, and this rim (8193 points on the circle r 10) is well within
/// it, so the prism fits as what it is, one cylinder wall between two planes. The points lie on
/// the circle, so the fitted solid is the cylinder of radius 10 and height 3; its volume differs
/// from the polygon's by the circle's area past the 8193 chords, 100 (pi - 8193 sin(2 pi /
/// 8193) / 2), under 1e-5, inside the 0.05 fit tolerance's reach.
#[test]
fn an_analytic_cap_budget_keeps_the_original_closed_facets() {
    let outline = circular_points(Vec2::ZERO, 10., MAX_BOUNDARY + 1, 0.);
    let mesh = prism(&[&outline], 3.);
    assert!(mesh.triangles.len() < MAX_TRIANGLES);
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Analytic);
    assert_eq!(cylinders(&result.body), 1, "{:?}", surface_kinds(&result.body));
    assert_volume(&result.body, PI * 100. * 3., 1e-4);
}

/// A 12-sided hole of circumradius 1.02 in a 2 x 2 square crosses the square's walls: no fit of
/// it is a cylinder, so the body keeps the source facets.
///
/// Test change (round 26, solidcorex step 4, exact-value tests; scx PF4610): the outcome, not
/// the face count. The pin made 18 faces; scx leaves each cap annulus as two coplanar faces (20),
/// a split no geometry asks for (follow-up row to merge them). Checked instead: the kind, the
/// closed-form volume (the square less the 12-gon, 4 - 6 R^2 sin(pi/6), times 3), the full check,
/// and the shape the user sees: the faces lie on exactly 18 distinct planes, the 12 hole
/// facets', the 4 outer walls' and the 2 caps' (z 0 and 3), and every source facet lies in one of
/// them (its corners within 1e-9 of the plane, its normal along the plane's).
#[test]
fn a_fitted_hole_that_crosses_a_near_wall_keeps_its_source_facets() {
    let outer = rectangle(-1., -1., 2., 2.);
    let hole = circular_points(Vec2::ZERO, 1.02, 12, 0.5);
    let mesh = prism(&[&outer, &hole], 3.);
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    let expected = (4. - 6. * det::powi(1.02f64, 2) * det::sin(PI / 6.)) * 3.;
    assert_volume(&result.body, expected, 1e-7);
    assert_eq!(solidcraft_kernel::full_check_findings(&result.body).unwrap(), None);
    // Each face's plane as (unit normal, offset), the normal's sign fixed so planes compare
    // either way round.
    let view = result.body.view().unwrap();
    let mut planes: Vec<([f64; 3], f64)> = Vec::new();
    for f in 0..view.face_count() {
        let Some(Surface::Plane(p)) = view.surface(f) else { panic!("face {f} is not planar: {:?}", surface_kinds(&result.body)) };
        let (o, z) = (p.frame().origin(), p.frame().z().as_vec());
        let flip = if (z.x, z.y, z.z) < (0.0, 0.0, 0.0) { -1.0 } else { 1.0 };
        let n = [z.x * flip, z.y * flip, z.z * flip];
        let d = n[0] * o.x + n[1] * o.y + n[2] * o.z;
        let same =
            |(m, e): &([f64; 3], f64)| (m[0] - n[0]).abs() < 1e-9 && (m[1] - n[1]).abs() < 1e-9 && (m[2] - n[2]).abs() < 1e-9 && (e - d).abs() < 1e-9;
        if !planes.iter().any(same) {
            planes.push((n, d));
        }
    }
    assert_eq!(planes.len(), 12 + 4 + 2, "{planes:?}");
    for z in [0.0, 3.0] {
        assert!(planes.iter().any(|(n, d)| n[2].abs() > 1.0 - 1e-12 && (d - z * n[2]).abs() < 1e-9), "no cap at z {z}");
    }
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
        let (u, v) = (b - a, c - a);
        let cross = [u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x];
        let len = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
        let on = planes.iter().any(|(n, d)| {
            let along = (n[0] * cross[0] + n[1] * cross[1] + n[2] * cross[2]).abs() / len;
            along > 1.0 - 1e-9 && [a, b, c].iter().all(|q| (n[0] * q.x + n[1] * q.y + n[2] * q.z - d).abs() < 1e-9)
        });
        assert!(on, "the facet {:?} lies on no face's plane", [a, b, c]);
    }
}

#[test]
fn many_closed_components_are_not_an_analytic_component_budget_refusal() {
    let mut mesh = TriMesh::default();
    for i in 0..33 {
        let part = octahedron(1.);
        let offset = mesh.positions.len() as u32;
        mesh.positions.extend(part.positions.iter().map(|p| *p + Vec3::new(f64::from(i) * 4., 0., 0.)));
        mesh.triangles.extend(part.triangles.iter().map(|t| t.map(|j| j + offset)));
    }
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    assert_eq!(result.body.face_count(), 33 * 8);
    assert_volume(&result.body, 44., 1e-6);
}

#[test]
fn representable_large_offsets_keep_the_source_geometry() {
    let mut mesh = prism(&[&rectangle(0., 0., 10., 10.)], 10.);
    for p in &mut mesh.positions {
        p.x += 1_000_000_000.;
    }
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(welded.volume(), 1000.);
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.body.face_count(), 6);
    let view = result.body.view().unwrap();
    assert!((0..view.vertex_count()).all(|v| view.point(v).unwrap().x >= 1_000_000_000.));
}

/// Two independently sampled F32 shoulders use their shared cut-direction family
/// throughout recursive recovery, while all three walls remain certified cylinders.
#[test]
fn rotated_f32_parallel_shoulders_keep_their_analytic_contacts() {
    let n = 96usize;
    let mut mesh = TriMesh::default();
    for (radius, z, phase) in [(12., 0., 0.), (12., 4., 0.3), (10., 4., 0.7), (10., 7., 0.1), (8., 7., 0.8), (8., 10., 0.2)] {
        for i in 0..n {
            let angle = (i as f64 + phase) * TAU / n as f64;
            mesh.positions.push(Vec3::new(f64::from((radius * det::cos(angle)) as f32), f64::from((radius * det::sin(angle)) as f32), z));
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
        mesh.triangles.push([(6 * n) as u32, ((i + 1) % n) as u32, i as u32]);
        mesh.triangles.push([(6 * n + 1) as u32, (5 * n + i) as u32, (5 * n + (i + 1) % n) as u32]);
    }
    move_mesh(&mut mesh, 0.43, Vec3::new(13., -9., 7.), true);
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Analytic);
    assert_eq!(cylinders(&result.body), 3);
    assert!(result.body.face_count() < 24);
    assert_volume(&result.body, 1068. * PI, 0.04);
}

/// Add the surface patch bounded by `outlines` (an outline and its holes, in the patch's own 2D
/// coordinates) as its constrained triangulation, each node placed in 3D by `place`.
fn patch(mesh: &mut TriMesh, outlines: &[Vec<Vec2>], place: impl Fn(Vec2) -> Vec3) {
    let refs: Vec<&[Vec2]> = outlines.iter().map(Vec::as_slice).collect();
    let mut flat = TriMesh::default();
    cap_at(&mut flat, &refs, 0.);
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions.extend(flat.positions.iter().map(|p| place(Vec2::new(p.x, p.y))));
    mesh.triangles.extend(flat.triangles.iter().map(|t| t.map(|i| i + offset)));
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
    let (x_axis_z, y_axis_z) = if crossing { (height / 2., height / 2.) } else { (8., 22.) };
    // A point of the X bore's wall from its length round the bore and its x.
    let on_x_bore = |p: Vec2| {
        let angle = p.x / big;
        Vec3::new(p.y, depth / 2. + big * det::cos(angle), x_axis_z + big * det::sin(angle))
    };
    // Each angle round the X bore, with the half length along X of the opening there, if any.
    let mut angles: Vec<(f64, Option<f64>)> = (0..=192)
        .map(|i| {
            let angle = f64::from(i) * TAU / 192.;
            let across = big * det::sin(angle);
            let opening = (crossing && across.abs() < small).then(|| (det::powi(small, 2) - det::powi(across, 2)).sqrt());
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
    let ring: Vec<_> = angles.iter().skip(1).map(|&(angle, _)| angle * big).collect();
    for x in [0., 60.] {
        let hole = ring
            .iter()
            .map(|&s| {
                let p = on_x_bore(Vec2::new(s, x));
                Vec2::new(p.y, p.z)
            })
            .collect();
        patch(&mut mesh, &[rectangle(0., 0., depth, height).to_vec(), hole], |p| Vec3::new(x, p.x, p.y));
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
                    w.filter(|_| turn.abs() < FRAC_PI_2).map(|w| (turn, angle, w))
                })
                .collect();
            opening.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut rim: Vec<_> = opening.iter().map(|&(_, angle, w)| on_x_bore(Vec2::new(angle * big, 30. - w))).collect();
            rim.extend(opening.iter().rev().filter(|&&(_, _, w)| w > 0.).map(|&(_, angle, w)| on_x_bore(Vec2::new(angle * big, 30. + w))));
            walls.push((rim, end, None));
        }
    } else {
        let rim = circular_points(Vec2::new(30., y_axis_z), small, 96, 0.).iter().map(|p| Vec3::new(p.x, 0., p.y)).collect();
        walls.push((rim, depth, Some(0.)));
    }
    for (rim, end, start) in walls {
        let far: Vec<_> = rim.iter().map(|p| Vec3::new(p.x, end, p.z)).collect();
        let offset = u32::try_from(mesh.positions.len()).unwrap();
        let n = u32::try_from(rim.len()).unwrap();
        mesh.positions.extend(rim.iter().chain(&far));
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.triangles.extend([[offset + i, offset + j, offset + n + j], [offset + i, offset + n + j, offset + n + i]]);
        }
        for y in std::iter::once(end).chain(start) {
            let hole = far.iter().map(|p| Vec2::new(p.x, p.z)).collect();
            patch(&mut mesh, &[rectangle(0., 0., 60., height).to_vec(), hole], |p| Vec3::new(p.x, y, p.y));
        }
    }
    for z in [0., height] {
        patch(&mut mesh, &[rectangle(0., 0., 60., depth).to_vec()], |p| Vec3::new(p.x, p.y, z));
    }
    mesh
}

/// Round every coordinate to f32, as STL stores it.
fn to_f32(mesh: &mut TriMesh) {
    for p in &mut mesh.positions {
        *p = Vec3::new(f64::from(p.x as f32), f64::from(p.y as f32), f64::from(p.z as f32));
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
fn assert_bores(body: &Body, bores: &[(Vec3, Vec3, f64)], bound: f64, what: &str) {
    let mut found = vec![false; bores.len()];
    let view = body.view().unwrap();
    for f in 0..view.face_count() {
        let Some(Surface::Cylinder(c)) = view.surface(f) else { continue };
        let (o, z, radius) = (c.frame().origin(), *c.frame().z(), c.radius().mm());
        let o = Vec3::new(o.x, o.y, o.z);
        let z = Vec3::new(z.x, z.y, z.z);
        let ends = [o, o + z * 60.];
        let bore = bores
            .iter()
            .position(|&(point, direction, r)| (radius - r).abs() <= bound && ends.iter().all(|&p| (p - point).cross(direction).length() <= bound));
        let Some(bore) = bore else {
            panic!("{what}: a cylinder off every bore: {c:?}");
        };
        found[bore] = true;
    }
    assert!(found.iter().all(|&f| f), "{what}: {found:?}");
}

/// The regions and shells of a body: a solid with one connected boundary and no cavity has two
/// regions (the solid and the space round it) and a shell on each side of its boundary.
fn regions_and_shells(body: &Body) -> (usize, usize) {
    let view = body.view().unwrap();
    (view.region_count(), view.shell_count())
}

/// The material two perpendicular cylinders of radii `big` and `small` share when their axes
/// meet: 8 times the integral over 0..small of sqrt(small² - t²) sqrt(big² - t²) dt. With
/// t = small sin(u) the integrand is smooth, and Simpson's rule on 2000 steps takes it.
fn crossing_cylinders_volume(big: f64, small: f64) -> f64 {
    let steps = 2000;
    let h = FRAC_PI_2 / f64::from(steps);
    let f = |u: f64| det::powi(small, 2) * det::powi(det::cos(u), 2) * (det::powi(big, 2) - det::powi(small * det::sin(u), 2)).sqrt();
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

fn planes(body: &Body) -> usize {
    surface_kinds(body).iter().filter(|&&kind| kind == "plane").count()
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
        let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
        assert_eq!(result.kind, ReconstructionKind::Analytic, "{what}");
        let body = result.body;
        let (bore_faces, edges, vertices, expected) =
            if crossing { (3, 21, 14, block - bores + crossing_cylinders_volume(5., 4.)) } else { (2, 12 + 2 * 3, 8 + 2 * 2, block - bores) };
        assert_eq!(planes(&body), 6, "{what}: {:?}", surface_kinds(&body));
        assert_eq!(cylinders(&body), bore_faces, "{what}: {:?}", surface_kinds(&body));
        assert_eq!(body.face_count(), 6 + bore_faces, "{what}");
        assert_eq!(body.edge_count(), edges, "{what}");
        assert_eq!(body.vertex_count(), vertices, "{what}");
        assert_eq!(regions_and_shells(&body), (2, 2), "{what}");
        let bound = if f32_input { f32_volume_bound() } else { 1e-6 };
        assert_volume(&body, expected, bound);
        let (x_z, y_z) = if crossing { (15., 15.) } else { (8., 22.) };
        let bores = [(Vec3::new(0., 20., x_z), Vec3::X, 5.), (Vec3::new(30., 0., y_z), Vec3::Y, 4.)];
        let bound = if f32_input { f32_circle_bound() } else { 1e-9 };
        assert_bores(&body, &bores, bound, &what);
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
        let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
        assert_eq!(result.kind, ReconstructionKind::Analytic, "{what}");
        let body = result.body;
        assert_eq!(planes(&body), 6, "{what}: {:?}", surface_kinds(&body));
        assert_eq!(cylinders(&body), 3, "{what}: {:?}", surface_kinds(&body));
        assert_eq!(body.face_count(), 9, "{what}");
        assert_eq!(body.edge_count(), 23, "{what}");
        assert_eq!(body.vertex_count(), 15, "{what}");
        assert_eq!(regions_and_shells(&body), (2, 2), "{what}");
        let expected = block - bores + crossing_cylinders_volume(5., 4.);
        let bound = if f32_input { f32_volume_bound() } else { 1e-6 };
        assert_volume(&body, expected, bound);
        let bores = [(Vec3::new(0., 20., 15.), Vec3::X, 5.), (Vec3::new(30., 20., 0.), Vec3::Z, 4.)];
        let bound = if f32_input { f32_circle_bound() } else { 1e-9 };
        assert_bores(&body, &bores, bound, &what);
    }
}

/// A stop the caller asked for stays an error.
#[test]
fn a_stopped_reconstruction_is_cancelled() {
    let block = bored_block(true, 40., 30.);
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let error = stop.within(|| reconstruct(&block.positions, &block.triangles, 0.05)).unwrap_err();
    assert!(matches!(error, ReconstructionError::Cancelled), "{error}");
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
    let groove: Vec<Vec2> = std::iter::once(Vec2::new(21., 30.)).chain(bottom).chain(std::iter::once(Vec2::new(19., 30.))).collect();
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
        mesh.positions.extend([(*a, 0.), (*b, 0.), (*b, 60.), (*a, 60.)].map(|(p, x)| Vec3::new(x, p.x, p.y)));
        mesh.triangles.extend([[offset, offset + 1, offset + 2], [offset, offset + 2, offset + 3]]);
    }
    for (y, depth) in [(0., 19.), (21., 19.)] {
        patch(&mut mesh, &[rectangle(0., y, 60., depth).to_vec()], |p| Vec3::new(p.x, p.y, 30.));
    }
    patch(&mut mesh, &[rectangle(0., 0., 60., 40.).to_vec()], |p| Vec3::new(p.x, p.y, 0.));
    // The Y bore's wall and the faces y = 0 and y = 40 it opens on.
    let rim = circular_points(Vec2::new(30., 15.), 4., 96, 0.);
    let offset = u32::try_from(mesh.positions.len()).unwrap();
    let n = u32::try_from(rim.len()).unwrap();
    for y in [0., 40.] {
        mesh.positions.extend(rim.iter().map(|p| Vec3::new(p.x, y, p.y)));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.triangles.extend([[offset + i, offset + j, offset + n + j], [offset + i, offset + n + j, offset + n + i]]);
    }
    for y in [0., 40.] {
        patch(&mut mesh, &[rectangle(0., 0., 60., 30.).to_vec(), rim.clone()], |p| Vec3::new(p.x, y, p.y));
    }
    let welded = weld(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    let source = welded.volume();
    assert_volume(&result.body, source, source * 1e-8);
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
            Vec3::new(p.y, centre + big * det::cos(angle), axis_z + big * det::sin(angle))
        };
        // The turn from the side the opening faces, within half a turn either way.
        let turn = |angle: f64| (angle - near + PI).rem_euclid(TAU) - PI;
        let mut angles: Vec<(f64, Option<f64>)> = (0..=192)
            .map(|i| {
                let angle = f64::from(i) * TAU / 192.;
                let across = big * det::sin(angle);
                let opening = (turn(angle).abs() < FRAC_PI_2 && across.abs() < small).then(|| (det::powi(small, 2) - det::powi(across, 2)).sqrt());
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
        rings.push(angles.iter().skip(1).map(|&(angle, _)| angle * big).collect::<Vec<_>>());
        let mut opening: Vec<_> =
            angles.iter().skip(1).filter_map(|&(angle, w)| w.filter(|_| turn(angle).abs() < FRAC_PI_2).map(|w| (turn(angle), angle, w))).collect();
        opening.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut rim: Vec<_> = opening.iter().map(|&(_, angle, w)| on_bore(Vec2::new(angle * big, 30. - w))).collect();
        rim.extend(opening.iter().rev().filter(|&&(_, _, w)| w > 0.).map(|&(_, angle, w)| on_bore(Vec2::new(angle * big, 30. + w))));
        walls.push((rim, end));
    }
    for x in [0., 60.] {
        let mut outlines = vec![rectangle(0., 0., 40., 30.).to_vec()];
        for (ring, centre) in rings.iter().zip([13., 27.]) {
            outlines.push(
                ring.iter()
                    .map(|&s| {
                        let angle = s / big;
                        Vec2::new(centre + big * det::cos(angle), axis_z + big * det::sin(angle))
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
            mesh.triangles.extend([[offset + i, offset + j, offset + n + j], [offset + i, offset + n + j, offset + n + i]]);
        }
        let hole = far.iter().map(|p| Vec2::new(p.x, p.z)).collect();
        patch(&mut mesh, &[rectangle(0., 0., 60., 30.).to_vec(), hole], |p| Vec3::new(p.x, end, p.y));
    }
    for z in [0., 30.] {
        patch(&mut mesh, &[rectangle(0., 0., 60., 40.).to_vec()], |p| Vec3::new(p.x, p.y, z));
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
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_eq!(result.kind, ReconstructionKind::Faceted);
    let source = welded.volume();
    assert_volume(&result.body, source, source * 1e-8);
}

/// `part` raised by `lift` and added to `mesh` as a shell of its own.
fn add_shell(mesh: &mut TriMesh, part: &TriMesh, lift: f64) {
    let n = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions.extend(part.positions.iter().map(|p| *p + Vec3::new(0., 0., lift)));
    mesh.triangles.extend(part.triangles.iter().map(|t| t.map(|i| i + n)));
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
        let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
        let body = result.body;
        assert_eq!(regions_and_shells(&body), (2, 2), "{what}");
        assert_volume(&body, 800. + 108. * (height - shared), 1e-6);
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
    let result = reconstruct(&mesh.positions, &mesh.triangles, 0.05).unwrap();
    assert_volume(&result.body, 784. + 28. - 8., 1e-6);
}
