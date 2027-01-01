use crate::*;
use cad_geom::det;
use cad_geom::det::DetMath;
use cad_values::{MAX_BEZIER_CTRL, Plane, Seg2, Vec2, Vec3};

fn cube_mesh(s: f64) -> Mesh {
    let p = |x: f64, y: f64, z: f64| Vec3::new(x * s, y * s, z * s);
    let positions = vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)];
    let triangles =
        vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    let n = triangles.len();
    Mesh {
        normals: vec![Vec3::Z; 8],
        positions,
        triangles,
        tri_face: vec![0; n],
        edges: vec![],
        display_only_edges: false,
        seams: vec![],
        smooth_edges: vec![],
        tangent_edges: vec![],
        sharp_edges: vec![],
        edge_faces: vec![],
    }
}

#[test]
fn crease_normals_respect_angles_groups_and_duplicate_vertex_seams() {
    let theta = 30f64.to_radians();
    let mesh = Mesh {
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(0., -theta.det_cos(), theta.det_sin())],
        triangles: vec![[0, 1, 2], [1, 0, 3]],
        ..Default::default()
    };
    let flat = mesh.crease_corner_normals(20f64.to_radians(), None).unwrap();
    assert!((flat[0][0] - Vec3::Z).len() < 1e-12);
    assert!((flat[1][1] - Vec3::new(0., theta.det_sin(), theta.det_cos())).len() < 1e-12);
    let smooth = mesh.crease_corner_normals(40f64.to_radians(), None).unwrap();
    let expected = Vec3::new(0., (theta / 2.).det_sin(), (theta / 2.).det_cos());
    assert!((smooth[0][0] - expected).len() < 1e-12);
    assert_eq!(smooth[0][0], smooth[1][1]);
    assert_eq!(mesh.crease_corner_normals(1., Some(&[1, 2])).unwrap(), flat);
    assert_eq!(mesh.crease_corner_normals(1., Some(&[0, 0])).unwrap(), flat);
    assert_eq!(mesh.crease_corner_normals(1., Some(&[7, 7])).unwrap(), smooth);
    let split = Mesh {
        positions: mesh.triangles.iter().flatten().map(|&i| mesh.positions[i as usize]).collect(),
        triangles: vec![[0, 1, 2], [3, 4, 5]],
        ..Default::default()
    };
    assert_eq!(split.crease_corner_normals(1., None).unwrap(), smooth);
    assert!(mesh.crease_corner_normals(f64::NAN, None).is_err());
    assert!(mesh.crease_corner_normals(1., Some(&[1])).is_err());
    let cube = cube_mesh(1.);
    let normals = cube.crease_corner_normals(45f64.to_radians(), None).unwrap();
    for (t, n) in cube.triangles.iter().zip(normals) {
        let [a, b, c] = t.map(|i| cube.positions[i as usize]);
        let face = (b - a).cross(c - a).normalized().unwrap();
        for n in n {
            assert!((n - face).len() < 1e-12);
        }
    }
}

#[test]
fn crease_normals_skip_degenerate_faces_without_breaking_valid_fans() {
    let theta = 30f64.to_radians();
    let mut mesh = Mesh {
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(0., -theta.det_cos(), theta.det_sin())],
        triangles: vec![[0, 1, 2], [1, 0, 3]],
        ..Default::default()
    };
    let expected = mesh.crease_corner_normals(40f64.to_radians(), None).unwrap();
    // Repeated indices, coincident vertices and distinct collinear vertices all
    // touch the healthy pair's shared edge. None may break that smoothing fan.
    mesh.positions.extend([Vec3::X, Vec3::X * 2.]);
    mesh.triangles.extend([[0, 1, 1], [0, 1, 4], [0, 1, 5]]);
    let groups = vec![7; mesh.triangles.len()];
    for groups in [None, Some(groups.as_slice())] {
        let normals = mesh.crease_corner_normals(40f64.to_radians(), groups).unwrap();
        assert_eq!(&normals[..2], expected.as_slice());
        assert_eq!(&normals[2..], &[[Vec3::Z; 3]; 3]);
        assert!(normals.iter().flatten().all(|n| n.is_finite() && (n.len() - 1.).abs() < 1e-12));
    }
    mesh.triangles.push([0, 1, u32::MAX]);
    assert!(mesh.crease_corner_normals(1., None).unwrap_err().contains("index is missing"));
    mesh.triangles.pop();
    mesh.positions[0] = Vec3::new(f64::INFINITY, 0., 0.);
    assert!(mesh.crease_corner_normals(1., None).unwrap_err().contains("non-finite"));
}

#[test]
fn display_edge_masks_keep_identity_and_break_only_certified_sharp_patches() {
    let mut mesh =
        Mesh { edges: vec![vec![Vec3::ZERO, Vec3::Z]; 2], edge_faces: vec![vec![0, 1], vec![1, 2]], seams: vec![true, true], ..Mesh::default() };
    let stored = serde_json::to_value(&mesh).unwrap();
    assert_eq!(mesh.surface_patch(0), vec![0, 1, 2]);
    mesh.smooth_edges = vec![true, false];
    mesh.tangent_edges = vec![false, true];
    assert_eq!(mesh.surface_patch(0), vec![0, 1, 2]);
    assert!(!mesh.shaded_edge_visible(0));
    mesh.smooth_edges[0] = false;
    mesh.sharp_edges = vec![true, false];
    assert!(mesh.shaded_edge_visible(0));
    assert!(mesh.edge_pickable(0));
    assert!(!mesh.edge_pickable(1));
    assert_eq!(mesh.surface_patch(0), vec![0]);
    assert_eq!(mesh.surface_patch(1), vec![1, 2]);
    assert_eq!(mesh.edges.len(), 2);
    assert_eq!(mesh.face_edges(1), vec![0, 1]);
    mesh.display_only_edges = true;
    assert!(mesh.edge_visible(0) && mesh.shaded_edge_visible(0));
    assert!(!mesh.edge_pickable(0));
    assert_eq!(serde_json::to_value(&mesh).unwrap(), stored);
    let reopened: Mesh = serde_json::from_value(stored).unwrap();
    assert!(reopened.smooth_edges.is_empty() && reopened.sharp_edges.is_empty());
    assert!(reopened.tangent_edges.is_empty());
    assert!(Mesh::default().shaded_edge_visible(0));
}

#[test]
fn cube_measure() {
    let m = cube_mesh(2.0).measure();
    assert!((m.volume - 8.0).abs() < 1e-12);
    assert!((m.area - 24.0).abs() < 1e-12);
    assert!(m.centroid.dist(Vec3::new(1.0, 1.0, 1.0)) < 1e-12);
}

/// A part far from the origin (an imported scan or site model) measures as it does at the origin:
/// a 10 mm cube 1 km away holds 1000 mm³ with its centre 5 mm in from each corner.
#[test]
fn cube_measure_far_from_the_origin() {
    for far in [1.0e5, 1.0e6, 1.0e7] {
        let corner = Vec3::new(far + 0.37, 0.7 * far + 0.11, 0.3 * far + 0.53);
        let mut cube = cube_mesh(10.0);
        let mut turned = cube.positions.clone();
        // Turned about z, so the corners are not whole numbers that multiply exactly.
        let (sin, cos) = (0.6, 0.8);
        for p in &mut turned {
            *p = corner + Vec3::new(cos * p.x - sin * p.y, sin * p.x + cos * p.y, p.z);
        }
        cube.positions = turned;
        let m = cube.measure();
        assert!((m.volume - 1000.0).abs() < 1e-6, "{far}: volume {}", m.volume);
        assert!((m.area - 600.0).abs() < 1e-6, "{far}: area {}", m.area);
        let centre = corner + Vec3::new(cos * 5.0 - sin * 5.0, sin * 5.0 + cos * 5.0, 5.0);
        assert!(m.centroid.dist(centre) < 1e-6, "{far}: centroid {:?}, expected {centre:?}", m.centroid);
    }
}

/// A closed mesh is measured from one of its triangles' corners, not from its first position: a
/// position no triangle uses, 1e9 mm away, leaves a 10 mm cube's 1000 mm³ and centre as they are.
#[test]
fn cube_measure_ignores_an_unused_far_position() {
    let mut cube = cube_mesh(10.0);
    cube.positions.insert(0, Vec3::new(1.0e9, 1.0e9, 1.0e9));
    cube.normals.insert(0, Vec3::Z);
    for t in &mut cube.triangles {
        *t = t.map(|i| i + 1);
    }
    let m = cube.measure();
    assert!((m.volume - 1000.0).abs() < 1e-9, "volume {}", m.volume);
    assert!(m.centroid.dist(Vec3::new(5.0, 5.0, 5.0)) < 1e-9, "centroid {:?}", m.centroid);
}

/// An open mesh bounds no volume of its own: it is measured from the coordinate origin as it
/// always was, so a 10 mm square at z = 10 facing down still measures inside out (the cone to the
/// origin, -1000/3 mm³), and a bill of materials leaves its mass unknown.
#[test]
fn an_open_mesh_is_measured_from_the_origin() {
    let mut square = cube_mesh(10.0);
    square.positions = [[0., 0.], [0., 10.], [10., 10.], [10., 0.]].iter().map(|[x, y]| Vec3::new(*x, *y, 10.0)).collect();
    square.normals = vec![Vec3::new(0.0, 0.0, -1.0); 4];
    square.triangles = vec![[0, 1, 2], [0, 2, 3]];
    square.tri_face = vec![0; 2];
    let m = square.measure();
    assert!((m.volume + 1000.0 / 3.0).abs() < 1e-9, "volume {}", m.volume);
}

#[test]
fn raycast_hits_front_face() {
    let m = cube_mesh(2.0);
    let (t, _) = m.raycast(Vec3::new(1.0, 1.0, 10.0), Vec3::new(0.0, 0.0, -1.0)).unwrap();
    assert!((t - 8.0).abs() < 1e-9);
    assert!(m.raycast(Vec3::new(5.0, 5.0, 10.0), Vec3::new(0.0, 0.0, -1.0)).is_none());
}

/// A ray through a vertex or edge that triangles share never slips between them: a grid of
/// triangles on a square, hit at every inner vertex and edge midpoint from oblique directions
/// (on the square's own border nothing is shared, and a ray grazing it may miss).
#[test]
fn raycast_never_slips_between_triangles() {
    let n = 6;
    let positions: Vec<Vec3> =
        (0..=n).flat_map(|j| (0..=n).map(move |i| Vec3::new(f64::from(i) * 40.0 / 6.0 + 100.0, f64::from(j) * 5.0, 20.0))).collect();
    let id = |i: u32, j: u32| j * (n + 1) + i;
    let mut triangles = Vec::new();
    for j in 0..n {
        for i in 0..n {
            triangles.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            triangles.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
        }
    }
    let tri_face = vec![0; triangles.len()];
    let m = Mesh { positions, triangles, tri_face, ..Default::default() };
    let dirs = [Vec3::new(-0.57735, 0.57735, -0.57735), Vec3::new(0.3, -0.7, -0.648), Vec3::new(-0.123456789, -0.2, -1.0), Vec3::new(0.0, 0.0, -1.0)];
    let mut targets = Vec::new();
    for j in 1..2 * n {
        for i in 1..2 * n {
            targets.push(Vec3::new(f64::from(i) * 20.0 / 6.0 + 100.0, f64::from(j) * 2.5, 20.0));
        }
    }
    for d in dirs {
        for p in &targets {
            let o = *p - d * 50.0;
            let hit = m.raycast(o, d);
            assert!(hit.is_some_and(|(t, _)| (t - 50.0).abs() < 1e-6), "{p:?} along {d:?}: {hit:?}");
        }
    }
}

/// A ray through an edge that two triangles share crosses exactly one of them: the same grid,
/// crossed at every inner edge's midpoint (and the middle of each cell, on its diagonal), straight
/// down and obliquely. The bracket example's hole centre fell on such an edge of the base's top
/// and was counted once for two faces.
#[test]
fn ray_crossings_count_a_shared_edge_once() {
    let n = 6;
    let positions: Vec<Vec3> =
        (0..=n).flat_map(|j| (0..=n).map(move |i| Vec3::new(f64::from(i) * 40.0 / 6.0 + 100.0, f64::from(j) * 5.0, 20.0))).collect();
    let id = |i: u32, j: u32| j * (n + 1) + i;
    let mut triangles = Vec::new();
    for j in 0..n {
        for i in 0..n {
            triangles.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            triangles.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
        }
    }
    let tri_face = vec![0; triangles.len()];
    let m = Mesh { positions, triangles, tri_face, ..Default::default() };
    let dirs = [Vec3::new(-0.57735, 0.57735, -0.57735), Vec3::new(0.3, -0.7, -0.648), Vec3::new(-0.123456789, -0.2, -1.0), Vec3::new(0.0, 0.0, -1.0)];
    for d in dirs {
        for j in 1..2 * n {
            for i in 1..2 * n {
                if i % 2 == 0 && j % 2 == 0 {
                    continue;
                }
                let p = Vec3::new(f64::from(i) * 20.0 / 6.0 + 100.0, f64::from(j) * 2.5, 20.0);
                assert_eq!(m.ray_crossings(p - d * 50.0, d), 1, "{p:?} along {d:?}");
                assert_eq!(m.ray_crossings(p + d * 50.0, d), 0, "{p:?} along {d:?}, from beyond");
            }
        }
    }
    // A closed cube: a ray through its top's diagonal crosses the top and the bottom.
    let cube = cube_mesh(2.0);
    assert_eq!(cube.ray_crossings(Vec3::new(0.5, 0.5, 5.0), Vec3::new(0.0, 0.0, -1.0)), 2);
    assert_eq!(cube.ray_crossings(Vec3::new(0.5, 0.5, 1.0), Vec3::new(0.0, 0.0, -1.0)), 1);
}

