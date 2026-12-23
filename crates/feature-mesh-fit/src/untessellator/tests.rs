use super::brep::FaceSurface;
use super::*;
use cad_geom::det::DetMath;

/// A closed cylinder of `radius` and `height` along z, `n` facets round, outward-facing.
fn cylinder(radius: f64, height: f64, n: u32) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let mut positions = Vec::new();
    for z in [0.0, height] {
        for i in 0..n {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            positions.push([radius * a.det_cos(), radius * a.det_sin(), z]);
        }
    }
    positions.push([0.0, 0.0, 0.0]);
    positions.push([0.0, 0.0, height]);
    let (bottom, top) = (2 * n, 2 * n + 1);
    let mut triangles = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.push([i, j, n + j]);
        triangles.push([i, n + j, n + i]);
        triangles.push([bottom, j, i]);
        triangles.push([top, n + i, n + j]);
    }
    (positions, triangles)
}

#[test]
fn a_tessellated_cylinder_is_fitted_a_cylinder_and_two_planes() {
    let (radius, height) = (10.0, 20.0);
    let (positions, triangles) = cylinder(radius, height, 64);
    let made = reconstruct(&positions, &triangles, 0.01).unwrap();
    let faces = &made.brep.faces;
    let cylinder_radius: Vec<f64> = faces
        .iter()
        .filter_map(|f| match f.surface {
            FaceSurface::Cylinder { radius, .. } => Some(radius),
            _ => None,
        })
        .collect();
    let planes = faces.iter().filter(|f| matches!(f.surface, FaceSurface::Plane { .. })).count();
    assert_eq!((cylinder_radius.len(), planes, faces.len()), (1, 2, 3));
    assert!((cylinder_radius[0] - radius).abs() < 1e-3, "radius {}", cylinder_radius[0]);
    assert_eq!((made.brep.surface_faces(), made.brep.facet_faces(), made.brep.bodies), (3, 0, 1));
}

/// The mesh's own volume, and a bound on what lies between it and its solid. The prism on a regular n-gon of radius
/// r has the area n/2 r² sin(2π/n), the cylinder π r². The bound holds the difference and is no looser than ten times
/// it plus what the tolerance gives over the whole surface, however long the cylinder's facets are.
#[test]
fn the_volume_gap_of_a_tessellated_cylinder_bounds_its_facets_error() {
    let (radius, n, tolerance) = (10.0, 64u32, 0.001);
    for height in [20.0, 2000.0] {
        let (positions, triangles) = cylinder(radius, height, n);
        let made = reconstruct(&positions, &triangles, tolerance).unwrap().brep;
        let turn = std::f64::consts::TAU / f64::from(n);
        let prism = 0.5 * f64::from(n) * radius * radius * turn.det_sin() * height;
        let missing = std::f64::consts::PI * radius * radius * height - prism;
        assert!((made.mesh_volume - prism).abs() < 1e-9 * prism, "{} against {prism}", made.mesh_volume);
        let surface = std::f64::consts::TAU * radius * (radius + height);
        // the tolerance for the solid itself, for how far the fit is off the vertices, and for how far they moved
        assert!(made.volume_gap > missing, "{} under {missing}", made.volume_gap);
        assert!(made.volume_gap < 10.0 * missing + 3.0 * made.tolerance * surface, "{} for {missing}", made.volume_gap);
    }
}

type Facets = [[[f64; 3]; 3]];

