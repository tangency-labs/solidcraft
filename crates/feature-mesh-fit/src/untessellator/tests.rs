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

/// A box corner's round, a ball's eighth between three planes it touches: its three corners are on the ball's
/// own x, y and z directions, so an upright axis has its pole on one of them and its seam along the edge from
/// there to the x one. The ball is turned to keep both clear: its poles 15 degrees or more from every point of
/// the face, and the seam's half of the ball behind it.
#[test]
fn a_corner_rounds_poles_and_seam_are_clear_of_its_face() {
    let (n, centre, radius) = (8u32, [3.0, -2.0, 7.0], 5.0);
    let at = |i: u32, j: u32| {
        let p = [f64::from(i), f64::from(j), f64::from(n - i - j)];
        geom::add(centre, geom::scale(geom::normalize(p), radius))
    };
    // the eighth's facets, and three flat sides from its edges to the ball's centre: a closed solid
    let mut ball = Vec::new();
    for i in 0..n {
        for j in 0..n - i {
            ball.push([at(i, j), at(i + 1, j), at(i, j + 1)]);
            if i + j + 1 < n {
                ball.push([at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
    }
    let side = |from: &dyn Fn(u32) -> [f64; 3]| -> Vec<[[f64; 3]; 3]> { (0..n).map(|k| [centre, from(k + 1), from(k)]).collect() };
    let (floor, left, front) = (side(&|k| at(n - k, k)), side(&|k| at(0, n - k)), side(&|k| at(k, 0)));
    let plane = |normal: [f64; 3]| surface::Surface::Plane { origin: centre, normal };
    let b = build_on_planes(&[
        (&ball, surface::Surface::Sphere { center: centre, radius }),
        (&floor, plane([0.0, 0.0, -1.0])),
        (&left, plane([-1.0, 0.0, 0.0])),
        (&front, plane([0.0, -1.0, 0.0])),
    ]);
    assert_eq!((b.surface_faces(), b.facet_faces()), (4, 0));
    let frame = b.faces.iter().find_map(|f| match f.surface {
        FaceSurface::Sphere { frame, .. } => Some(frame),
        _ => None,
    });
    let frame = frame.unwrap();
    assert!(geom::dot(frame.axis, frame.ref_dir).abs() < 1e-12);
    for q in ball.iter().flatten() {
        let d = geom::normalize(geom::sub(*q, centre));
        let up = geom::dot(d, frame.axis).abs();
        assert!(up <= 15f64.to_radians().det_cos(), "{up} from a pole");
        assert!(geom::dot(d, frame.ref_dir) < 0.0, "on the seam's side");
    }
}

/// A pyramid whose tip its mesh parts into two corners 0.02 mm apart, as a mesh parts the point where a block's
/// side, two of its rounds and the ball between them touch. The four sides' planes meet in the tip alone, so both
/// corners are that point: they become one vertex, the edge between them goes, and all five faces keep their
/// planes, with a square pyramid's 5 vertices and 8 edges.
#[test]
fn two_corners_that_are_one_point_of_all_their_surfaces_become_one() {
    let (b0, b1, b2, b3) = ([-5.0, -5.0, 0.0], [5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]);
    let (tip, left_tip, right_tip) = ([0.0, 0.0, 10.0], [-0.01, 0.0, 10.0], [0.01, 0.0, 10.0]);
    let base = [[b0, b3, b2], [b0, b2, b1]];
    let front = [[b0, b1, right_tip], [b0, right_tip, left_tip]];
    let back = [[b2, b3, left_tip], [b2, left_tip, right_tip]];
    let right = [[b1, b2, right_tip]];
    let left = [[b3, b0, left_tip]];
    // a side rises 10 over 5: its normal leans up by 1 for each 2 out
    let plane = |origin: [f64; 3], normal: [f64; 3]| surface::Surface::Plane { origin, normal: geom::normalize(normal) };
    let b = build_on_planes(&[
        (&base, plane(b0, [0.0, 0.0, -1.0])),
        (&front, plane(tip, [0.0, -2.0, 1.0])),
        (&back, plane(tip, [0.0, 2.0, 1.0])),
        (&right, plane(tip, [2.0, 0.0, 1.0])),
        (&left, plane(tip, [-2.0, 0.0, 1.0])),
    ]);
    assert_eq!((b.surface_faces(), b.facet_faces(), b.demoted), (5, 0, 0));
    assert_eq!((b.vertices.len(), b.edges.len()), (5, 8));
    assert_eq!(b.vertices.iter().filter(|v| geom::norm(geom::sub(**v, tip)) < 1e-9).count(), 1, "one tip");
    let mut around: Vec<usize> = b.faces.iter().map(|f| f.loops.iter().map(Vec::len).sum()).collect();
    around.sort_unstable();
    assert_eq!(around, [3, 3, 3, 3, 4]);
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