#[test]
fn ray_crossings_reject_far_away_almost_point_triangles() {
    // These two nonzero-area triangles occupy a few ULPs near (18, 14, 2). Subtracting the
    // distant origin made their signed-volume tests invent crossings far outside their boxes.
    let positions = vec![
        Vec3::new(18.348227819811164, 13.69446717007305, 1.7670068594611839),
        Vec3::new(18.34822781981117, 13.694467170073052, 1.767006859461184),
        Vec3::new(18.348227819811168, 13.694467170073052, 1.7670068594611847),
        Vec3::new(18.348227819811164, 13.694467170073052, 1.767006859461187),
        Vec3::new(18.34822781981116, 13.694467170073056, 1.7670068594611938),
    ];
    let mesh = Mesh { positions, triangles: vec![[0, 1, 2], [3, 4, 0]], ..Default::default() };
    let origin = Vec3::new(35.80305180979418, 17.04098651525905, 1.0);
    for direction in [Vec3::new(0.5773, 0.5774, 0.5776), Vec3::new(-0.6123, 0.3141, 0.7254), Vec3::new(0.2718, -0.8414, 0.4673)] {
        assert_eq!(mesh.ray_crossings(origin, direction), 0, "{direction:?}");
    }
    assert!(!mesh.contains(origin));
    assert!(!mesh.inside_index().contains(origin));
}

#[test]
fn ray_crossings_keep_small_triangles_and_shared_vertices_under_scale_and_translation() {
    // Four triangles meet at the square's centre. Interior, shared-edge and shared-vertex
    // crossings each count once, even when the triangles are much smaller than a model epsilon.
    for (scale, offset) in [
        (2.0_f64.det_powi(-40), Vec3::ZERO),
        (2.0_f64.det_powi(-30), Vec3::new(1024.0, -2048.0, 4096.0)),
        (1.0, Vec3::ZERO),
        (2.0_f64.det_powi(20), Vec3::new(-1073741824.0, 2147483648.0, 4294967296.0)),
    ] {
        let point = |x, y, z| offset + Vec3::new(x, y, z) * scale;
        let mesh = Mesh {
            positions: vec![point(-2.0, -2.0, 0.0), point(2.0, -2.0, 0.0), point(2.0, 2.0, 0.0), point(-2.0, 2.0, 0.0), point(0.0, 0.0, 0.0)],
            triangles: vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
            ..Default::default()
        };
        for direction in [Vec3::Z, Vec3::new(0.5, 0.25, 1.0), Vec3::new(-0.5, 0.25, -1.0)] {
            for (x, y) in [(0.0, 0.0), (1.0, 1.0), (0.0, -1.0)] {
                let target = point(x, y, 0.0);
                assert_eq!(mesh.ray_crossings(target - direction * scale * 4.0, direction), 1, "scale {scale}, {offset:?}, {x}, {y}, {direction:?}");
                assert_eq!(mesh.ray_crossings(target + direction * scale * 4.0, direction), 0);
            }
        }
    }
}

#[test]
fn planes() {
    assert_eq!(Plane::XY.normal(), Vec3::Z);
    assert_eq!(Plane::XZ.normal(), Vec3::Y);
    assert_eq!(Plane::YZ.normal(), Vec3::X);
    let p = Plane::XZ.to_world(Vec2::new(3.0, 4.0));
    assert_eq!(p, Vec3::new(3.0, 0.0, -4.0));
    assert_eq!(Plane::XZ.to_local(p), Vec2::new(3.0, 4.0));
    let hit = Plane::XY.offset(5.0).intersect_ray(Vec3::new(1.0, 2.0, 10.0), Vec3::new(0.0, 0.0, -2.0)).unwrap();
    assert!(hit.dist(Vec3::new(1.0, 2.0, 5.0)) < 1e-12);
    assert!(Plane::new(Vec3::ZERO, Vec3::X, Vec3::X).is_none());
    let f = Plane::from_normal(Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0)).unwrap();
    assert!((f.normal() - Vec3::Z).len() < 1e-12);
    assert!(Plane::from_normal(Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0)).is_none());
}

#[test]
fn vec_ops_and_serde() {
    let a = Vec3::new(1.0, 2.0, 3.0);
    assert_eq!(a.cross(Vec3::X), Vec3::new(0.0, 3.0, -2.0));
    assert_eq!(Vec2::new(3.0, 4.0).len(), 5.0);
    assert!(Vec2::ZERO.normalized().is_none());
    assert!(Vec3::new(0.5, 0.0, 0.0).dist_to_segment(Vec3::ZERO, Vec3::X) < 1e-12);
    assert_eq!(serde_json::to_string(&a).unwrap(), "[1.0,2.0,3.0]");
    let b: Vec2 = serde_json::from_str("[1,2]").unwrap();
    assert_eq!(b, Vec2::new(1.0, 2.0));
}

#[test]
fn aabb() {
    let mut b = Aabb3::EMPTY;
    assert!(b.is_empty());
    b.add(Vec3::new(1.0, 2.0, 3.0));
    b.add(Vec3::new(f64::NAN, 0.0, 0.0));
    b.add(Vec3::new(-1.0, 0.0, 0.0));
    assert_eq!(b.size(), Vec3::new(2.0, 2.0, 3.0));
}

#[test]
fn tangent_chains_follow_smooth_edges() {
    // A line, then an arc leaving it tangentially, then a sharp corner.
    let mut m = Mesh { positions: vec![Vec3::ZERO, Vec3::new(30.0, 30.0, 0.0)], ..Default::default() };
    m.edges.push(vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)]);
    let arc: Vec<Vec3> = (0..=16)
        .map(|k| {
            let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::FRAC_PI_2 * k as f64 / 16.0;
            Vec3::new(10.0 + 5.0 * a.det_cos(), 5.0 + 5.0 * a.det_sin(), 0.0)
        })
        .collect();
    m.edges.push(arc);
    m.edges.push(vec![Vec3::new(15.0, 5.0, 0.0), Vec3::new(5.0, 5.0, 0.0)]);
    m.edge_faces = vec![vec![0], vec![0, 1], vec![1]];
    let mut c = m.tangent_chain(0, 5f64.to_radians());
    c.sort();
    assert_eq!(c, vec![0, 1]);
    assert_eq!(m.tangent_chain(2, 5f64.to_radians()), vec![2]);
    assert_eq!(m.face_edges(1), vec![1, 2]);
    // A smooth seam where two faces share the same normal along the edge is not a corner to round,
    // so tangent chaining stops at it.
    let seam = Mesh {
        positions: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0), Vec3::new(15.0, 5.0, 0.0)],
        normals: vec![Vec3::Z; 4],
        triangles: vec![[0, 1, 3], [1, 2, 3], [1, 2, 3]],
        tri_face: vec![0, 1, 2],
        edges: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)], vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)]],
        edge_faces: vec![vec![0], vec![1, 2]],
        ..Default::default()
    };
    assert_eq!(seam.tangent_chain(0, 5f64.to_radians()), vec![0]);
}

#[test]
fn a_mesh_chain_runs_through_one_and_a_half_degrees_and_stops_at_three() {
    // Edges of an open polyline whose direction turns `turn` degrees at each vertex.
    let polyline = |turn: f64| {
        let mut m = Mesh { positions: vec![Vec3::ZERO, Vec3::X], ..Default::default() };
        let (mut p, mut a) = (Vec3::ZERO, 0.0f64);
        for _ in 0..4 {
            let q = p + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * 5.0;
            m.edges.push(vec![p, q]);
            (p, a) = (q, a + turn.to_radians());
        }
        m.edge_faces = vec![vec![0]; 4];
        m
    };
    let mut c = polyline(1.5).tangent_chain(0, TANGENT_CHAIN);
    c.sort();
    assert_eq!(c, vec![0, 1, 2, 3], "1.5° is inside the chain angle");
    assert_eq!(polyline(3.0).tangent_chain(0, TANGENT_CHAIN), vec![0], "3° is a corner");
}

/// A helix of `pieces` edge pieces (a thread's crest), each five points long.
fn helix(pieces: usize) -> Mesh {
    let at = |t: f64| Vec3::new(4.0 * t.det_cos(), 4.0 * t.det_sin(), 0.2 * t);
    let step = 0.05;
    let mut m = Mesh::default();
    for k in 0..pieces {
        let t0 = k as f64 * step * 4.0;
        m.edges.push((0..=4).map(|j| at(t0 + j as f64 * step)).collect());
        m.edge_faces.push(vec![0]);
    }
    // The mesh's points (its size sets the join tolerance).
    m.positions = m.edges.iter().flatten().copied().collect();
    m
}

/// The tangent chain of a helix of `pieces` pieces: every piece of it joins, and how many edges
/// finding the chain looked at ([`crate::mesh::CHAIN_CANDIDATES`]).
fn helix_chain(pieces: usize) -> usize {
    let m = helix(pieces);
    let before = crate::mesh::CHAIN_CANDIDATES.with(std::cell::Cell::get);
    let chain = m.tangent_chain(pieces / 2, 2f64.to_radians());
    let looked = crate::mesh::CHAIN_CANDIDATES.with(std::cell::Cell::get) - before;
    let mut sorted = chain.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..pieces).collect::<Vec<_>>(), "every piece of the helix is in the chain");
    looked
}

/// #3745: the tangent chain of a long helix (a thread's crest, in many edge pieces) is found
/// without scanning every edge for every edge of it: hovering a threaded part's edge looked for
/// its rim this way, and took seconds inside the frame. Every piece joins, in edge order.
///
/// The edges looked at are counted, not the time taken, so a busy machine can't fail it (#9901).
/// Four times the pieces: linear is four times the edges, the scan sixteen times; at most eight.
#[test]
fn a_long_helical_tangent_chain_is_found_quickly() {
    let pieces = 3_000usize;
    let (small, big) = (helix_chain(pieces / 4), helix_chain(pieces));
    assert!(small > 0 && big <= 8 * small, "{} pieces looked at {small} edges, {pieces} looked at {big}", pieces / 4);
}

