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
    build_with_bare_facets(&[], parts)
}

/// [`build_on_planes`] with `bare` facets on no surface, listed before the others.
fn build_with_bare_facets(bare: &Facets, parts: &[(&Facets, super::surface::Surface)]) -> brep::Brep {
    use super::fit::Fit;
    use super::paint::{Group, Painted};
    let (mut flat, mut groups): (Vec<f64>, _) = (bare.iter().flatten().flatten().copied().collect(), Vec::new());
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
    let painted = Painted {
        groups,
        owner: Vec::new(),
        fills: 0,
        second_opinions: 0,
        absorbed: 0,
        unpainted: 0,
        joined: 0,
        supergroups: Vec::new(),
        or_else: None,
    };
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

/// A 10 mm box whose side x = 10 has a needle step: along the line p-q inside it, r1 and r2 stand `h` proud, and two
/// facets square to the side fill the step. In order: the side's eight facets, the two of the step, the other five
/// sides' ten.
fn needle_step_box(h: f64) -> [Vec<[[f64; 3]; 3]>; 3] {
    let (p, q) = ([10.0, 4.1, 4.3], [10.0, 5.9, 4.7]);
    let proud = |t: f64| [10.0 + h, p[1] + t * (q[1] - p[1]), p[2] + t * (q[2] - p[2])];
    let (r1, r2) = (proud(1.0 / 3.0), proud(2.0 / 3.0));
    let (c00, c10, c01, c11) = ([10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [10.0, 0.0, 10.0], [10.0, 10.0, 10.0]);
    let (f00, f01) = ([0.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    let (t00, t01) = ([0.0, 0.0, 10.0], [0.0, 10.0, 10.0]);
    let side = vec![[c00, c10, r1], [c00, r1, p], [c10, r2, r1], [c10, q, r2], [c00, p, c01], [p, q, c11], [p, c11, c01], [q, c10, c11]];
    let step = vec![[p, r2, q], [p, r1, r2]];
    let rest = vec![
        [f00, f01, c10],
        [f00, c10, c00],
        [t00, c01, c11],
        [t00, c11, t01],
        [f00, t00, t01],
        [f00, t01, f01],
        [f00, c00, c01],
        [f00, c01, t00],
        [f01, t01, c11],
        [f01, c11, c10],
    ];
    [side, step, rest]
}

/// The volume inside a solid with straight edges, from its loops; every edge must run once each way (closed).
fn closed_volume(b: &brep::Brep) -> f64 {
    let mut runs = vec![(0, 0); b.edges.len()];
    let mut six = 0.0;
    for lp in b.faces.iter().flat_map(|f| &f.loops) {
        let points: Vec<[f64; 3]> = lp
            .iter()
            .map(|&(e, forward)| {
                if forward {
                    runs[e].0 += 1;
                    b.vertices[b.edges[e].start]
                } else {
                    runs[e].1 += 1;
                    b.vertices[b.edges[e].end]
                }
            })
            .collect();
        for w in points.windows(2).skip(1) {
            six += geom::dot(points[0], geom::cross(w[0], w[1]));
        }
    }
    assert!(runs.iter().all(|&r| r == (1, 1)), "every edge once each way: {runs:?}");
    six / 6.0
}

/// The step's two facets have all their corners on the side's surface: moved onto it, they fall on one line. The side
/// becomes facets instead and the step keeps its shape. The body is then the mesh, whose volume is the box's 1000 mm³
/// plus, over each side facet that reaches r1 or r2, its area in the side times the mean of its corners' heights:
/// (133/6 and 61/60 mm², a third of h) + (101/60 mm², two thirds) + (101/60 mm², a third) = 847/90 h mm³. The step's
/// own facets are square to the side and add none.
#[test]
fn a_step_its_surface_presses_onto_a_line_stays_facets() {
    let h = 0.01;
    let [side, step, rest] = needle_step_box(h);
    let plane = |origin: [f64; 3], normal: [f64; 3]| super::surface::Surface::Plane { origin, normal };
    let c = [0.0, 0.0, 0.0];
    let b = build_with_bare_facets(
        &step,
        &[
            (&side, plane([10.0, 0.0, 0.0], [1.0, 0.0, 0.0])),
            (&rest[0..2], plane(c, [0.0, 0.0, -1.0])),
            (&rest[2..4], plane([0.0, 0.0, 10.0], [0.0, 0.0, 1.0])),
            (&rest[4..6], plane(c, [-1.0, 0.0, 0.0])),
            (&rest[6..8], plane(c, [0.0, -1.0, 0.0])),
            (&rest[8..10], plane([0.0, 10.0, 0.0], [0.0, 1.0, 0.0])),
        ],
    );
    assert_eq!((b.surface_faces(), b.facet_faces(), b.demoted), (5, 10, 1));
    let volume = closed_volume(&b);
    assert!((volume - (1000.0 + 847.0 / 90.0 * h)).abs() < 1e-9, "volume {volume}");
    // every corner of a planar face is on its plane
    for f in &b.faces {
        let FaceSurface::Plane { frame } = f.surface else { panic!("a face off a plane") };
        for &(e, forward) in f.loops.iter().flatten() {
            let corner = if forward { b.edges[e].start } else { b.edges[e].end };
            let off = geom::dot(geom::sub(b.vertices[corner], frame.origin), frame.axis);
            assert!(off.abs() < 1e-9, "a corner {off} mm off its plane");
        }
    }
}

/// The same box painted by the fitter: it converts. No vertex is more than h from where the mesh has it or from the
/// side's plane, so the volume is within 100 mm² x 2 h of the box's.
#[test]
fn a_box_with_a_needle_step_converts() {
    let h = 0.01;
    let (mut positions, mut triangles): (Vec<[f64; 3]>, Vec<[u32; 3]>) = (Vec::new(), Vec::new());
    let [side, step, rest] = needle_step_box(h);
    for t in step.iter().chain(&side).chain(&rest) {
        triangles.push(t.map(|v| match positions.iter().position(|&q| q == v) {
            Some(i) => i as u32,
            None => {
                positions.push(v);
                positions.len() as u32 - 1
            }
        }));
    }
    let made = reconstruct(&positions, &triangles, 0.05).unwrap();
    let volume = closed_volume(&made.brep);
    assert!((volume - 1000.0).abs() < 200.0 * h, "volume {volume}");
}

/// A 20 mm square plate with a round boss of radius 4 and height `step` on it, `n` facets round.
fn plate_with_a_low_boss(step: f64, n: u32) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let (half, top) = (10.0, 3.175);
    let mut positions = Vec::new();
    for z in [0.0, top] {
        positions.extend([[-half, -half, z], [half, -half, z], [half, half, z], [-half, half, z]]);
    }
    for z in [top, top + step] {
        for i in 0..n {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            positions.push([4.0 * a.det_cos(), 4.0 * a.det_sin(), z]);
        }
    }
    positions.push([0.0, 0.0, top + step]);
    let (low, high, tip) = (8, 8 + n, 8 + 2 * n);
    let mut triangles = vec![[0, 2, 1], [0, 3, 2]];
    for k in 0..4 {
        let j = (k + 1) % 4;
        triangles.extend([[k, j, 4 + j], [k, 4 + j, 4 + k]]);
        // the plate's corner k is nearest the quarter of the rim about it
        let quarter = n / 4;
        let first = (k * quarter + n / 2) % n;
        for i in 0..quarter {
            let a = (first + i) % n;
            triangles.push([4 + k, low + (a + 1) % n, low + a]);
        }
        triangles.push([4 + k, 4 + j, low + (first + quarter) % n]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([[low + i, low + j, high + j], [low + i, high + j, high + i], [tip, high + i, high + j]]);
    }
    (positions, triangles)
}

/// #28876: one plane holds the plate's top and the end of a boss lower than the tolerance, which left the boss's wall
/// with no height and its two rims in one place. Each flat face is on its own plane, and the boss keeps its height.
#[test]
fn a_boss_lower_than_the_tolerance_keeps_its_height() {
    for step in [0.01, 0.025, 0.04, 0.06] {
        let (positions, triangles) = plate_with_a_low_boss(step, 64);
        let b = reconstruct(&positions, &triangles, 0.05).unwrap().brep;
        assert_eq!((b.surface_faces(), b.facet_faces(), b.demoted), (8, 0, 0), "step {step}");
        let mut heights: Vec<f64> = b
            .faces
            .iter()
            .filter_map(|f| match f.surface {
                FaceSurface::Plane { frame } if frame.axis[2] > 0.5 => Some(frame.origin[2]),
                _ => None,
            })
            .collect();
        heights.sort_by(f64::total_cmp);
        assert!((heights[0] - 3.175).abs() < 1e-9 && (heights[1] - 3.175 - step).abs() < 1e-9, "step {step}: {heights:?}");
        // the rims are where their planes are
        let on = |z: f64| b.vertices.iter().filter(|v| (v[2] - z).abs() < 1e-9).count();
        assert_eq!((on(0.0), on(3.175), on(3.175 + step)), (4, 5, 1), "step {step}: {:?}", b.vertices);
        // a solid said to meet within more than half the step is read with its two rims in one place
        let (least, most) = if step < 0.05 { (0.2 * step, 0.3 * step) } else { (0.049, 0.051) };
        assert!((least..most).contains(&b.tolerance), "step {step}: {}", b.tolerance);
    }
}

/// #28876: the same with a square boss, whose four walls are all pressed flat at once: each wall stays one flat face.
#[test]
fn a_square_boss_lower_than_the_tolerance_keeps_its_walls() {
    // 0.2 mm is above the tolerance: what the lower ones have to come out as.
    for step in [0.2, 0.04, 0.025] {
        let (positions, triangles) = plate_with_a_low_boss(step, 4);
        let b = reconstruct(&positions, &triangles, 0.05).unwrap().brep;
        assert_eq!((b.surface_faces(), b.facet_faces(), b.demoted), (11, 0, 0), "step {step}");
    }
}

/// A shaft of radius 14.98, a ball's zone, and a round of 3.039 mm up to a thinner shaft. Ball and round meet in two
/// circles. The mesh has the edge between them on the one of radius 12.1277, `sqrt(15.014895² - (14.093365 - 5.240927)²)`,
/// and it came out on the other, of radius 9.1687: the solid had the right surfaces and 1.3 % too little volume.
#[test]
fn the_edge_of_a_ball_and_a_round_is_on_the_right_one_of_their_two_circles() {
    // the ball's middle and radius, and the round's foot, which is on the ball, its middle circle and its size
    let (middle, ball) = (5.240927_f64, 15.014895_f64);
    let (foot, inner, size) = (14.093365_f64, 9.088713_f64, 3.039_f64);
    let mut rings = vec![(0.0, 14.98)];
    let (from, to) = (((6.264 - middle) / ball).det_asin(), ((foot - middle) / ball).det_asin());
    rings.extend((0..=8).map(|i| {
        let (sin, cos) = (from + (to - from) * f64::from(i) / 8.0).det_sin_cos();
        (middle + ball * sin, ball * cos)
    }));
    rings.extend((1..=12).map(|i| {
        let (sin, cos) = (std::f64::consts::FRAC_PI_2 * f64::from(i) / 12.0).det_sin_cos();
        (foot + size * sin, inner + size * cos)
    }));
    let top = foot + size + 2.063;
    rings.push((top, inner));
    let n = 96;
    let mut positions: Vec<[f64; 3]> = Vec::new();
    for &(z, r) in &rings {
        positions.extend((0..n).map(|i| {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
            [r * cos, r * sin, z]
        }));
    }
    let last = n * (rings.len() as u32 - 1);
    positions.extend([[0.0; 3], [0.0, 0.0, top]]);
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    for i in 0..n {
        let k = (i + 1) % n;
        for a in (0..last).step_by(n as usize) {
            triangles.extend([[a + i, a + k, a + n + k], [a + i, a + n + k, a + n + i]]);
        }
        triangles.extend([[last + n, k, i], [last + n + 1, last + i, last + k]]);
    }
    let made = reconstruct(&positions, &triangles, 0.05).unwrap();
    let mut circles: Vec<f64> = Vec::new();
    for e in &made.brep.edges {
        let brep::EdgeCurve::Circle { radius, .. } = e.curve else { panic!("an edge that is no circle") };
        circles.push(radius);
    }
    circles.sort_by(f64::total_cmp);
    let rim = (ball * ball - (foot - middle) * (foot - middle)).sqrt();
    assert!((rim - 12.1277).abs() < 1e-4, "{rim}");
    let want = [inner, inner, rim, 14.98, 14.98];
    assert!(circles.len() == 5 && circles.iter().zip(want).all(|(got, want)| (got - want).abs() < 0.01), "{circles:?}, not {want:?}");
}

/// Closed shaft mesh of `(z, r)` rings, `n` points per ring, capped at both ends.
fn turned_mesh(rings: &[(f64, f64)], n: u32) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let mut positions = Vec::new();
    for &(z, r) in rings {
        for i in 0..n {
            let (s, c) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).det_sin_cos();
            positions.push([r * c, r * s, z]);
        }
    }
    let m = rings.len() as u32;
    let (bottom, top) = (m * n, m * n + 1);
    positions.push([0.0, 0.0, rings[0].0]);
    positions.push([0.0, 0.0, rings[rings.len() - 1].0]);
    let mut triangles = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        for row in 0..m - 1 {
            let (a, b) = (row * n, (row + 1) * n);
            triangles.push([a + i, a + j, b + j]);
            triangles.push([a + i, b + j, b + i]);
        }
        triangles.push([bottom, j, i]);
        triangles.push([top, (m - 1) * n + i, (m - 1) * n + j]);
    }
    (positions, triangles)
}

/// #41169: a straight foot in one row of facets below a ball whose middle sits about half-way up
/// the foot has both end circles on the ball within tolerance, while the middles of the foot's
/// sides lie well inside the ball. It must be reconstructed as a cylinder, a sphere, and two
/// planes, never one sphere swallowing the foot.
#[test]
fn a_shafts_straight_foot_under_a_ball_stays_a_cylinder() {
    let build = |r_foot: f64, h_foot: f64, r_ball: f64, z_center: f64, top_deg: f64, rows: u32| -> Vec<(f64, f64)> {
        let low_rad = ((h_foot - z_center) / r_ball).det_asin();
        let high_rad = top_deg.to_radians();
        let mut rings = vec![(0.0, r_foot)];
        for k in 0..=rows {
            let a = low_rad + (high_rad - low_rad) * f64::from(k) / f64::from(rows);
            let (s, c) = a.det_sin_cos();
            rings.push((z_center + r_ball * s, r_ball * c));
        }
        rings
    };
    let cases = [
        // #41169 main repro
        ("issue_41169", 23.299, 7.364, 23.595, 3.638_329, 43.0, 9, 96u32),
        // #41169 comment 1 (ball center exactly half-way up foot)
        ("comment_1", 30.0, 9.58, 30.38, 4.79, 45.0, 9, 96u32),
        // #41169 comment 2 (ball center exactly half-way up foot)
        ("comment_2", 12.0, 3.81, 12.15, 1.905, 40.0, 9, 96u32),
        // Coarser ring count where circumferential crease (15 deg) exceeds foot/ball seam (11 deg)
        ("coarse_24", 23.299, 7.364, 23.595, 3.638_329, 43.0, 9, 24u32),
    ];
    for (name, r_foot, h_foot, r_ball, z_c, top_deg, rows, n) in cases {
        let rings = build(r_foot, h_foot, r_ball, z_c, top_deg, rows);
        for upside_down in [false, true] {
            let (bottom, top) = (rings[0].0, rings[rings.len() - 1].0);
            let used: Vec<(f64, f64)> = if upside_down { rings.iter().map(|&(z, r)| (bottom + top - z, r)).collect() } else { rings.clone() };
            let (positions, mut triangles) = turned_mesh(&used, n);
            if upside_down {
                for t in &mut triangles {
                    t.swap(1, 2);
                }
            }
            let made = reconstruct(&positions, &triangles, 0.05).unwrap();
            let faces = &made.brep.faces;
            let cyls: Vec<f64> = faces
                .iter()
                .filter_map(|f| match f.surface {
                    FaceSurface::Cylinder { radius, .. } => Some(radius),
                    _ => None,
                })
                .collect();
            let spheres: Vec<f64> = faces
                .iter()
                .filter_map(|f| match f.surface {
                    FaceSurface::Sphere { radius, .. } => Some(radius),
                    _ => None,
                })
                .collect();
            let planes = faces.iter().filter(|f| matches!(f.surface, FaceSurface::Plane { .. })).count();
            assert_eq!(
                (cyls.len(), spheres.len(), planes, faces.len()),
                (1, 1, 2, 4),
                "{name} (upside_down={upside_down}): got cyls={cyls:?}, spheres={spheres:?}, planes={planes}, total={}",
                faces.len()
            );
            assert!((cyls[0] - r_foot).abs() < 1e-3, "{name} (upside_down={upside_down}): cyl radius {} vs {r_foot}", cyls[0]);
            assert!((spheres[0] - r_ball).abs() < 1e-3, "{name} (upside_down={upside_down}): sphere radius {} vs {r_ball}", spheres[0]);
            assert_eq!(made.also_round, 0, "{name} (upside_down={upside_down}): unexpected also_round");
        }
    }

    // Upside down and rigidly rotated + translated: same cylinder, sphere, and two planes.
    let rings = build(23.299, 7.364, 23.595, 3.638_329, 43.0, 9);
    let flipped: Vec<(f64, f64)> = rings.iter().rev().map(|&(z, r)| (rings[rings.len() - 1].0 - z, r)).collect();
    let (positions, triangles) = turned_mesh(&flipped, 96);
    // Rotate by 90 deg about X then translate by (10, -5, 3).
    let tilted: Vec<[f64; 3]> = positions.iter().map(|&[x, y, z]| [x + 10.0, -z - 5.0, y + 3.0]).collect();
    let made = reconstruct(&tilted, &triangles, 0.05).unwrap();
    let cyls = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Cylinder { .. })).count();
    let spheres = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Sphere { .. })).count();
    let planes = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Plane { .. })).count();
    assert_eq!((cyls, spheres, planes, made.brep.faces.len()), (1, 1, 2, 4), "tilted flipped");

    // Tapered cone foot under a ball whose both end circles lie on the ball: cone + sphere + 2 planes.
    let cone_low = (-12.0_f64).to_radians().det_sin_cos();
    let mut cone_rings = vec![(3.638_329 + 23.595 * cone_low.0, 23.595 * cone_low.1)];
    cone_rings.extend_from_slice(&rings[1..]);
    let (positions, triangles) = turned_mesh(&cone_rings, 96);
    let made = reconstruct(&positions, &triangles, 0.05).unwrap();
    let cones = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Cone { .. })).count();
    let spheres = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Sphere { .. })).count();
    let planes = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Plane { .. })).count();
    assert_eq!((cones, spheres, planes, made.brep.faces.len()), (1, 1, 2, 4), "cone foot under ball");

    // Straight foot under a torus whose tube centre sits half-way up the foot: cylinder + torus + 2 planes.
    let (major, minor) = (5.0, 20.0);
    let low_rad = 10.0_f64.to_radians();
    let high_rad = 45.0_f64.to_radians();
    let r_foot = major + minor * low_rad.det_cos();
    let z_c = minor * low_rad.det_sin();
    let mut torus_rings = vec![(0.0, r_foot)];
    for k in 0..=9u32 {
        let a = low_rad + (high_rad - low_rad) * f64::from(k) / 9.0;
        let (s, c) = a.det_sin_cos();
        torus_rings.push((z_c + minor * s, major + minor * c));
    }
    let (positions, triangles) = turned_mesh(&torus_rings, 96);
    let made = reconstruct(&positions, &triangles, 0.05).unwrap();
    let cyls = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Cylinder { .. })).count();
    let tori = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Torus { .. })).count();
    let planes = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Plane { .. })).count();
    assert_eq!((cyls, tori, planes, made.brep.faces.len()), (1, 1, 2, 4), "straight foot under torus");

    // Negative check: a multi-row ball with a cut-short last row stays one sphere + two planes.
    let short_ball: Vec<(f64, f64)> = [15.0_f64, 30.0, 45.0, 60.0, 65.4]
        .into_iter()
        .map(|deg| {
            let (s, c) = deg.to_radians().det_sin_cos();
            (14.71 * s, 14.71 * c)
        })
        .collect();
    let (positions, triangles) = turned_mesh(&short_ball, 24);
    let made = reconstruct(&positions, &triangles, 0.05).unwrap();
    let spheres = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Sphere { .. })).count();
    let planes = made.brep.faces.iter().filter(|f| matches!(f.surface, FaceSurface::Plane { .. })).count();
    assert_eq!((spheres, planes, made.brep.faces.len()), (1, 2, 3), "ball with cut-short last row");
}