/// The solid of facets painted on surfaces: each part is its facets and the surface they were fitted, at 0.05 mm.
fn build_on_planes(parts: &[(&Facets, super::surface::Surface)]) -> brep::Brep {
    use super::fit::Fit;
    use super::paint::{Group, Painted};
    let (mut flat, mut groups) = (Vec::new(), Vec::new());
    for (id, (tris, surface)) in parts.iter().enumerate() {
        let first = flat.len() / 9;
        flat.extend(tris.iter().flatten().flatten());
        let fit = Fit { surface: *surface, residual: 0.0, score: f64::INFINITY, axis_cost: f64::INFINITY, start_only: false, rel_residual: 0.0 };
        groups.push(Group {
            id,
            tris: (first..first + tris.len()).collect(),
            painted: Some(surface.kind()),
            kind: Some(surface.kind()),
            fit: Some(fit),
            max_deviation: 0.0,
            typed_by: "test",
            supergroup: None,
            freeform: None,
        });
    }
    let mut mesh = mesh::Mesh::new(flat).unwrap();
    mesh.set_tolerance(0.05).unwrap();
    let painted = Painted { groups, owner: Vec::new(), fills: 0, second_opinions: 0, absorbed: 0, unpainted: 0, joined: 0, supergroups: Vec::new() };
    brep::build(&mesh, &painted).unwrap()
}

fn edge_gap(b: &brep::Brep, e: &brep::Edge) -> f64 {
    let (p, q) = (b.vertices[e.start], b.vertices[e.end]);
    ((p[0] - q[0]).det_powi(2) + (p[1] - q[1]).det_powi(2) + (p[2] - q[2]).det_powi(2)).sqrt()
}