#[test]
fn tangent_chain_indexed_fallback_matches_unindexed_seam_queries() {
    // Reference walk using the unindexed `MeshGeom::tangent_join` scan on every candidate edge.
    fn reference_tangent_chain(mesh: &Mesh, e: usize, max_angle: f64) -> Vec<usize> {
        let end_dir = |p0: Vec3, p1: Vec3, p2: Option<Vec3>| -> Option<Vec3> {
            let u1 = (p0 - p1).normalized()?;
            match p2.and_then(|p2| (p1 - p2).normalized()) {
                Some(u2) => (u1 * 1.5 - u2 * 0.5).normalized(),
                None => Some(u1),
            }
        };
        let ends = |i: usize| -> Option<[(Vec3, Vec3); 2]> {
            let p = mesh.edges.get(i)?;
            let n = p.len();
            let (a, a1, a2) = (*p.first()?, *p.get(1)?, p.get(2).copied().filter(|_| n > 2));
            let (b, b1) = (*p.last()?, *p.get(n.checked_sub(2)?)?);
            let b2 = n.checked_sub(3).and_then(|k| p.get(k)).copied();
            Some([(a, end_dir(a, a1, a2)?), (b, end_dir(b, b1, b2)?)])
        };
        let size = mesh.bounds().diagonal().max(1e-9);
        let tol = size * 1e-7;
        let cos = max_angle.det_cos();
        let mut chain = vec![e];
        if mesh.tangent_join(e, max_angle) {
            return chain;
        }
        let mut in_chain: std::collections::HashSet<usize> = chain.iter().copied().collect();
        let mut todo = vec![e];
        while let Some(cur) = todo.pop() {
            let Some(ce) = ends(cur) else { continue };
            for i in 0..mesh.edges.len() {
                if in_chain.contains(&i) || !mesh.edge_pickable(i) || mesh.tangent_join(i, max_angle) {
                    continue;
                }
                let Some(ne) = ends(i) else { continue };
                let smooth = ce.iter().any(|(p, d)| ne.iter().any(|(q, dn)| p.dist(*q) < tol && d.dot(-*dn) > cos));
                if smooth && chain.len() < 10_000 {
                    chain.push(i);
                    in_chain.insert(i);
                    todo.push(i);
                }
            }
        }
        chain
    }

    let push_tri = |m: &mut Mesh, face: u32, p: [Vec3; 3], n: [Vec3; 3]| {
        let base = m.positions.len() as u32;
        m.positions.extend_from_slice(&p);
        m.normals.extend_from_slice(&n);
        m.triangles.push([base, base + 1, base + 2]);
        m.tri_face.push(face);
    };

    // Dense-face mesh mixing sharp creases, boundary, non-manifold, same-face, 2-point half-sharp,
    // equal-distance tie-breaking, G1 fillet smooth seams, and a multi-edge vertex for memoization.
    let mut m = Mesh::default();
    let tilt_1deg = Vec3::new(0.0, 1f64.to_radians().det_sin(), 1f64.to_radians().det_cos());
    // Face 0 (+Z) and Face 1 (+Y): sharp 90° crease.
    push_tri(&mut m, 0, [Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 1.0, 0.0), Vec3::new(5.0, 1.0, 0.0)], [Vec3::Z; 3]);
    push_tri(&mut m, 1, [Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 1.0), Vec3::new(5.0, 0.0, 1.0)], [Vec3::Y; 3]);
    push_tri(&mut m, 1, [Vec3::new(75.0, 0.0, 0.0), Vec3::new(76.0, 0.0, 1.0), Vec3::new(75.0, 0.0, 1.0)], [Vec3::Y; 3]);
    push_tri(&mut m, 1, [Vec3::new(20.0, 5.0, 0.0), Vec3::new(21.0, 5.0, 1.0), Vec3::new(20.0, 5.0, 1.0)], [Vec3::Y; 3]);
    // Face 2 (+Z) and Face 3 (+Z at x=40, +Y at x=50): 2-point edge smooth at start, sharp at end.
    push_tri(&mut m, 2, [Vec3::new(40.0, 0.0, 0.0), Vec3::new(50.0, 0.0, 0.0), Vec3::new(45.0, 1.0, 0.0)], [Vec3::Z; 3]);
    push_tri(&mut m, 3, [Vec3::new(40.0, 0.0, 0.0), Vec3::new(41.0, 1.0, 0.0), Vec3::new(40.0, 1.0, 0.0)], [Vec3::Z; 3]);
    push_tri(&mut m, 3, [Vec3::new(50.0, 0.0, 0.0), Vec3::new(51.0, 1.0, 0.0), Vec3::new(50.0, 1.0, 0.0)], [Vec3::Y; 3]);
    // Face 4 (equal-distance tie at x=55: earlier triangle has +Z, later has +Y) vs Face 5 (+Y).
    push_tri(&mut m, 4, [Vec3::new(55.0, 0.0, 0.0), Vec3::new(56.0, 1.0, 0.0), Vec3::new(55.0, 1.0, 0.0)], [Vec3::Z; 3]);
    push_tri(&mut m, 4, [Vec3::new(55.0, 0.0, 0.0), Vec3::new(56.0, -1.0, 0.0), Vec3::new(55.0, -1.0, 0.0)], [Vec3::Y; 3]);
    push_tri(&mut m, 5, [Vec3::new(55.0, 0.0, 0.0), Vec3::new(56.0, 1.0, 0.0), Vec3::new(55.0, 1.0, 0.0)], [Vec3::Y; 3]);
    // Face 6 (+Z) and Face 7 (1° from +Z at x=65, +Z at (25, 0.02, 0)): unflagged G1 smooth seams.
    push_tri(&mut m, 6, [Vec3::new(65.0, 0.0, 0.0), Vec3::new(66.0, 1.0, 0.0), Vec3::new(65.0, 1.0, 0.0)], [Vec3::Z; 3]);
    push_tri(&mut m, 7, [Vec3::new(65.0, 0.0, 0.0), Vec3::new(66.0, 1.0, 0.0), Vec3::new(65.0, 1.0, 0.0)], [tilt_1deg; 3]);
    push_tri(&mut m, 6, [Vec3::new(25.0, 0.02, 0.0), Vec3::new(26.0, 1.0, 0.0), Vec3::new(25.0, 1.0, 0.0)], [Vec3::Z; 3]);
    push_tri(&mut m, 7, [Vec3::new(25.0, 0.02, 0.0), Vec3::new(26.0, 1.0, 0.0), Vec3::new(25.0, 1.0, 0.0)], [Vec3::Z; 3]);

    m.edges = vec![
        vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)],
        vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(15.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)],
        vec![Vec3::new(20.0, 0.0, 0.0), Vec3::new(25.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)],
        vec![Vec3::new(30.0, 0.0, 0.0), Vec3::new(35.0, 0.0, 0.0), Vec3::new(40.0, 0.0, 0.0)],
        vec![Vec3::new(40.0, 0.0, 0.0), Vec3::new(50.0, 0.0, 0.0)],
        vec![Vec3::new(50.0, 0.0, 0.0), Vec3::new(55.0, 0.0, 0.0), Vec3::new(60.0, 0.0, 0.0)],
        vec![Vec3::new(60.0, 0.0, 0.0), Vec3::new(65.0, 0.0, 0.0), Vec3::new(70.0, 0.0, 0.0)],
        vec![Vec3::new(70.0, 0.0, 0.0), Vec3::new(75.0, 0.0, 0.0), Vec3::new(80.0, 0.0, 0.0)],
        vec![Vec3::new(20.0, 0.0, 0.0), Vec3::new(25.0, 0.02, 0.0), Vec3::new(30.0, 0.04, 0.0)],
        vec![Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 5.0, 0.0), Vec3::new(20.0, 10.0, 0.0)],
    ];
    m.edge_faces = vec![vec![0, 1], vec![0], vec![0, 1, 2], vec![0, 0], vec![2, 3], vec![4, 5], vec![6, 7], vec![0, 1], vec![6, 7], vec![0, 1]];

    // Unflagged (empty smooth_edges / sharp_edges): exact match with reference for every edge.
    assert_eq!(m.tangent_chain(0, TANGENT_CHAIN), vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(m.tangent_chain(6, TANGENT_CHAIN), vec![6]);
    assert_eq!(m.tangent_chain(7, TANGENT_CHAIN), vec![7]);
    assert_eq!(m.tangent_chain(8, TANGENT_CHAIN), vec![8]);
    assert_eq!(m.tangent_chain(9, TANGENT_CHAIN), vec![9]);
    for e in 0..m.edges.len() {
        assert_eq!(m.tangent_chain(e, TANGENT_CHAIN), reference_tangent_chain(&m, e, TANGENT_CHAIN), "unflagged edge {e}");
    }

    // Explicit all-false flag vectors must yield bit-identical chains.
    m.smooth_edges = vec![false; m.edges.len()];
    m.sharp_edges = vec![false; m.edges.len()];
    for e in 0..m.edges.len() {
        assert_eq!(m.tangent_chain(e, TANGENT_CHAIN), reference_tangent_chain(&m, e, TANGENT_CHAIN), "all-false flags edge {e}");
    }

    // Flag overrides: sharp_edges[6] overrides G1 smooth seam; smooth_edges[4] stops the chain.
    m.sharp_edges[6] = true;
    assert_eq!(m.tangent_chain(0, TANGENT_CHAIN), vec![0, 1, 2, 3, 4, 5, 6, 7]);
    for e in 0..m.edges.len() {
        assert_eq!(m.tangent_chain(e, TANGENT_CHAIN), reference_tangent_chain(&m, e, TANGENT_CHAIN), "sharp override edge {e}");
    }
    m.smooth_edges[4] = true;
    assert_eq!(m.tangent_chain(0, TANGENT_CHAIN), vec![0, 1, 2, 3]);
    for e in 0..m.edges.len() {
        assert_eq!(m.tangent_chain(e, TANGENT_CHAIN), reference_tangent_chain(&m, e, TANGENT_CHAIN), "smooth override edge {e}");
    }

    // Sparse face-id fallback (`u32::MAX`) plus mismatched `tri_face.len() > triangles.len()`.
    let (fa, fb, fc) = (u32::MAX - 2, u32::MAX - 1, u32::MAX);
    let mut sparse = Mesh::default();
    push_tri(&mut sparse, fa, [Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 1.0, 0.0), Vec3::new(5.0, 1.0, 0.0)], [Vec3::Z; 3]);
    push_tri(&mut sparse, fb, [Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 1.0), Vec3::new(5.0, 0.0, 1.0)], [Vec3::Y; 3]);
    push_tri(&mut sparse, fc, [Vec3::new(25.0, 0.0, 0.0), Vec3::new(26.0, 1.0, 0.0), Vec3::new(25.0, 1.0, 0.0)], [Vec3::Z; 3]);
    sparse.tri_face.push(fc);
    sparse.edges = vec![
        vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)],
        vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(15.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)],
        vec![Vec3::new(20.0, 0.0, 0.0), Vec3::new(25.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)],
    ];
    sparse.edge_faces = vec![vec![fa, fb], vec![fa, fb], vec![fa, fc]];
    assert_eq!(sparse.tangent_chain(0, TANGENT_CHAIN), vec![0, 1]);
    assert_eq!(sparse.tangent_chain(2, TANGENT_CHAIN), vec![2]);
    for e in 0..sparse.edges.len() {
        assert_eq!(sparse.tangent_chain(e, TANGENT_CHAIN), reference_tangent_chain(&sparse, e, TANGENT_CHAIN), "sparse edge {e}");
    }
}

#[test]
#[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
fn bench_tangent_chain_g1_unflagged_scaling() {
    const FACES: usize = 500;
    const TRIS_PER_FACE: usize = 100;
    const CHAIN_EDGES: usize = 300;
    const SEAM_BRANCHES: usize = 100;
    const ITERS: usize = 10;

    let radius = 100.0;
    let total_angle = std::f64::consts::FRAC_PI_2;
    let at = |t: f64| Vec3::new(radius * t.det_cos(), radius * t.det_sin(), 0.0);

    let mut m = Mesh::default();
    let total_tris = FACES * TRIS_PER_FACE;
    m.positions.reserve(FACES * (TRIS_PER_FACE + 2));
    m.normals.reserve(FACES * (TRIS_PER_FACE + 2));
    m.triangles.reserve(total_tris);
    m.tri_face.reserve(total_tris);

    for f in 0..FACES {
        let normal = if f < FACES / 2 { Vec3::Z } else { Vec3::Y };
        let base_t = total_angle * (f % (FACES / 2)) as f64 / (FACES / 2) as f64;
        let p0 = at(base_t);
        let base_v = m.positions.len() as u32;
        for k in 0..=TRIS_PER_FACE {
            let off = k as f64 * 0.01;
            m.positions.push(p0 + Vec3::new(off, 0.0, if f < FACES / 2 { 0.0 } else { off }));
            m.normals.push(normal);
        }
        m.positions.push(p0 + Vec3::new(0.0, 0.5, 0.0));
        m.normals.push(normal);
        let apex = base_v + TRIS_PER_FACE as u32 + 1;
        for k in 0..TRIS_PER_FACE as u32 {
            m.triangles.push([base_v + k, base_v + k + 1, apex]);
            m.tri_face.push(f as u32);
        }
    }

    let half_faces = (FACES / 2) as u32;
    for k in 0..CHAIN_EDGES {
        let t0 = total_angle * k as f64 / CHAIN_EDGES as f64;
        let t1 = total_angle * (k + 1) as f64 / CHAIN_EDGES as f64;
        let tm = 0.5 * (t0 + t1);
        m.edges.push(vec![at(t0), at(tm), at(t1)]);
        let fa = (k as u32) % half_faces;
        let fb = half_faces + fa;
        m.edge_faces.push(vec![fa, fb]);
    }
    for j in 0..SEAM_BRANCHES {
        let k = (j * 3 + 1).min(CHAIN_EDGES - 1);
        let t0 = total_angle * k as f64 / CHAIN_EDGES as f64;
        let p0 = at(t0);
        let dir = Vec3::new(-t0.det_sin(), t0.det_cos(), 0.0);
        m.edges.push(vec![p0, p0 + dir * 0.15, p0 + dir * 0.3]);
        let fa = (j as u32) % half_faces;
        let fb = (fa + 1) % half_faces;
        m.edge_faces.push(vec![fa, fb]);
    }

    assert_eq!(m.triangles.len(), FACES * TRIS_PER_FACE);

    let start = std::time::Instant::now();
    let mut checksum = 0usize;
    for _ in 0..ITERS {
        let chain = m.tangent_chain(std::hint::black_box(CHAIN_EDGES / 2), TANGENT_CHAIN);
        checksum += std::hint::black_box(chain.len());
    }
    let elapsed = start.elapsed();
    assert_eq!(checksum, ITERS * CHAIN_EDGES);
    println!(
        "bench_tangent_chain_g1_unflagged_scaling: faces={FACES} tris={} chain_edges={CHAIN_EDGES} iters={ITERS} elapsed_ms={:.3} checksum={checksum}",
        m.triangles.len(),
        elapsed.as_secs_f64() * 1e3,
    );
}

#[test]
fn circular_rims_group_only_closed_cocircular_edges() {
    let arc = |start: f64, sweep: f64, yscale: f64| -> Vec<Vec3> {
        (0..=32)
            .map(|i| {
                let a = start + sweep * i as f64 / 32.0;
                Vec3::new(10.0 * a.det_cos(), yscale * 10.0 * a.det_sin(), 5.0)
            })
            .collect()
    };
    let pi = std::f64::consts::PI;
    let mut m = Mesh {
        positions: vec![Vec3::new(-10.0, -10.0, 5.0), Vec3::new(10.0, 10.0, 5.0)],
        edges: vec![arc(0.0, pi, 1.0), arc(2.0 * pi, -pi, 1.0)],
        ..Default::default()
    };
    assert_eq!(m.circular_rim(0), vec![0, 1]);
    assert_eq!(m.circular_rim(1), vec![0, 1]);
    // A hidden seam cannot form a selectable rim.
    m.seams = vec![false, true];
    assert_eq!(m.circular_rim(0), vec![0]);
    m.seams.clear();
    m.edges[1] = arc(pi, pi / 2.0, 1.0);
    assert_eq!(m.circular_rim(0), vec![0]);
    // A closed, smooth ellipse is not a circle.
    m.edges = vec![arc(0.0, pi, 0.7), arc(pi, pi, 0.7)];
    assert_eq!(m.circular_rim(0), vec![0]);
    assert_eq!(m.circular_rim(99), vec![99]);
}

#[test]
fn circular_rims_keep_pieces_between_different_faces_apart() {
    // #20049: two stacked discs of one radius, off axis. Their shared circle is three edges:
    // edge 0 between the lower disc's top (face 0) and the upper disc's side, edges 1 and 2
    // between that side and the upper disc's bottom (face 3), split at the side's seam
    // (faces 1 and 2, joined across hidden seam edge 3).
    let arc = |start: f64, sweep: f64| -> Vec<Vec3> {
        (0..=32)
            .map(|i| {
                let a = start + sweep * i as f64 / 32.0;
                Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), 0.0)
            })
            .collect()
    };
    let pi = std::f64::consts::PI;
    let mut m = Mesh {
        positions: vec![Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 0.0)],
        edges: vec![arc(0.0, pi), arc(pi, pi / 2.0), arc(1.5 * pi, pi / 2.0)],
        edge_faces: vec![vec![1, 3], vec![1, 3], vec![2, 3], vec![1, 2]],
        seams: vec![false, false, false, true],
        ..Default::default()
    };
    // The pieces of one rim split only at the side's seam still go together.
    assert_eq!(m.circular_rim(0), vec![0, 1, 2]);
    assert_eq!(m.circular_rim(2), vec![0, 1, 2]);
    // Edge 0 separates other faces: each piece is picked on its own.
    m.edge_faces[0] = vec![0, 1];
    for e in 0..3 {
        assert_eq!(m.circular_rim(e), vec![e]);
    }
}

#[test]
fn surface_patches_cross_only_hidden_seams() {
    let mut m = Mesh { edge_faces: vec![vec![0, 1], vec![1, 2], vec![2, 3]], seams: vec![true, true, false], ..Default::default() };
    assert_eq!(m.surface_patch(0), vec![0, 1, 2]);
    assert_eq!(m.surface_patch(2), vec![0, 1, 2]);
    assert_eq!(m.surface_patch(3), vec![3]);
    m.seams.clear();
    assert_eq!(m.surface_patch(0), vec![0]);
}

/// Verbatim pre-optimization [`MeshGeom::surface_patch`] for parity tests and A/B benchmarks.
fn reference_surface_patch(mesh: &Mesh, face: usize) -> Vec<usize> {
    let mut patch = vec![face];
    let mut todo = vec![face];
    while let Some(f) = todo.pop() {
        for (ei, fs) in mesh.edge_faces.iter().enumerate() {
            if !mesh.seams.get(ei).copied().unwrap_or(false)
                || mesh.sharp_edges.get(ei).copied().unwrap_or(false)
                || !fs.iter().any(|x| *x as usize == f)
            {
                continue;
            }
            for &next in fs {
                let next = next as usize;
                if !patch.contains(&next) {
                    patch.push(next);
                    todo.push(next);
                }
            }
        }
    }
    patch.sort_unstable();
    patch
}

/// Verbatim pre-optimization [`MeshGeom::circular_rim`] for parity tests and A/B benchmarks.
fn reference_circular_rim(mesh: &Mesh, edge: usize) -> Vec<usize> {
    let single = vec![edge];
    let Some(p) = mesh.edges.get(edge).filter(|p| p.len() >= 3) else { return single };
    let (Some(&a), Some(&b), Some(&c)) = (p.first(), p.get(p.len() / 2), p.last()) else { return single };
    let (u, v) = (b - a, c - a);
    let n = u.cross(v);
    if !(n.len2() > u.len2() * v.len2() * 1e-12) {
        return single;
    }
    let center = a + (v.cross(n) * u.len2() + n.cross(u) * v.len2()) / (2.0 * n.len2());
    let radius = center.dist(a);
    let normal = n.normalized().unwrap_or(Vec3::ZERO);
    let tol = (radius * 1e-6).max(1e-9);
    let mut rim = mesh.tangent_chain(edge, TANGENT_CHAIN);
    if rim.len() < 2 || !radius.is_finite() {
        return single;
    }
    let sides = |i: usize| {
        mesh.edge_faces.get(i).map(|fs| {
            let mut s: Vec<Vec<usize>> = fs.iter().map(|&f| reference_surface_patch(mesh, f as usize)).collect();
            s.sort_unstable();
            s
        })
    };
    let first = sides(edge);
    for &i in &rim {
        if sides(i) != first {
            return single;
        }
        let Some(points) = mesh.edges.get(i) else { return single };
        if points.iter().any(|q| !q.is_finite() || (q.dist(center) - radius).abs() > tol || (*q - center).dot(normal).abs() > tol) {
            return single;
        }
        for end in [points.first(), points.last()].into_iter().flatten() {
            let joins = rim
                .iter()
                .filter(|&&j| j != i)
                .filter_map(|&j| mesh.edges.get(j))
                .flat_map(|q| [q.first(), q.last()])
                .flatten()
                .filter(|q| q.dist(*end) < tol)
                .count();
            if joins != 1 {
                return single;
            }
        }
    }
    rim.sort_unstable();
    rim
}

#[test]
fn surface_patch_matches_reference_across_seams_sharp_multiface_and_disconnected() {
    let mut m = Mesh {
        edge_faces: vec![
            vec![0, 1],
            vec![1, 2],
            vec![2, 3],
            vec![3, 4],       // sharp seam: must not bridge 3 and 4
            vec![4, 5, 6, 7], // multi-face seam
            vec![7, 7, 8],    // duplicate + extension on multi-face patch
            vec![9],          // single-face seam
            vec![],           // empty-face seam
            vec![10, 10],     // self-seam
            vec![11, 12],     // second disconnected patch
            vec![12, 13],     // extension of second patch
            vec![13, 14],     // non-seam edge
            vec![14, 15],     // seam beyond sharp_edges length
        ],
        seams: vec![true, true, true, true, true, true, true, true, true, true, true, false, true],
        sharp_edges: vec![false, false, false, true, false, false],
        ..Default::default()
    };

    assert_eq!(m.surface_patch(0), vec![0, 1, 2, 3]);
    assert_eq!(m.surface_patch(5), vec![4, 5, 6, 7, 8]);
    assert_eq!(m.surface_patch(9), vec![9]);
    assert_eq!(m.surface_patch(10), vec![10]);
    assert_eq!(m.surface_patch(12), vec![11, 12, 13]);
    assert_eq!(m.surface_patch(15), vec![14, 15]);
    assert_eq!(m.surface_patch(99), vec![99]);

    let patches = m.surface_patches();
    for f in (0..=16).chain([99]) {
        assert_eq!(m.surface_patch(f), reference_surface_patch(&m, f), "full seams face {f}");
        assert_eq!(patches.patch(f), reference_surface_patch(&m, f), "links read once, face {f}");
    }

    // Shorter `seams` than `edge_faces` and longer `seams` than `edge_faces`.
    m.seams.truncate(5);
    for f in 0..=16 {
        assert_eq!(m.surface_patch(f), reference_surface_patch(&m, f), "truncated seams face {f}");
    }
    m.seams.resize(m.edge_faces.len() + 4, true);
    for f in 0..=16 {
        assert_eq!(m.surface_patch(f), reference_surface_patch(&m, f), "extended seams face {f}");
    }

    // Empty `seams` fast-path.
    m.seams.clear();
    for f in [0, 4, 12, 99] {
        assert_eq!(m.surface_patch(f), reference_surface_patch(&m, f), "empty seams face {f}");
    }
}

/// #7961: each piece of a thread's crest is told from a piece of a circle's rim by its own
/// points. Selecting the crest asks it of every piece, and each answer walked the whole chain,
/// which reads the whole mesh first.
#[test]
fn a_helix_piece_is_told_from_a_rim_without_its_chain() {
    let m = helix(300);
    let before = crate::mesh::CHAIN_CANDIDATES.with(std::cell::Cell::get);
    for e in 0..300 {
        assert_eq!(m.circular_rim(e), vec![e], "piece {e}");
    }
    let looked = crate::mesh::CHAIN_CANDIDATES.with(std::cell::Cell::get) - before;
    assert_eq!(looked, 0, "no chain was walked");
    for e in [0, 150, 299] {
        assert_eq!(m.circular_rim(e), reference_circular_rim(&m, e), "parity of piece {e}");
    }
}

#[test]
fn circular_rim_matches_reference_for_many_arcs_open_mismatched_and_large_coords() {
    let build_circle = |center: Vec3, radius: f64, arcs: usize, steps: usize, wall_seams: bool| -> Mesh {
        let total = arcs * steps;
        let pt = |k: usize| {
            let a = std::f64::consts::TAU * (k % total) as f64 / total as f64;
            center + Vec3::new(radius * a.det_cos(), radius * a.det_sin(), 0.0)
        };
        let cap_face = arcs as u32;
        let mut m = Mesh { positions: vec![center - Vec3::new(radius, radius, 0.0), center + Vec3::new(radius, radius, 0.0)], ..Default::default() };
        for k in 0..arcs {
            m.edges.push((0..=steps).map(|s| pt(k * steps + s)).collect());
            m.edge_faces.push(vec![k as u32, cap_face]);
            m.seams.push(false);
            m.sharp_edges.push(true);
        }
        if wall_seams {
            for k in 0..arcs {
                m.edges.push(vec![pt(k * steps), pt(k * steps) + Vec3::new(0.0, 0.0, 5.0)]);
                m.edge_faces.push(vec![k as u32, ((k + 1) % arcs) as u32]);
                m.seams.push(true);
                m.sharp_edges.push(false);
            }
        }
        m
    };

    // Closed circular rim with many arcs sharing a seam-split cylindrical wall.
    let closed = build_circle(Vec3::ZERO, 20.0, 24, 4, true);
    let expected_all: Vec<usize> = (0..24).collect();
    for e in [0, 1, 11, 23] {
        assert_eq!(closed.circular_rim(e), expected_all, "closed rim edge {e}");
        assert_eq!(closed.circular_rim(e), reference_circular_rim(&closed, e), "closed parity edge {e}");
    }

    // Open broken rim (missing one arc) must return only the queried edge.
    let mut open = build_circle(Vec3::ZERO, 20.0, 24, 4, true);
    open.edges.remove(23);
    open.edge_faces.remove(23);
    open.seams.remove(23);
    open.sharp_edges.remove(23);
    for e in [0, 11, 22] {
        assert_eq!(open.circular_rim(e), vec![e], "open rim edge {e}");
        assert_eq!(open.circular_rim(e), reference_circular_rim(&open, e), "open parity edge {e}");
    }

    // Mismatched side patches: splitting the cylindrical wall with two sharp seams breaks parity.
    let mut mismatched = build_circle(Vec3::ZERO, 20.0, 24, 4, true);
    mismatched.sharp_edges[24 + 5] = true;
    mismatched.sharp_edges[24 + 17] = true;
    for e in [0, 6, 17, 23] {
        assert_eq!(mismatched.circular_rim(e), vec![e], "mismatched wall edge {e}");
        assert_eq!(mismatched.circular_rim(e), reference_circular_rim(&mismatched, e), "mismatched parity edge {e}");
    }

    // Branching / duplicate cocircular arc causes joins == 2 != 1 and keeps pieces separate.
    let mut branched = build_circle(Vec3::ZERO, 20.0, 24, 4, true);
    branched.edges.push(branched.edges[0].clone());
    branched.edge_faces.push(branched.edge_faces[0].clone());
    branched.seams.push(false);
    branched.sharp_edges.push(true);
    assert_eq!(branched.circular_rim(0), vec![0]);
    assert_eq!(branched.circular_rim(0), reference_circular_rim(&branched, 0));

    // Large coordinates (`|coord| >= 1e11 * tol`) exercise the exact linear fallback.
    // With radius = 10.0, tol = 1e-5 so 1e11 * tol = 1e6, while center sits at ~2e7.
    let far_center = Vec3::new(1e7, -2e7, 5e6);
    let far_closed = build_circle(far_center, 10.0, 8, 8, true);
    let expected_far: Vec<usize> = (0..8).collect();
    for e in [0, 3, 7] {
        assert_eq!(far_closed.circular_rim(e), expected_far, "far closed edge {e}");
        assert_eq!(far_closed.circular_rim(e), reference_circular_rim(&far_closed, e), "far closed parity edge {e}");
    }
    let mut far_open = build_circle(far_center, 10.0, 8, 8, true);
    far_open.edges.remove(7);
    far_open.edge_faces.remove(7);
    far_open.seams.remove(7);
    far_open.sharp_edges.remove(7);
    assert_eq!(far_open.circular_rim(0), vec![0]);
    assert_eq!(far_open.circular_rim(0), reference_circular_rim(&far_open, 0));
}