/// A 10 mm box whose side x = 10 holds, at its foot, a needle facet 0.02 mm wide painted on a plane of its own
/// turned 1e-4 rad from the side's (as a sliver of a drafted wall gets a cone of its own). The needle's two foot
/// corners lie on the floor and on both near-equal planes, which meet in one point: moved there, the edges
/// between them would have no length. The needle becomes a facet instead, and its corners stay apart.
#[test]
fn a_sliver_whose_corners_its_surfaces_pin_together_becomes_a_facet() {
    use super::surface::Surface;
    let (b1, b2, apex) = ([10.0, 5.0, 0.0], [10.0, 5.02, 0.0], [10.0, 5.01, 1.5]);
    let (c00, c10, c01, c11) = ([10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [10.0, 0.0, 10.0], [10.0, 10.0, 10.0]);
    let (f00, f01) = ([0.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    let (t00, t01) = ([0.0, 0.0, 10.0], [0.0, 10.0, 10.0]);
    let side = [[c00, b1, apex], [c00, apex, c01], [b2, c10, apex], [apex, c10, c11], [apex, c11, c01]];
    let needle = [[b1, b2, apex]];
    let floor = [[f00, b1, c00], [f00, b2, b1], [f00, f01, b2], [f01, c10, b2]];
    let top = [[t00, c01, c11], [t00, c11, t01]];
    let back = [[f00, t00, t01], [f00, t01, f01]];
    let front = [[f00, c00, c01], [f00, c01, t00]];
    let far = [[f01, t01, c11], [f01, c11, c10]];
    let e: f64 = 1e-4;
    let plane = |origin: [f64; 3], normal: [f64; 3]| Surface::Plane { origin, normal };
    let b = build_on_planes(&[
        (&side, plane(c00, [1.0, 0.0, 0.0])),
        (&needle, plane(apex, [e.det_cos(), e.det_sin(), 0.0])),
        (&floor, plane(f00, [0.0, 0.0, -1.0])),
        (&top, plane(t00, [0.0, 0.0, 1.0])),
        (&back, plane(f00, [-1.0, 0.0, 0.0])),
        (&front, plane(f00, [0.0, -1.0, 0.0])),
        (&far, plane(f01, [0.0, 1.0, 0.0])),
    ]);
    // no edge between two vertices has lost its length, and the needle's foot keeps its 0.02 mm
    let collapsed = b.edges.iter().filter(|e| e.start != e.end && edge_gap(&b, e) < 1e-6).count();
    assert_eq!(collapsed, 0, "edges between two vertices with no length");
    assert!(b.edges.iter().any(|e| (edge_gap(&b, e) - 0.02).abs() < 1e-9), "the needle's foot");
    assert_eq!((b.surface_faces(), b.facet_faces(), b.demoted), (6, 1, 1));
}

/// The same box with the needle in the middle of its side, away from every edge, on a plane turned 1e-4 rad about
/// the needle's own length. Its three vertices lie on the two near-equal planes alone, which meet in the line down
/// its middle: moved there, its boundary would run up that line and back, a loop round nothing (which would be
/// taken for a whole circle). The needle becomes a facet instead, and keeps its three corners and its width.
#[test]
fn a_sliver_whose_surfaces_press_its_boundary_flat_becomes_a_facet() {
    use super::surface::Surface;
    let (p, q, apex) = ([10.0, 5.0, 4.0], [10.0, 5.02, 4.0], [10.0, 5.01, 5.5]);
    let (c00, c10, c01, c11) = ([10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [10.0, 0.0, 10.0], [10.0, 10.0, 10.0]);
    let (f00, f01) = ([0.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    let (t00, t01) = ([0.0, 0.0, 10.0], [0.0, 10.0, 10.0]);
    let side = [[c00, c10, q], [c00, q, p], [c10, c11, apex], [c10, apex, q], [c11, c01, apex], [c01, c00, p], [c01, p, apex]];
    let needle = [[p, q, apex]];
    let floor = [[f00, f01, c10], [f00, c10, c00]];
    let top = [[t00, c01, c11], [t00, c11, t01]];
    let back = [[f00, t00, t01], [f00, t01, f01]];
    let front = [[f00, c00, c01], [f00, c01, t00]];
    let far = [[f01, t01, c11], [f01, c11, c10]];
    let e: f64 = 1e-4;
    let plane = |origin: [f64; 3], normal: [f64; 3]| Surface::Plane { origin, normal };
    let b = build_on_planes(&[
        (&side, plane(c00, [1.0, 0.0, 0.0])),
        (&needle, plane(apex, [e.det_cos(), e.det_sin(), 0.0])),
        (&floor, plane(f00, [0.0, 0.0, -1.0])),
        (&top, plane(t00, [0.0, 0.0, 1.0])),
        (&back, plane(f00, [-1.0, 0.0, 0.0])),
        (&front, plane(f00, [0.0, -1.0, 0.0])),
        (&far, plane(f01, [0.0, 1.0, 0.0])),
    ]);
    assert_eq!((b.surface_faces(), b.facet_faces(), b.demoted), (6, 1, 1));
    // the needle's foot keeps its 0.02 mm, and its sides their length
    let lengths: Vec<f64> = b.edges.iter().filter(|e| e.start != e.end).map(|e| edge_gap(&b, e)).collect();
    assert!(lengths.iter().any(|l| (l - 0.02).abs() < 1e-9), "the needle's foot: {lengths:?}");
    let side_length = (1.5f64.det_powi(2) + 0.01f64.det_powi(2)).sqrt();
    assert_eq!(lengths.iter().filter(|l| (**l - side_length).abs() < 1e-9).count(), 2, "the needle's sides: {lengths:?}");
}

/// A 10 mm box with a chamfer 0.02 mm wide between its side x = 10 and its top: a real face, narrower than the
/// tolerance. Its surfaces meet in four distinct points, so its corners stay where they are, 0.02 * sqrt(2) mm
/// apart across it, and it keeps its plane: only a face with nothing left between its corners becomes facets.
#[test]
fn a_face_narrower_than_the_tolerance_whose_corners_stay_apart_keeps_its_surface() {
    use super::surface::Surface;
    let w = 0.02;
    let (f00, c00, s0, u0, t00) = ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 10.0 - w], [10.0 - w, 0.0, 10.0], [0.0, 0.0, 10.0]);
    let (f01, c10, s1, u1, t01) = ([0.0, 10.0, 0.0], [10.0, 10.0, 0.0], [10.0, 10.0, 10.0 - w], [10.0 - w, 10.0, 10.0], [0.0, 10.0, 10.0]);
    let side = [[c00, c10, s1], [c00, s1, s0]];
    let chamfer = [[s0, s1, u1], [s0, u1, u0]];
    let top = [[t00, u0, u1], [t00, u1, t01]];
    let floor = [[f00, f01, c10], [f00, c10, c00]];
    let back = [[f00, t00, t01], [f00, t01, f01]];
    let front = [[f00, c00, s0], [f00, s0, u0], [f00, u0, t00]];
    let far = [[f01, t01, u1], [f01, u1, s1], [f01, s1, c10]];
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let plane = |origin: [f64; 3], normal: [f64; 3]| Surface::Plane { origin, normal };
    let b = build_on_planes(&[
        (&side, plane(c00, [1.0, 0.0, 0.0])),
        (&chamfer, plane(s0, [h, 0.0, h])),
        (&top, plane(t00, [0.0, 0.0, 1.0])),
        (&floor, plane(f00, [0.0, 0.0, -1.0])),
        (&back, plane(f00, [-1.0, 0.0, 0.0])),
        (&front, plane(f00, [0.0, -1.0, 0.0])),
        (&far, plane(f01, [0.0, 1.0, 0.0])),
    ]);
    assert_eq!((b.surface_faces(), b.facet_faces(), b.demoted), (7, 0, 0));
    let across = b.edges.iter().filter(|e| (edge_gap(&b, e) - w * std::f64::consts::SQRT_2).abs() < 1e-9).count();
    assert_eq!(across, 2, "the chamfer's two ends");
}

#[test]
fn hostile_meshes_are_refused_not_panicked_on() {
    let (positions, triangles) = cylinder(1.0, 1.0, 8);
    assert!(reconstruct(&positions, &[], 0.01).is_err());
    assert!(reconstruct(&positions, &[[0, 1, 99]], 0.01).is_err());
    assert!(reconstruct(&positions, &triangles, f64::NAN).is_err());
    assert!(reconstruct(&positions, &triangles, 0.0).is_err());
    let mut bad = positions.clone();
    bad[0] = [f64::NAN, 0.0, 0.0];
    assert!(reconstruct(&bad, &triangles, 0.01).is_err());
    // open: the top cap left out
    let open: Vec<[u32; 3]> = triangles.iter().enumerate().filter(|(k, _)| k % 4 != 3).map(|(_, t)| *t).collect();
    assert!(reconstruct(&positions, &open, 0.01).is_err());
    // every vertex on one point: no extent
    let flat = vec![[1.0, 1.0, 1.0]; 3];
    assert!(reconstruct(&flat, &[[0, 1, 2]], 0.01).is_err());
}

/// A pin of radius 0.051 mm and 10 mm long, eight facets round, on its exact cylinder and cap planes at a tolerance of 0.05 mm:
/// each rim is a loop narrower than the tolerance (twice the octagon's area over its length is 0.047 mm), but the
/// surfaces leave it where the mesh had it, so nothing is pressed flat and all three faces keep their surfaces.
#[test]
fn a_rim_as_small_as_the_tolerance_that_its_surfaces_leave_alone_keeps_its_faces() {
    use super::surface::Surface;
    let (radius, height) = (0.051, 10.0);
    let (positions, triangles) = cylinder(radius, height, 8);
    let facets = |keep: &dyn Fn(usize) -> bool| -> Vec<[[f64; 3]; 3]> {
        triangles.iter().enumerate().filter(|&(i, _)| keep(i)).map(|(_, t)| t.map(|v| positions[v as usize])).collect()
    };
    let (side, bottom, top) = (facets(&|i| i % 4 < 2), facets(&|i| i % 4 == 2), facets(&|i| i % 4 == 3));
    let b = build_on_planes(&[
        (&side, Surface::Cylinder { axis: [0.0, 0.0, 1.0], point: [0.0, 0.0, 0.0], radius }),
        (&bottom, Surface::Plane { origin: [0.0, 0.0, 0.0], normal: [0.0, 0.0, -1.0] }),
        (&top, Surface::Plane { origin: [0.0, 0.0, height], normal: [0.0, 0.0, 1.0] }),
    ]);
    assert_eq!((b.surface_faces(), b.facet_faces(), b.bodies), (3, 0, 1));
}