#[test]
#[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
fn bench_surface_patch_and_circular_rim_ab() {
    // 1) `surface_patch` A/B benchmark: P = 1024 seam-connected patch inside E = 4096 edges.
    const PATCH_FACES: usize = 1024;
    const PATCH_EDGES: usize = 4096;
    const PATCH_ITERS: usize = 20;

    let mut patch_mesh = Mesh::default();
    patch_mesh.edge_faces.reserve(PATCH_EDGES);
    patch_mesh.seams.reserve(PATCH_EDGES);
    patch_mesh.sharp_edges.reserve(PATCH_EDGES);
    for k in 0..(PATCH_FACES - 1) {
        patch_mesh.edge_faces.push(vec![k as u32, (k + 1) as u32]);
        patch_mesh.seams.push(true);
        patch_mesh.sharp_edges.push(false);
    }
    for k in (PATCH_FACES - 1)..PATCH_EDGES {
        let f = (PATCH_FACES + k) as u32;
        patch_mesh.edge_faces.push(vec![f, f + 1]);
        patch_mesh.seams.push(false);
        patch_mesh.sharp_edges.push(true);
    }

    let expected_patch = reference_surface_patch(&patch_mesh, 0);
    let actual_patch = patch_mesh.surface_patch(0);
    assert_eq!(actual_patch, expected_patch);
    assert_eq!(actual_patch.len(), PATCH_FACES);

    let t0 = std::time::Instant::now();
    let mut before_patch_sum = 0usize;
    for _ in 0..PATCH_ITERS {
        let p = reference_surface_patch(std::hint::black_box(&patch_mesh), std::hint::black_box(0));
        before_patch_sum += std::hint::black_box(p.len());
    }
    let patch_before_ms = t0.elapsed().as_secs_f64() * 1e3;

    let t1 = std::time::Instant::now();
    let mut after_patch_sum = 0usize;
    for _ in 0..PATCH_ITERS {
        let p = std::hint::black_box(&patch_mesh).surface_patch(std::hint::black_box(0));
        after_patch_sum += std::hint::black_box(p.len());
    }
    let patch_after_ms = t1.elapsed().as_secs_f64() * 1e3;
    assert_eq!(before_patch_sum, after_patch_sum);

    // 2) `circular_rim` A/B benchmark: R = 512 arcs on a P = 512 seam wall inside E = 4096 edges.
    const RIM_ARCS: usize = 512;
    const RIM_TOTAL_EDGES: usize = 4096;
    const RIM_STEPS: usize = 4;
    const RIM_ITERS: usize = 3;

    let radius = 100.0;
    let total_pts = RIM_ARCS * RIM_STEPS;
    let pt = |k: usize| {
        let a = std::f64::consts::TAU * (k % total_pts) as f64 / total_pts as f64;
        Vec3::new(radius * a.det_cos(), radius * a.det_sin(), 0.0)
    };
    let cap_face = RIM_ARCS as u32;
    let mut rim_mesh = Mesh { positions: vec![Vec3::new(-radius, -radius, 0.0), Vec3::new(radius, radius, 50.0)], ..Default::default() };
    rim_mesh.edges.reserve(RIM_TOTAL_EDGES);
    rim_mesh.edge_faces.reserve(RIM_TOTAL_EDGES);
    rim_mesh.seams.reserve(RIM_TOTAL_EDGES);
    rim_mesh.sharp_edges.reserve(RIM_TOTAL_EDGES);
    for k in 0..RIM_ARCS {
        rim_mesh.edges.push((0..=RIM_STEPS).map(|s| pt(k * RIM_STEPS + s)).collect());
        rim_mesh.edge_faces.push(vec![k as u32, cap_face]);
        rim_mesh.seams.push(false);
        rim_mesh.sharp_edges.push(true);
    }
    for k in 0..RIM_ARCS {
        let base = pt(k * RIM_STEPS);
        rim_mesh.edges.push(vec![base, base + Vec3::new(0.0, 0.0, 20.0)]);
        rim_mesh.edge_faces.push(vec![k as u32, ((k + 1) % RIM_ARCS) as u32]);
        rim_mesh.seams.push(true);
        rim_mesh.sharp_edges.push(false);
    }
    for k in (RIM_ARCS * 2)..RIM_TOTAL_EDGES {
        let x = (k as f64) * 0.1;
        rim_mesh.edges.push(vec![Vec3::new(x, 0.0, 50.0), Vec3::new(x + 0.05, 0.0, 50.0)]);
        let f = (RIM_ARCS + 1 + k) as u32;
        rim_mesh.edge_faces.push(vec![f, f + 1]);
        rim_mesh.seams.push(false);
        rim_mesh.sharp_edges.push(true);
    }

    let expected_rim = reference_circular_rim(&rim_mesh, 0);
    let actual_rim = rim_mesh.circular_rim(0);
    assert_eq!(actual_rim, expected_rim);
    assert_eq!(actual_rim, (0..RIM_ARCS).collect::<Vec<_>>());

    let t2 = std::time::Instant::now();
    let mut before_rim_sum = 0usize;
    for _ in 0..RIM_ITERS {
        let r = reference_circular_rim(std::hint::black_box(&rim_mesh), std::hint::black_box(0));
        before_rim_sum += std::hint::black_box(r.len());
    }
    let rim_before_ms = t2.elapsed().as_secs_f64() * 1e3;

    let t3 = std::time::Instant::now();
    let mut after_rim_sum = 0usize;
    for _ in 0..RIM_ITERS {
        let r = std::hint::black_box(&rim_mesh).circular_rim(std::hint::black_box(0));
        after_rim_sum += std::hint::black_box(r.len());
    }
    let rim_after_ms = t3.elapsed().as_secs_f64() * 1e3;
    assert_eq!(before_rim_sum, after_rim_sum);

    println!(
        "bench_surface_patch_ab: P={PATCH_FACES} E={PATCH_EDGES} iters={PATCH_ITERS} before_ms={patch_before_ms:.3} after_ms={patch_after_ms:.3} speedup={:.1}x",
        patch_before_ms / patch_after_ms.max(1e-9),
    );
    println!(
        "bench_circular_rim_ab: R={RIM_ARCS} E={RIM_TOTAL_EDGES} P={RIM_ARCS} iters={RIM_ITERS} before_ms={rim_before_ms:.3} after_ms={rim_after_ms:.3} speedup={:.1}x",
        rim_before_ms / rim_after_ms.max(1e-9),
    );
}

#[test]
fn cubic_and_conic_segments_measure_exactly() {
    use cad_values::{Loop2, Seg2, Vec2};
    // An ellipse (a = 5, b = 3) as four quarter conics: area π a b.
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let (a, b) = (5.0, 3.0);
    let q = |p0: Vec2, c: Vec2, p1: Vec2| Seg2::Conic { a: p0, apex: c, b: p1, w };
    let e = Loop2 {
        segs: vec![
            q(Vec2::new(a, 0.0), Vec2::new(a, b), Vec2::new(0.0, b)),
            q(Vec2::new(0.0, b), Vec2::new(-a, b), Vec2::new(-a, 0.0)),
            q(Vec2::new(-a, 0.0), Vec2::new(-a, -b), Vec2::new(0.0, -b)),
            q(Vec2::new(0.0, -b), Vec2::new(a, -b), Vec2::new(a, 0.0)),
        ],
    };
    assert!((e.signed_area() - std::f64::consts::PI * a * b).abs() < 1e-9, "{}", e.signed_area());
    for s in &e.segs {
        let m = s.point_at(0.37);
        assert!(((m.x / a).det_powi(2) + (m.y / b).det_powi(2) - 1.0).abs() < 1e-12);
    }
    // A cubic on a straight line has the line's length; reversing flips the area sign.
    let c = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(1.0, 0.0), p2: Vec2::new(2.0, 0.0), p3: Vec2::new(3.0, 0.0) };
    assert!((c.length() - 3.0).abs() < 1e-12);
    // Square with one bulging cubic side: area = 1 + the cubic's area over the chord.
    let bulge = Seg2::Cubic { p0: Vec2::new(1.0, 0.0), p1: Vec2::new(1.5, 1.0 / 3.0), p2: Vec2::new(1.5, 2.0 / 3.0), p3: Vec2::new(1.0, 1.0) };
    let sq = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(1.0, 0.0) },
            bulge,
            Seg2::Line { a: Vec2::new(1.0, 1.0), b: Vec2::new(0.0, 1.0) },
            Seg2::Line { a: Vec2::new(0.0, 1.0), b: Vec2::new(0.0, 0.0) },
        ],
    };
    // x(t) - 1 = 1.5 t(1-t) (Bernstein: 3·0.5·t(1-t)²+3·0.5·t²(1-t)), y = t: ∫ 1.5 t(1-t) dt = 0.25.
    assert!((sq.signed_area() - 1.25).abs() < 1e-12, "{}", sq.signed_area());
    let rev = bulge.reversed();
    assert!((rev.area_term() + bulge.area_term()).abs() < 1e-12);
    assert!(bulge.polyline(1e-4).len() > 4);
    // Halves cover the same curve.
    let (l, r) = bulge.split_half();
    assert!(l.point_at(0.5).dist(bulge.point_at(0.25)) < 1e-12);
    assert!(r.point_at(0.5).dist(bulge.point_at(0.75)) < 1e-12);
    // Conic halves are re-parameterised but stay on the ellipse.
    let (l2, r2) = e.segs[0].split_half();
    for t in [0.1, 0.5, 0.9] {
        for q in [l2.point_at(t), r2.point_at(t)] {
            assert!(((q.x / a).det_powi(2) + (q.y / b).det_powi(2) - 1.0).abs() < 1e-12, "{q:?}");
        }
    }
    for (seg, (l, r)) in [(bulge, (l, r)), (e.segs[0], (l2, r2))] {
        assert!(l.end().dist(r.start()) < 1e-12);
        assert!((l.area_term() + r.area_term() - seg.area_term()).abs() < 1e-12);
    }
}

#[test]
fn split_at_and_closest_param() {
    use cad_values::{Seg2, Vec2};
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = Seg2::Conic { a: Vec2::new(10.0, 0.0), apex: Vec2::new(10.0, 10.0), b: Vec2::new(0.0, 10.0), w };
    for t in [0.2, 0.5, 0.8] {
        let (l, r) = quarter.split_at(t);
        assert!(l.end().dist(quarter.point_at(t)) < 1e-12 && r.start().dist(l.end()) < 1e-12);
        for s in [0.3, 0.7] {
            assert!((l.point_at(s).len() - 10.0).abs() < 1e-12 && (r.point_at(s).len() - 10.0).abs() < 1e-12);
        }
        assert!((l.area_term() + r.area_term() - quarter.area_term()).abs() < 1e-12);
    }
    let c = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(1.0, 2.0), p2: Vec2::new(3.0, 2.0), p3: Vec2::new(4.0, 0.0) };
    let q = c.point_at(0.37);
    assert!((c.closest_param(q + Vec2::new(0.0, 0.0)) - 0.37).abs() < 1e-9);
    let (l, r) = c.split_at(0.37);
    assert!(l.end().dist(q) < 1e-12 && r.start().dist(q) < 1e-12);
    assert!((quarter.closest_param(Vec2::new(20.0, 20.0)) - 0.5).abs() < 1e-9);
    // A part between two parameters ends where the whole is there, for every kind; a conic's too,
    // though its tail after the first cut is re-normalised.
    let skew = Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(-4.0, -2.0), b: Vec2::new(1.0, 2.0), w: 1.19 };
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 3.0, start: 0.5, sweep: -2.0 };
    for seg in [quarter, skew, c, arc, Seg2::Line { a: Vec2::ZERO, b: Vec2::new(3.0, 1.0) }] {
        for (t0, t1) in [(0.0, 0.4), (0.3, 0.7), (0.6, 1.0), (0.1, 0.1 + 1e-6)] {
            let piece = seg.part(t0, t1);
            assert!(piece.start().dist(seg.point_at(t0)) < 1e-12 && piece.end().dist(seg.point_at(t1)) < 1e-12, "{seg:?} {t0} {t1}");
            assert_eq!(std::mem::discriminant(&piece), std::mem::discriminant(&seg));
        }
    }
}

/// An axis-aligned box as a closed mesh, with `n` x `n` quads on each side.
fn box_mesh(min: Vec3, max: Vec3, n: usize) -> Mesh {
    let mut m = Mesh::default();
    let s = max - min;
    let at = |c: [f64; 3]| min + Vec3::new(s.x * c[0], s.y * c[1], s.z * c[2]);
    for axis in 0..3 {
        for side in [0.0, 1.0] {
            for i in 0..n {
                for j in 0..n {
                    let corner = |a: usize, b: usize| {
                        let mut c = [0.0; 3];
                        c[axis] = side;
                        c[(axis + 1) % 3] = a as f64 / n as f64;
                        c[(axis + 2) % 3] = b as f64 / n as f64;
                        at(c)
                    };
                    let k = m.positions.len() as u32;
                    m.positions.extend([corner(i, j), corner(i + 1, j), corner(i + 1, j + 1), corner(i, j + 1)]);
                    m.triangles.extend(if side > 0.0 { [[k, k + 1, k + 2], [k, k + 2, k + 3]] } else { [[k, k + 2, k + 1], [k, k + 3, k + 2]] });
                    // Faces: 2 * axis, plus one on the far side.
                    m.tri_face.extend([(2 * axis) as u32 + side as u32; 2]);
                }
            }
        }
    }
    m
}

#[test]
fn meshes_cross_only_where_their_surfaces_pass_through_each_other() {
    let cube = |x: f64, y: f64, n: usize| box_mesh(Vec3::new(x, y, 0.0), Vec3::new(x + 10.0, y + 10.0, 10.0), n);
    let a = cube(0.0, 0.0, 1);
    // A corner 0.15 deep in the other cube (0.02 % of its volume), and a deep overlap.
    for (x, y, n) in [(9.85, 3.0, 1), (9.85, 3.0, 7), (9.85, 9.85, 2), (5.0, 5.0, 3)] {
        assert!(a.crosses(&cube(x, y, n), 0.01), "{x} {y} {n}");
        assert!(cube(x, y, n).crosses(&a, 0.01), "{x} {y} {n}");
    }
    // Apart, touching on a face or an edge, and the same body.
    for (x, y, n) in [(10.5, 0.0, 1), (10.0, 0.0, 1), (10.0, 3.0, 5), (10.0, 10.0, 2), (0.0, 0.0, 1), (0.0, 0.0, 4)] {
        assert!(!a.crosses(&cube(x, y, n), 0.01), "{x} {y} {n}");
    }
    // One inside the other, standing on a face, and sharing a face plane from inside.
    let inner = box_mesh(Vec3::new(2.0, 2.0, 2.0), Vec3::new(8.0, 8.0, 8.0), 2);
    let on_top = box_mesh(Vec3::new(2.0, 2.0, 10.0), Vec3::new(8.0, 8.0, 14.0), 2);
    let flush = box_mesh(Vec3::new(2.0, 2.0, 4.0), Vec3::new(8.0, 8.0, 10.0), 2);
    assert!(!a.crosses(&inner, 0.01) && !inner.crosses(&a, 0.01));
    assert!(!a.crosses(&on_top, 0.01) && !a.crosses(&flush, 0.01));
    // A slab overlap between faces that are parallel or in one plane has no crossing.
    assert!(!a.crosses(&cube(9.85, 0.0, 1), 0.01));
    // Passing through by less than the tolerance doesn't count.
    assert!(!a.crosses(&cube(9.995, 3.0, 1), 0.01));
    assert!(!a.crosses(&cube(9.85, 3.0, 1), f64::NAN));
    // Crossings left out where the caller knows better: only those, by where they are.
    let corner = cube(9.85, 9.85, 2);
    assert!(!a.crosses_except(&corner, 0.01, |_, _, _| true));
    assert!(!a.crosses_except(&corner, 0.01, |p, _, _| p.x > 9.8 && p.y > 9.8));
    assert!(a.crosses_except(&corner, 0.01, |p, _, _| p.x < 9.8));
    // And by the faces that cross: `a`'s side at x = 10 through the corner's at y = 9.85, and
    // `a`'s at y = 10 through the corner's at x = 9.85.
    assert!(!a.crosses_except(&corner, 0.01, |_, f, g| matches!((f, g), (1, 2) | (3, 0))));
    assert!(a.crosses_except(&corner, 0.01, |_, f, g| (f, g) == (1, 2)));
    assert!(a.crosses_except(&corner, 0.01, |_, f, g| (f, g) == (3, 0)));
}

/// A closed box mesh `[x0, x0+a] x [y0, y0+b] x [z0, z0+c]`, outward-facing.
fn offset_box(o: Vec3, a: f64, b: f64, c: f64) -> Mesh {
    let p = |x: f64, y: f64, z: f64| o + Vec3::new(x * a, y * b, z * c);
    let positions = vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)];
    let triangles =
        vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    Mesh { positions, triangles, ..Default::default() }
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-12)
}

#[test]
fn mass_properties_of_a_box_match_the_closed_form() {
    let (a, b, c) = (20.0, 30.0, 40.0);
    let m = offset_box(Vec3::ZERO, a, b, c).mass_properties().expect("a closed box has mass properties");
    let v = a * b * c;
    assert!(close(m.volume, v, 1e-12), "{m:?}");
    assert!((m.centroid - Vec3::new(10.0, 15.0, 20.0)).len() < 1e-9, "{m:?}");
    let i = m.inertia;
    assert!(close(i[0][0], v * (b * b + c * c) / 12.0, 1e-9), "{i:?}");
    assert!(close(i[1][1], v * (a * a + c * c) / 12.0, 1e-9), "{i:?}");
    assert!(close(i[2][2], v * (a * a + b * b) / 12.0, 1e-9), "{i:?}");
    for (r, cc) in [(0, 1), (0, 2), (1, 2)] {
        assert!(i[r][cc].abs() < 1e-6 && i[cc][r].abs() < 1e-6, "{i:?}");
    }
}

#[test]
fn mass_properties_of_a_cylinder_are_close() {
    // A cylinder of radius 10 and height 30 along z, 256 sides, capped by fans.
    let (r, h, n) = (10.0, 30.0, 256usize);
    let mut positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, h)];
    for k in 0..n {
        let t = std::f64::consts::TAU * k as f64 / n as f64;
        positions.push(Vec3::new(r * t.det_cos(), r * t.det_sin(), 0.0));
        positions.push(Vec3::new(r * t.det_cos(), r * t.det_sin(), h));
    }
    let mut triangles = Vec::new();
    for k in 0..n as u32 {
        let (b0, t0) = (2 + 2 * k, 3 + 2 * k);
        let (b1, t1) = (2 + 2 * ((k + 1) % n as u32), 3 + 2 * ((k + 1) % n as u32));
        triangles.push([0, b1, b0]);
        triangles.push([1, t0, t1]);
        triangles.push([b0, b1, t1]);
        triangles.push([b0, t1, t0]);
    }
    let m = Mesh { positions, triangles, ..Default::default() }.mass_properties().expect("closed");
    let v = std::f64::consts::PI * r * r * h;
    assert!(close(m.volume, v, 1e-3), "{m:?}");
    assert!(close(m.inertia[2][2], m.volume * r * r / 2.0, 1e-3), "{m:?}");
    assert!(close(m.inertia[0][0], m.volume * (3.0 * r * r + h * h) / 12.0, 1e-3), "{m:?}");
}

#[test]
fn mass_properties_are_translation_invariant_about_the_centroid() {
    let at_origin = offset_box(Vec3::ZERO, 20.0, 30.0, 40.0).mass_properties().unwrap();
    let moved = offset_box(Vec3::new(100.0, -50.0, 7.0), 20.0, 30.0, 40.0).mass_properties().unwrap();
    assert!((moved.centroid - Vec3::new(110.0, -35.0, 27.0)).len() < 1e-9, "{moved:?}");
    for r in 0..3 {
        for c in 0..3 {
            assert!((moved.inertia[r][c] - at_origin.inertia[r][c]).abs() <= 1e-9 * at_origin.inertia[0][0], "{r}{c}");
        }
    }
}

#[test]
fn a_distant_tetrahedron_keeps_its_centroidal_inertia() {
    let base = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    let (a, b, c) = (4.0, 8.0, 12.0);
    let mesh = Mesh {
        positions: vec![base, base + Vec3::X * a, base + Vec3::Y * b, base + Vec3::Z * c],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        ..Default::default()
    };
    let m = mesh.mass_properties().unwrap();
    let volume = a * b * c / 6.0;
    assert!(close(m.volume, volume, 1e-12), "{m:?}");
    assert!((m.centroid - (base + Vec3::new(a, b, c) / 4.0)).len() < 1e-9, "{m:?}");
    // For a uniform right tetrahedron Var(x) = 3a²/80 and Cov(x,y) = -ab/80.
    let expected = [[3.0 * (b * b + c * c), a * b, a * c], [a * b, 3.0 * (a * a + c * c), b * c], [a * c, b * c, 3.0 * (a * a + b * b)]];
    for (got, want) in m.inertia.iter().flatten().zip(expected.iter().flatten()) {
        assert!(close(*got, volume * want / 80.0, 1e-10), "{m:?}");
    }
}

#[test]
fn mass_properties_of_an_inward_facing_box_are_positive() {
    let mut m = offset_box(Vec3::ZERO, 2.0, 3.0, 4.0);
    for t in &mut m.triangles {
        t.swap(1, 2);
    }
    let p = m.mass_properties().unwrap();
    assert!(close(p.volume, 24.0, 1e-12) && p.inertia[0][0] > 0.0, "{p:?}");
}

#[test]
fn mass_properties_of_an_open_or_empty_mesh_are_none() {
    let mut open = offset_box(Vec3::ZERO, 20.0, 30.0, 40.0);
    open.triangles.truncate(10);
    assert!(open.mass_properties().is_none(), "a box missing a face has no mass");
    assert!(Mesh::default().mass_properties().is_none());
}

#[test]
fn mass_properties_need_consistently_oriented_faces() {
    // Every edge still has two triangles, but one face of the box points inwards: its signed
    // volume would cancel part of the rest.
    let mut m = offset_box(Vec3::ZERO, 20.0, 30.0, 40.0);
    for t in m.triangles.iter_mut().take(2) {
        t.swap(1, 2);
    }
    assert!(m.mass_properties().is_none());
}

/// `m` with every vertex moved by the linear map `l` (row by row).
fn mapped(m: &Mesh, l: &inertia::Tensor3) -> Mesh {
    let apply = |p: Vec3| {
        let [x, y, z] = l.map(|r| r[0] * p.x + r[1] * p.y + r[2] * p.z);
        Vec3::new(x, y, z)
    };
    Mesh { positions: m.positions.iter().map(|p| apply(*p)).collect(), triangles: m.triangles.clone(), ..Default::default() }
}

fn tensors_close(a: &inertia::Tensor3, b: &inertia::Tensor3, tol: f64) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= tol)
}

#[test]
fn gyration_follows_a_rotation_a_scale_and_a_mirror_of_the_body() {
    let base = offset_box(Vec3::new(5.0, -3.0, 2.0), 20.0, 30.0, 40.0);
    let props = base.mass_properties().unwrap();
    let g = props.gyration().unwrap();
    assert!(tensors_close(&inertia::from_gyration(&g, props.volume), &props.inertia, 1e-6 * props.inertia[0][0]));
    let (c, s) = (30f64.to_radians().det_cos(), 30f64.to_radians().det_sin());
    let (cx, sx) = (20f64.to_radians().det_cos(), 20f64.to_radians().det_sin());
    let turn_z = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
    let turn_x = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let turn = [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| turn_z[i][k] * turn_x[k][j]).sum::<f64>()));
    for l in [turn, [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.5]], [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]] {
        let moved = mapped(&base, &l).mass_properties().expect("a mapped box is still closed");
        let want = moved.inertia;
        let got = inertia::from_gyration(&inertia::transformed(&g, &l), moved.volume);
        assert!(tensors_close(&got, &want, 1e-6 * want[0][0].abs().max(want[2][2].abs())), "{l:?}\n{got:?}\n{want:?}");
    }
}

#[test]
fn principal_axes_of_a_turned_box_are_its_edges() {
    let (a, b, c) = (20.0, 30.0, 40.0);
    let v = a * b * c;
    let (cs, sn) = (30f64.to_radians().det_cos(), 30f64.to_radians().det_sin());
    let turn = [[cs, -sn, 0.0], [sn, cs, 0.0], [0.0, 0.0, 1.0]];
    let m = mapped(&offset_box(Vec3::ZERO, a, b, c), &turn).mass_properties().unwrap();
    assert!(m.inertia[0][1].abs() > 1.0, "turned about z, the box has a product of inertia: {:?}", m.inertia);
    let (moments, axes) = inertia::principal(&m.inertia, 0.0).unwrap();
    // Smallest about the longest edge (z), largest about the shortest (the turned x).
    let want = [v * (a * a + b * b) / 12.0, v * (a * a + c * c) / 12.0, v * (b * b + c * c) / 12.0];
    for (got, want) in moments.iter().zip(want) {
        assert!(close(*got, want, 1e-9), "{moments:?} {want}");
    }
    let edges = [Vec3::Z, Vec3::new(-sn, cs, 0.0), Vec3::new(cs, sn, 0.0)];
    for (axis, edge) in axes.iter().zip(edges) {
        assert!((axis.dot(edge).abs() - 1.0).abs() < 1e-9, "{axes:?}");
    }
    assert!((axes[0].cross(axes[1]) - axes[2]).len() < 1e-12, "right-handed: {axes:?}");
    // The first two point along the world axis nearest them: +z, then +y.
    assert!(axes[0].z > 0.0 && axes[1].y > 0.0, "{axes:?}");
}

#[test]
fn shifted_inertia_about_a_box_corner_matches_the_closed_form() {
    let (a, b, c) = (20.0, 30.0, 40.0);
    let m = offset_box(Vec3::ZERO, a, b, c).mass_properties().unwrap();
    let mass = 3.0 * m.volume;
    let at_centre = m.inertia.map(|r| r.map(|x| 3.0 * x));
    let corner = inertia::shifted(&at_centre, mass, Vec3::ZERO - m.centroid);
    let want = [
        [mass * (b * b + c * c) / 3.0, -mass * a * b / 4.0, -mass * a * c / 4.0],
        [-mass * a * b / 4.0, mass * (a * a + c * c) / 3.0, -mass * b * c / 4.0],
        [-mass * a * c / 4.0, -mass * b * c / 4.0, mass * (a * a + b * b) / 3.0],
    ];
    assert!(tensors_close(&corner, &want, 1e-9 * want[0][0]), "{corner:?}");
}

#[test]
fn principal_axes_of_equal_zero_or_broken_tensors() {
    let sphere = [[5.0, 0.0, 0.0], [0.0, 5.0, 0.0], [0.0, 0.0, 5.0]];
    assert_eq!(inertia::principal(&sphere, 0.0), Some(([5.0; 3], [Vec3::X, Vec3::Y, Vec3::Z])));
    for (moments, equal) in [
        ([1.0, 2.0, 3.0], [false, false]),
        ([1.0, 1.0004, 3.0], [true, false]),
        ([1.0, 2.999, 3.0], [false, true]),
        ([3.0; 3], [true, true]),
        ([0.0; 3], [true, true]),
    ] {
        assert_eq!(inertia::equal_moments(&moments, inertia::EQUAL_MEASURED), equal, "{moments:?}");
    }
    assert_eq!(inertia::principal(&[[0.0; 3]; 3], 0.0), Some(([0.0; 3], [Vec3::X, Vec3::Y, Vec3::Z])));
    assert!(inertia::principal(&[[f64::NAN, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], 0.0).is_none());
    assert!(inertia::principal(&[[f64::INFINITY, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], 0.0).is_none());
    // Products of inertia far larger than the moments still settle.
    let (moments, _) = inertia::principal(&[[1.0, 1e12, 0.0], [1e12, 1.0, 0.0], [0.0, 0.0, 1.0]], 0.0).unwrap();
    assert!(close(moments[0], -1e12, 1e-9) && close(moments[2], 1e12, 1e-9), "{moments:?}");
    // A tessellated pin along z: x and y differ in the fifth digit, with a stray product between
    // them. Exactly, their axes are turned at random; counted as equal, they are X and Y.
    let pin = [[7.99497, -0.000535, 0.0], [-0.000535, 7.99536, 0.0], [0.0, 0.0, 5.18447]];
    let (_, exact) = inertia::principal(&pin, 0.0).unwrap();
    assert!(exact[1].x.abs() < 0.99, "{exact:?}");
    assert_eq!(inertia::principal(&pin, 1e-3).map(|(_, axes)| axes), Some([Vec3::Z, Vec3::X, Vec3::Y]));
    // The same with the round pair smallest (a disc), and all three alike (a cube's tessellation).
    let disc = [[3.00001, 0.0002, 0.0], [0.0002, 3.0, 0.0], [0.0, 0.0, 6.0]];
    assert_eq!(inertia::principal(&disc, 1e-3).map(|(_, axes)| axes), Some([Vec3::X, Vec3::Y, Vec3::Z]));
    let cube = [[2.0, 1e-5, 0.0], [1e-5, 2.0001, 0.0], [0.0, 0.0, 1.9999]];
    assert_eq!(inertia::principal(&cube, 1e-3).map(|(_, axes)| axes), Some([Vec3::X, Vec3::Y, Vec3::Z]));
}

mod close_pairs {
    use super::*;

    /// A small deterministic generator, so the random cases below repeat from run to run.
    struct Lcg(u64);

    impl Lcg {
        fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        fn point(&mut self) -> Vec3 {
            Vec3::new(self.unit(), self.unit(), self.unit())
        }
    }

    fn boxed(tri: [Vec3; 3]) -> BoxedTriangle {
        let mut bounds = Aabb3::EMPTY;
        for p in tri {
            bounds.add(p);
        }
        (tri, bounds)
    }

    /// `count` small triangles scattered over a cube of side `spread` at `origin`. On the lattice their
    /// corners sit on whole numbers, so many touch exactly, share edges or lie in one plane.
    fn scatter(rng: &mut Lcg, count: usize, origin: Vec3, spread: f64, size: f64, lattice: bool) -> Vec<BoxedTriangle> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let centre = origin + rng.point() * spread;
            let mut tri = [Vec3::ZERO; 3];
            for corner in &mut tri {
                let mut p = centre + (rng.point() - Vec3::new(0.5, 0.5, 0.5)) * (2.0 * size);
                if lattice {
                    p = Vec3::new(p.x.round(), p.y.round(), p.z.round());
                }
                *corner = p;
            }
            out.push(boxed(tri));
        }
        out
    }

    /// A pair that "meets" for these tests: two corners within `gap` of each other.
    fn corners_meet(t: &[Vec3; 3], u: &[Vec3; 3], gap: f64) -> bool {
        t.iter().any(|p| u.iter().any(|q| p.dist(*q) <= gap))
    }

    fn boxes_close(x: &Aabb3, y: &Aabb3, gap: f64) -> bool {
        x.min.x <= y.max.x + gap
            && y.min.x <= x.max.x + gap
            && x.min.y <= y.max.y + gap
            && y.min.y <= x.max.y + gap
            && x.min.z <= y.max.z + gap
            && y.min.z <= x.max.z + gap
    }

    /// Every pair tried, which is how the contact tests worked before they used a grid.
    fn every_pair(a: &[BoxedTriangle], b: &[BoxedTriangle], gap: f64) -> bool {
        a.iter().any(|(x, xb)| b.iter().any(|(y, yb)| boxes_close(xb, yb, gap) && corners_meet(x, y, gap)))
    }

    /// A flat grid of `n` x `n` squares, two triangles each, at height `z`.
    fn flat_grid(n: usize, z: f64) -> Vec<BoxedTriangle> {
        let p = |i: usize, j: usize| Vec3::new(i as f64, j as f64, z);
        let mut out = Vec::with_capacity(2 * n * n);
        for i in 0..n {
            for j in 0..n {
                out.push(boxed([p(i, j), p(i + 1, j), p(i + 1, j + 1)]));
                out.push(boxed([p(i, j), p(i + 1, j + 1), p(i, j + 1)]));
            }
        }
        out
    }

    /// The grid hands `test` the pairs that trying every pair finds: on random triangles, on
    /// triangles that touch exactly (whole-number corners) and far from the origin.
    #[test]
    fn the_grid_finds_the_pairs_that_trying_every_pair_finds() {
        let mut rng = Lcg(0x232);
        let (mut met, mut apart) = (0, 0);
        for case in 0..600usize {
            let lattice = case % 3 == 0;
            let origin = if case % 5 == 0 { Vec3::new(1.0e6, -2.0e6, 3.0e6) } else { Vec3::ZERO };
            let gap = [1e-9, 0.01, 0.2][(case / 3) % 3];
            let (na, nb) = (1 + (rng.unit() * 150.0) as usize, 1 + (rng.unit() * 150.0) as usize);
            let shift = (rng.point() - Vec3::new(0.5, 0.5, 0.5)) * 8.0;
            let size = 0.3 + rng.unit();
            let a = scatter(&mut rng, na, origin, 5.0, size, lattice);
            let b = scatter(&mut rng, nb, origin + shift, 5.0, size, lattice);
            let want = every_pair(&a, &b, gap);
            let mut budget = usize::MAX;
            let got = find_close_pair(&a, &b, gap, &mut budget, |(x, _), (y, _)| corners_meet(x, y, gap));
            assert_eq!(got, Some(want), "case {case}: {na} x {nb} triangles, gap {gap}, lattice {lattice}");
            if want {
                met += 1;
            } else {
                apart += 1;
            }
        }
        assert!(met > 50 && apart > 50, "the cases should cover both answers: {met} meet, {apart} apart");
        let mut budget = usize::MAX;
        assert_eq!(find_close_pair(&[], &flat_grid(2, 0.0), 0.1, &mut budget, |_, _| true), Some(false));
        assert_eq!(find_close_pair(&flat_grid(2, 0.0), &[], 0.1, &mut budget, |_, _| true), Some(false));
    }

    /// Two flat meshes of 16,200 triangles each, one above the other: all their boxes overlap, which
    /// is 262 million pairs and far past a budget of 40 million.
    #[test]
    fn big_meshes_with_overlapping_boxes_are_searched_without_trying_every_pair() {
        let (low, high) = (flat_grid(90, 0.0), flat_grid(90, 0.5));
        assert!(low.len() * high.len() > 200_000_000);
        let mut budget = 40_000_000;
        assert_eq!(find_close_pair(&low, &high, 0.1, &mut budget, |(x, _), (y, _)| corners_meet(x, y, 0.1)), Some(false));
        let mut budget = 40_000_000;
        assert_eq!(find_close_pair(&low, &high, 0.6, &mut budget, |(x, _), (y, _)| corners_meet(x, y, 0.6)), Some(true));
    }

    /// A pile of triangles in one place is still a product of pairs: the budget refuses it.
    #[test]
    fn a_pile_of_triangles_in_one_place_runs_out_of_budget() {
        let pile = |height: f64| {
            let up = Vec3::Z * height;
            vec![boxed([up, Vec3::X + up, Vec3::Y + up]); 7000]
        };
        let (low, high) = (pile(0.0), pile(0.5));
        let mut budget = 40_000_000;
        // Their boxes are 0.5 apart, so within a gap of 1 every pair is a candidate: 49 million tests.
        assert_eq!(find_close_pair(&low, &high, 1.0, &mut budget, |_, _| false), None);
    }

    /// The grid's own work counts: a budget too small to file a big mesh is refused even when no
    /// pair is ever tested.
    #[test]
    fn filing_and_visiting_cells_count_against_the_budget() {
        let (low, high) = (flat_grid(30, 0.0), flat_grid(30, 5.0));
        let mut budget = 100;
        assert_eq!(find_close_pair(&low, &high, 0.1, &mut budget, |_, _| false), None);
        let mut budget = 10_000_000;
        assert_eq!(find_close_pair(&low, &high, 0.1, &mut budget, |_, _| false), Some(false));
        assert!(budget < 10_000_000, "work was counted");
    }
}

mod blend {
    use super::*;
    use cad_geom::det::DetMath;

    /// `j!` for the small orders the Hermite and quotient identities use.
    fn fact(j: usize) -> f64 {
        (1..=j).fold(1.0, |a, b| a * b as f64)
    }

    /// The derivatives 1…`order` a Bézier's control polygon carries at its end `at_end`: the j-th
    /// difference of the controls, scaled by `n!/(n − j)!`. This is the textbook endpoint identity
    /// of a Bézier, written here independently of the library's.
    fn control_derivatives(ctrl: &[Vec2], at_end: bool, order: usize) -> Vec<Vec2> {
        let c: Vec<Vec2> = if at_end { ctrl.iter().rev().copied().collect() } else { ctrl.to_vec() };
        let n = c.len() - 1;
        let (mut diffs, mut scale) = (c, 1.0);
        let mut out = Vec::new();
        for j in 1..=order {
            diffs = diffs.windows(2).map(|w| w[1] - w[0]).collect();
            scale *= (n + 1 - j) as f64;
            out.push(diffs.first().copied().unwrap_or_default() * scale);
        }
        // The reversed controls describe `P(1 − s)`, so reversing again to read the original
        // parameterisation negates the odd orders.
        if at_end {
            for (i, v) in out.iter_mut().enumerate() {
                if i % 2 == 0 {
                    *v = -*v;
                }
            }
        }
        out
    }

    #[test]
    fn hermite_bezier_meets_the_derivative_data_at_both_ends() {
        let (p0, p1) = (Vec2::new(1.0, 2.0), Vec2::new(-3.0, 4.5));
        let d0 = [Vec2::new(2.0, 1.0), Vec2::new(-0.5, 3.0), Vec2::new(1.5, 1.0), Vec2::new(0.25, -2.0)];
        let d1 = [Vec2::new(-1.0, 0.5), Vec2::new(2.0, -1.5), Vec2::new(-0.75, 0.5), Vec2::new(3.0, 1.25)];
        for k in 0..=MAX_DERIVATIVE_ORDER {
            let cps = hermite_bezier(p0, p1, &d0[..k], &d1[..k]).unwrap();
            assert_eq!(cps.len(), 2 * k + 2, "degree 2k+1 has 2k+2 controls");
            assert_eq!(cps[0], p0);
            assert_eq!(*cps.last().unwrap(), p1);
            for (got, want) in control_derivatives(&cps, false, k).iter().zip(&d0[..k]) {
                assert!(got.dist(*want) < 1e-11, "k={k} at t=0: {got:?} vs {want:?}");
            }
            for (got, want) in control_derivatives(&cps, true, k).iter().zip(&d1[..k]) {
                assert!(got.dist(*want) < 1e-11, "k={k} at t=1: {got:?} vs {want:?}");
            }
            // The piece is exactly the single Bézier `bezier` hands back, and its ends are the two
            // joints.
            let seg = bezier(&cps).unwrap();
            assert!(seg.start().dist(p0) < 1e-12 && seg.end().dist(p1) < 1e-12);
            for (got, want) in seg.derivatives(0.0, k).unwrap().iter().zip(&d0[..k]) {
                assert!(got.dist(*want) < 1e-10, "k={k} at t=0: {got:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn hermite_bezier_refuses_hostile_data() {
        let (p0, p1) = (Vec2::ZERO, Vec2::X);
        let d = [Vec2::Y, Vec2::X];
        assert!(hermite_bezier(p0, p1, &d, &d).is_some());
        assert!(hermite_bezier(p0, p1, &d, &d[..1]).is_none(), "the ends must agree on the order");
        assert!(hermite_bezier(p0, p1, &[Vec2::ZERO; 5], &[Vec2::ZERO; 5]).is_none(), "order above G4");
        assert!(hermite_bezier(Vec2::new(f64::NAN, 0.0), p1, &[], &[]).is_none());
        assert!(hermite_bezier(p0, p1, &[Vec2::new(f64::INFINITY, 0.0)], &[Vec2::Y]).is_none());
        assert!(hermite_bezier(p0, p1, &[], &[Vec2::Y]).is_none());
    }

    #[test]
    fn seg_derivatives_are_exact_for_lines_and_polynomial_pieces() {
        let line = Seg2::Line { a: Vec2::new(-1.0, 2.0), b: Vec2::new(3.0, 5.0) };
        let d = line.derivatives(0.0, MAX_DERIVATIVE_ORDER).unwrap();
        assert!(d[0].dist(Vec2::new(4.0, 3.0)) < 1e-12);
        assert_eq!(d[1].len() + d[2].len() + d[3].len(), 0.0, "a line has no curvature");
        let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(3.0, 9.0), p2: Vec2::new(7.0, -4.0), p3: Vec2::new(11.0, 2.0) };
        let ctrl = [Vec2::new(0.0, 0.0), Vec2::new(3.0, 9.0), Vec2::new(7.0, -4.0), Vec2::new(11.0, 2.0)];
        for (t, at_end) in [(0.0, false), (1.0, true)] {
            for (got, want) in cubic.derivatives(t, MAX_DERIVATIVE_ORDER).unwrap().iter().zip(control_derivatives(&ctrl, at_end, 4)) {
                assert!(got.dist(want) < 1e-9, "t={t}: {got:?} vs {want:?}");
            }
        }
        for t in [0.0, 0.35, 1.0] {
            assert!(cubic.derivatives(t, 1).unwrap()[0].dist(cubic.derivative(t)) < 1e-9, "t={t}");
        }
        // A degree-9 piece (the G4 blend's own shape) at both ends.
        let pts: Vec<Vec2> = (0..10).map(|i| Vec2::new(i as f64 * 0.7, (i as f64 * 1.3).det_sin())).collect();
        let seg = bezier(&pts).unwrap();
        assert!(matches!(seg, Seg2::Bezier { n: 9, .. }));
        for (t, at_end) in [(0.0, false), (1.0, true)] {
            for (got, want) in seg.derivatives(t, MAX_DERIVATIVE_ORDER).unwrap().iter().zip(control_derivatives(&pts, at_end, 4)) {
                assert!(got.dist(want) < 1e-9, "t={t}: {got:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn seg_derivatives_follow_the_circular_recurrence() {
        let arc = Seg2::Arc { center: Vec2::new(2.0, -1.0), radius: 5.0, start: 0.7, sweep: -1.9 };
        let Seg2::Arc { center, sweep, .. } = arc else { panic!("an arc") };
        for t in [0.0, 0.4, 1.0] {
            let d = arc.derivatives(t, MAX_DERIVATIVE_ORDER).unwrap();
            let p = arc.point_at(t);
            let sw2 = sweep * sweep;
            // On a circle every derivative follows from the second: P″ = −sw²(P − c), and the rest
            // differentiate that relation, so a line and an arc have zero curvature rates.
            assert!(d[1].dist((p - center) * -sw2) < 1e-9, "t={t}");
            assert!(d[2].dist(d[0] * -sw2) < 1e-9, "t={t}");
            assert!(d[3].dist(d[1] * -sw2) < 1e-9, "t={t}");
            assert!(d[0].dist(arc.derivative(t)) < 1e-9, "t={t}");
        }
    }

    #[test]
    fn seg_derivatives_of_a_conic_satisfy_the_quotient_identity() {
        let conic = Seg2::Conic { a: Vec2::new(-2.0, 0.0), apex: Vec2::new(0.0, 3.0), b: Vec2::new(4.0, 0.5), w: 0.7 };
        let Seg2::Conic { a, apex, b, w } = conic else { panic!("a conic") };
        // The rational quadratic's numerator and weight polynomials, straight from their Bernstein
        // form, and their power coefficients at `t` by differences (exact for a quadratic).
        let n_at = |x: f64| a * ((1.0 - x) * (1.0 - x)) + apex * (2.0 * w * x * (1.0 - x)) + b * (x * x);
        let d_at = |x: f64| (1.0 - x) * (1.0 - x) + 2.0 * w * x * (1.0 - x) + x * x;
        for t in [0.0, 0.25, 1.0] {
            let h = 1e-3;
            // Taylor coefficients at `t` (differences are exact for a quadratic): f, f′/1!, f″/2!.
            let coef_v = |f: &dyn Fn(f64) -> Vec2| [f(t), (f(t + h) - f(t - h)) / (2.0 * h), (f(t + h) - f(t) * 2.0 + f(t - h)) / (2.0 * h * h)];
            let coef_s = |f: &dyn Fn(f64) -> f64| [f(t), (f(t + h) - f(t - h)) / (2.0 * h), (f(t + h) - f(t) * 2.0 + f(t - h)) / (2.0 * h * h)];
            let n = coef_v(&n_at);
            let d = coef_s(&d_at);
            let got = conic.derivatives(t, MAX_DERIVATIVE_ORDER).unwrap();
            // Taylor coefficients of P: P(t) and P⁽ʲ⁾(t)/j!. Leibniz on N = P·D then reads
            // Σ xᵢ·dⱼ₋ᵢ = nⱼ at every order, which the quotient rule must reproduce.
            let x: Vec<Vec2> = std::iter::once(conic.point_at(t)).chain(got.iter().enumerate().map(|(i, v)| *v / fact(i + 1))).collect();
            for j in 0..=4usize {
                let lhs: Vec2 = (0..=j).fold(Vec2::ZERO, |acc, i| acc + x[i] * d.get(j - i).copied().unwrap_or(0.0));
                let rhs = n.get(j).copied().unwrap_or(Vec2::ZERO);
                assert!(lhs.dist(rhs) < 1e-8 * rhs.len().max(1.0), "t={t} j={j}: {lhs:?} vs {rhs:?}");
            }
            assert!(got[0].dist(conic.derivative(t)) < 1e-8, "t={t}");
        }
    }

    #[test]
    fn seg_derivatives_refuse_hostile_input_and_degenerate_pieces() {
        let c = Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::X, p2: Vec2::Y, p3: Vec2::X + Vec2::Y };
        assert!(c.derivatives(0.0, MAX_DERIVATIVE_ORDER + 1).is_none(), "no order above G4");
        assert!(c.derivatives(f64::NAN, 2).is_none());
        let nan = Seg2::Line { a: Vec2::new(f64::NAN, 0.0), b: Vec2::X };
        assert!(nan.derivatives(0.0, 1).is_none());
        // A conic whose weight vanishes is a straight chord drawn at zero speed: its derivatives
        // are finite, but the first is zero, which is what a blend refuses.
        let flat = Seg2::Conic { a: Vec2::ZERO, apex: Vec2::new(1.0, 1.0), b: Vec2::new(2.0, 0.0), w: 0.0 };
        let d = flat.derivatives(0.0, 1).unwrap();
        assert_eq!(d[0], Vec2::ZERO);
    }
}

#[test]
fn a_box_from_points_holds_them_and_grows() {
    let b: Aabb3 = [Vec3::new(1.0, 2.0, 3.0), Vec3::new(-1.0, 0.0, 5.0), Vec3::new(f64::INFINITY, 0.0, 0.0)].into_iter().collect();
    assert_eq!((b.min, b.max), (Vec3::new(-1.0, 0.0, 3.0), Vec3::new(1.0, 2.0, 5.0)), "the infinite point is skipped");
    assert!(b.contains(Vec3::new(0.0, 1.0, 4.0)) && !b.contains(Vec3::new(0.0, 1.0, 6.0)));
    assert!(!b.contains(Vec3::new(f64::NAN, 1.0, 4.0)));
    assert!(b.inflated(1.0).contains(Vec3::new(0.0, 1.0, 6.0)));
    assert!(Aabb3::EMPTY.inflated(1e9).is_empty() && !Aabb3::EMPTY.contains(Vec3::ZERO));
    let far = Aabb3 { min: Vec3::new(2.0, 0.0, 3.0), max: Vec3::new(3.0, 1.0, 4.0) };
    assert!(!b.meets(&far) && b.inflated(1.0).meets(&far) && !b.meets(&Aabb3::EMPTY));
    let both = b.intersection(&b.inflated(1.0).intersection(&Aabb3 { min: Vec3::new(0.0, 1.0, 4.0), max: Vec3::new(9.0, 9.0, 9.0) }));
    assert_eq!((both.min, both.max), (Vec3::new(0.0, 1.0, 4.0), Vec3::new(1.0, 2.0, 5.0)));
    assert!(b.intersection(&far).is_empty());
}

/// One segment of each kind: a line, an arc, a cubic, a conic and a quintic Bézier.
fn every_kind_of_segment() -> [Seg2; 5] {
    let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
    for (i, q) in p.iter_mut().take(6).enumerate() {
        *q = Vec2::new(i as f64, (i * i) as f64 * 0.3);
    }
    [
        Seg2::Line { a: Vec2::new(1.0, 2.0), b: Vec2::new(4.0, -1.0) },
        Seg2::Arc { center: Vec2::new(2.0, 1.0), radius: 3.0, start: 0.4, sweep: -2.1 },
        Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::new(1.0, 2.0), p2: Vec2::new(3.0, 2.0), p3: Vec2::new(4.0, 0.0) },
        Seg2::Conic { a: Vec2::new(10.0, 0.0), apex: Vec2::new(10.0, 10.0), b: Vec2::new(0.0, 10.0), w: std::f64::consts::FRAC_1_SQRT_2 },
        Seg2::Bezier { n: 5, p },
    ]
}

/// A mirrored map moves every kind of segment exactly too: after a mirror in the x axis, a turn of
/// 0.7, a scale of 2.5 and a shift, each segment's points are the original's mapped, its length
/// scales and an arc's sweep reverses. And the arc numbers the sheet-metal flat and the sketch
/// mirror wrote out by hand come out bit for bit.
#[test]
fn a_mirrored_map_moves_each_kind_of_segment_exactly() {
    let (angle, scale, shift) = (0.7, 2.5, Vec2::new(-3.0, 11.0));
    let (sin, cos) = det::sin_cos(angle);
    let f = |p: Vec2| Vec2::new(cos * p.x + sin * p.y, sin * p.x - cos * p.y) * scale + shift;
    for seg in every_kind_of_segment() {
        let moved = seg.mapped(f, ArcMap { angle, mirrored: true, scale });
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            assert!((moved.point_at(t) - f(seg.point_at(t))).len() < 1e-9, "{seg:?} at {t}");
        }
        assert!((moved.length() - seg.length() * scale).abs() < 1e-9 * seg.length().max(1.0), "{seg:?}");
        if let (Seg2::Arc { sweep: s, .. }, Seg2::Arc { sweep: m, .. }) = (seg, moved) {
            assert_eq!(m, -s);
        }
    }
    // The sketch mirror's -start (a +0.0 start to -0.0), the mirrored flat's π - start, and the
    // flat's rot - start mirrored or rot + start not.
    let start_of = |s: Seg2| if let Seg2::Arc { start, .. } = s { start } else { f64::NAN };
    let arc = |start: f64| Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start, sweep: 1.0 };
    let same = |p: Vec2| p;
    for (start, angle, mirrored, want) in [
        (0.4, -0.0, true, -0.4),
        (0.0, -0.0, true, -0.0),
        (0.4, std::f64::consts::PI, true, std::f64::consts::PI - 0.4),
        (0.4, 1.1, true, 1.1 - 0.4),
        (0.4, 1.1, false, 1.1 + 0.4),
    ] {
        assert_eq!(start_of(arc(start).mapped(same, ArcMap::turn(angle, mirrored))).to_bits(), f64::to_bits(want), "{start} {angle} {mirrored}");
    }
}

/// A rigid map's arc map comes from where it puts the origin and the unit axes: the x axis's turn,
/// whether the axes come out reversed, and a scale of exactly 1, whatever the shift.
#[test]
fn a_rigid_maps_arc_map_is_its_turn_and_its_mirror() {
    let (sin, cos) = det::sin_cos(0.7);
    let shift = Vec2::new(-3.0, 11.0);
    let mirrored = |p: Vec2| Vec2::new(cos * p.x + sin * p.y, sin * p.x - cos * p.y) + shift;
    let turned = |p: Vec2| Vec2::new(cos * p.x - sin * p.y, sin * p.x + cos * p.y) + shift;
    for (arc, mirror) in [(ArcMap::rigid(mirrored), true), (ArcMap::rigid(turned), false)] {
        assert!((arc.angle - 0.7).abs() < 1e-12 && arc.mirrored == mirror && arc.scale == 1.0, "{arc:?}");
    }
    assert_eq!(ArcMap::rigid(|p| p), ArcMap::turn(0.0, false));
}

/// A similarity moves every kind of segment exactly: the moved segment's points are the original's
/// points moved, its length scales, and an arc stays an arc turning the same way.
#[test]
fn a_similarity_moves_each_kind_of_segment_exactly() {
    let m = Similarity2::new(2.5, 0.7, Vec2::new(-3.0, 11.0)).unwrap();
    let segments = every_kind_of_segment();
    for seg in segments {
        let moved = seg.similar(&m);
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            assert!((moved.point_at(t) - m.apply(seg.point_at(t))).len() < 1e-9, "{seg:?} at {t}");
        }
        assert!((moved.length() - seg.length() * m.scale()).abs() < 1e-9 * seg.length().max(1.0), "{seg:?}");
        assert_eq!(std::mem::discriminant(&moved), std::mem::discriminant(&seg));
    }
    // An arc keeps its sweep: the turning direction survives a similarity.
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: -1.0 };
    assert!(matches!(arc.similar(&m), Seg2::Arc { sweep, .. } if sweep == -1.0));
    // The identity changes nothing.
    let identity = Similarity2::new(1.0, 0.0, Vec2::ZERO).unwrap();
    for seg in segments {
        assert_eq!(seg.similar(&identity), seg);
    }
    // A similarity scales by a finite number above 0, and turns and moves by finite ones.
    for (scale, angle, shift) in [
        (0.0, 0.0, Vec2::ZERO),
        (-1.0, 0.0, Vec2::ZERO),
        (f64::NAN, 0.0, Vec2::ZERO),
        (1.0, f64::INFINITY, Vec2::ZERO),
        (1.0, 0.0, Vec2::new(f64::NAN, 0.0)),
    ] {
        assert!(Similarity2::new(scale, angle, shift).is_none(), "{scale} {angle} {shift:?}");
    }
}

/// The display mesh and its levels of detail are the shared types, not copies: a mesh the kernel's
/// tessellation makes is the one the viewport draws, with nothing converted.
#[test]
fn the_display_mesh_and_its_levels_are_the_shared_types() {
    let mesh: cad_mesh::Mesh = crate::Mesh { positions: vec![Vec3::X], ..Default::default() };
    let level = crate::simplify::Level { error: 0.5, ..Default::default() };
    assert_eq!((mesh.positions, level.error), (vec![Vec3::X], 0.5));
}
