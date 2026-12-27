//! The rounds' topology on a block's record: which faces, edges and vertices they keep, cut
//! back and make, and which rounds they leave to the fillet sessions.
use super::*;

/// A box's record, from solidcore-ops' own box.
fn box_record(to: [f64; 3]) -> r::Brep {
    crate::make_box([0.0; 3], to)
        .unwrap()
        .to_record()
        .unwrap()
        .0
}

/// The record index of the edge whose ends are `p` and `q`.
fn edge_between(rec: &r::Brep, p: [f64; 3], q: [f64; 3]) -> u32 {
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9);
    let i = rec
        .edges
        .iter()
        .position(|e| {
            let [a, b] = e.vertices.map(|v| rec.vertices[v as usize].point);
            (near(a, p) && near(b, q)) || (near(a, q) && near(b, p))
        })
        .unwrap();
    i as u32
}

/// The twelve edges of the box from the origin to `to`.
fn all_edges(rec: &r::Brep, [a, b, c]: [f64; 3]) -> Vec<u32> {
    let mut out = Vec::new();
    for (y, z) in [(0.0, 0.0), (b, 0.0), (0.0, c), (b, c)] {
        out.push(edge_between(rec, [0.0, y, z], [a, y, z]));
    }
    for (x, z) in [(0.0, 0.0), (a, 0.0), (0.0, c), (a, c)] {
        out.push(edge_between(rec, [x, 0.0, z], [x, b, z]));
    }
    for (x, y) in [(0.0, 0.0), (a, 0.0), (0.0, b), (a, b)] {
        out.push(edge_between(rec, [x, y, 0.0], [x, y, c]));
    }
    out
}

#[test]
fn a_box_edge_rounds_into_seven_faces_keeping_the_rest() {
    let rec = box_record([10.0; 3]);
    let e = edge_between(&rec, [0.0; 3], [10.0, 0.0, 0.0]);
    let r = round(&Kernel::default(), &rec, &[e], &[1.0]).expect("built in closed form");
    r.record.validate_built().unwrap();
    assert_eq!(
        (
            r.record.faces.len(),
            r.record.edges.len(),
            r.record.vertices.len()
        ),
        (7, 15, 10)
    );
    // every face kept but the round's; the picked edge and its two vertices gone, every other
    // edge kept (four of them cut back), four new edges and vertices
    assert_eq!(r.made.len(), 1);
    assert_eq!(r.faces.iter().filter(|f| f.is_none()).count(), 1);
    assert_eq!(r.edges.iter().filter(|e| e.is_none()).count(), 4);
    assert!(!r.edges.contains(&Some(e)));
    assert_eq!(r.vertices.iter().filter(|v| v.is_none()).count(), 4);
}

#[test]
fn every_edge_of_a_box_rounds_with_ball_corners() {
    let rec = box_record([10.0; 3]);
    let edges = all_edges(&rec, [10.0; 3]);
    let r = round(&Kernel::default(), &rec, &edges, &[1.0]).expect("built in closed form");
    r.record.validate_built().unwrap();
    assert_eq!(
        (
            r.record.faces.len(),
            r.record.edges.len(),
            r.record.vertices.len()
        ),
        (26, 48, 24)
    );
    assert_eq!(r.made.len(), 20);
}

/// Rounds this does not build are left to the sessions: one wider than the faces beside it,
/// two whose strips meet on a face too narrow for both, two meeting at a corner with no third,
/// corners of different radii.
#[test]
fn rounds_it_does_not_cover_are_left_to_the_sessions() {
    let k = Kernel::default();
    let rec = box_record([10.0, 2.0, 10.0]);
    let front = edge_between(&rec, [0.0, 0.0, 10.0], [10.0, 0.0, 10.0]);
    let back = edge_between(&rec, [0.0, 2.0, 10.0], [10.0, 2.0, 10.0]);
    let side = edge_between(&rec, [0.0, 0.0, 10.0], [0.0, 2.0, 10.0]);
    // wider than the 2 wide end faces
    assert!(round(&k, &rec, &[front], &[3.0]).is_none());
    // fits alone, not beside the round of the back edge on the 2 wide top
    assert!(round(&k, &rec, &[front], &[1.5]).is_some());
    assert!(round(&k, &rec, &[front, back], &[1.5]).is_none());
    assert!(round(&k, &rec, &[front, back], &[0.5]).is_some());
    // two rounds meeting at a corner: the sessions' mitre
    assert!(round(&k, &rec, &[front, side], &[0.5]).is_none());
    // a corner of two radii
    let rec = box_record([10.0; 3]);
    let edges = all_edges(&rec, [10.0; 3]);
    let mut radii = vec![1.0; 12];
    radii[0] = 2.0;
    assert!(round(&k, &rec, &edges, &radii).is_none());
}

/// What [`round_on`] asks of the kernel's body before it copies and records it refuses only what
/// the record refuses: every edge and every two edges of a box, of the box with one of its edges
/// rounded, and of a plate with a boss of drafted walls on its corner, which has concave edges and
/// a vertex of four.
#[test]
fn edges_refused_before_the_record_are_refused_by_it() {
    /// How many of `b`'s edges and pairs of edges are refused before the record.
    fn sieved(k: &mut Kernel, b: &Brep) -> solidcore::Result<usize> {
        let edges = b.edge_list().to_vec();
        let mut n = 0;
        for (i, &e) in edges.iter().enumerate() {
            for &f in &edges[i..] {
                let picked = if e == f { vec![e] } else { vec![e, f] };
                if may_be_rounds(b, &picked)? && may_end(b, &picked)? {
                    continue;
                }
                n += 1;
                let (_, rec, _, at) = record_of(k, b, &picked)?.unwrap();
                assert!(round(k, &rec, &at, &[0.5]).is_none(), "{picked:?}");
            }
        }
        Ok(n)
    }
    let body = crate::make_box([0.0; 3], [10.0, 8.0, 6.0]).unwrap();
    let refused = crate::session::measure_body("exact_round_sieve", &body, |k, b| {
        let first = b.edge_list()[0];
        let (rounded, _) = round_on(k, b, &[first], &[1.0])?.unwrap();
        Ok(vec![sieved(k, b)?, sieved(k, &rounded)?])
    })
    .unwrap();
    // the box's: the three pairs at each of its eight corners
    assert_eq!(refused[0], 24);
    assert!(refused[1] > 24, "{refused:?}");

    let plate = crate::make_box([0.0; 3], [20.0, 6.0, 20.0]).unwrap();
    let boss = crate::body::make_wedge([0.0, 6.0, 0.0], [8.0, 5.0, 8.0], [2.0, 6.0], [2.0, 6.0]);
    let union = crate::boolean::BooleanOp::Union;
    let part = crate::boolean::boolean(plate, boss.unwrap(), union)
        .unwrap()
        .unwrap();
    let (refused, of_four) = crate::session::measure_body("exact_round_sieve", &part, |k, b| {
        let mut of_four = 0;
        for &v in b.vertex_list() {
            of_four += usize::from(vertex::edges(b, v, None)?.len() == 4);
        }
        Ok(vec![sieved(k, b)?, of_four])
    })
    .map(|counts| (counts[0], counts[1]))
    .unwrap();
    assert!(refused > 0 && of_four > 0, "{refused} {of_four}");
}

/// The record of the convex polyhedron with corners `points` and faces `faces`, each a cycle
/// of corners counter-clockwise about its outward normal: each face on its plane with the
/// outward normal as the natural one, each edge a line used by its two faces.
fn polyhedron_record(points: &[[f64; 3]], faces: &[Vec<usize>]) -> r::Brep {
    let sub = |p: [f64; 3], q: [f64; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let cross = |p: [f64; 3], q: [f64; 3]| {
        [
            p[1] * q[2] - p[2] * q[1],
            p[2] * q[0] - p[0] * q[2],
            p[0] * q[1] - p[1] * q[0],
        ]
    };
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<r::EdgeUseRef>> = Vec::new();
    let mut out = Vec::new();
    for (fi, cycle) in faces.iter().enumerate() {
        // the plane's axes square to each other, not of unit length: (u, v) of a point are its
        // projections over the axes' squared lengths
        let o = points[cycle[0]];
        let u = sub(points[cycle[1]], o);
        let normal = cross(u, sub(points[cycle[2]], o));
        let v = cross(normal, u);
        let uv = |p: [f64; 3]| [dot(sub(p, o), u) / dot(u, u), dot(sub(p, o), v) / dot(v, v)];
        let mut edges = Vec::new();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for k in 0..cycle.len() {
            let (p, q) = (cycle[k], cycle[(k + 1) % cycle.len()]);
            let (e, forward) = if let Some(e) = ends.iter().position(|&x| x == (q, p)) {
                (e, false)
            } else {
                ends.push((p, q));
                uses.push(Vec::new());
                (ends.len() - 1, true)
            };
            uses[e].push(r::EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: k as u32,
                upper: !forward,
            });
            let (s0, s1) = (uv(points[p]), uv(points[q]));
            for w in [s0, s1] {
                for i in 0..2 {
                    lo[i] = lo[i].min(w[i]);
                    hi[i] = hi[i].max(w[i]);
                }
            }
            edges.push(OrientedEdge {
                edge: e as u32,
                forward,
                pcurve: Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![s0, s1],
                },
            });
        }
        out.push(r::Face {
            surface: r::Surface::Plane {
                origin: o,
                u_axis: u,
                v_axis: v,
            },
            nurbs: None,
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(p, q), uses)| r::Edge {
            curve: r::Curve::Line {
                start: points[p],
                end: points[q],
            },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [p as u32, q as u32],
            tolerance: 1e-7,
            uses,
        })
        .collect();
    let region = || r::Region {
        shells: vec![0],
        void: false,
    };
    let rec = r::Brep {
        version: r::VERSION,
        tolerance: 1e-7,
        regions: vec![region(), region()],
        shells: vec![Shell::Faces {
            faces: (0..faces.len() as u32)
                .map(|face| OrientedFace {
                    face,
                    forward: true,
                })
                .collect(),
            wires: Vec::new(),
        }],
        faces: out,
        edges,
        vertices: points
            .iter()
            .map(|&point| r::Vertex {
                point,
                tolerance: 1e-7,
            })
            .collect(),
    };
    rec.canonical().unwrap().brep
}

/// The octahedron `|x| + |y| + |z| <= a`: its six corners on the axes and its eight faces.
fn octahedron_record(a: f64) -> r::Brep {
    // corners 0..6: +x, -x, +y, -y, +z, -z
    let points: Vec<[f64; 3]> = (0..6)
        .map(|i| {
            let mut p = [0.0; 3];
            p[i / 2] = if i % 2 == 0 { a } else { -a };
            p
        })
        .collect();
    let mut faces = Vec::new();
    for sx in [0, 1] {
        for sy in [0, 1] {
            for sz in [0, 1] {
                let (x, y, z) = (sx, 2 + sy, 4 + sz);
                // counter-clockwise about the outward normal: x, y, z where the signs' product
                // is positive
                faces.push(if (sx + sy + sz) % 2 == 0 {
                    vec![x, y, z]
                } else {
                    vec![x, z, y]
                });
            }
        }
    }
    polyhedron_record(&points, &faces)
}

/// Every edge of the octahedron `|x| + |y| + |z| <= 10` rounded r 2 (brep-bench
/// `fillet/octahedron-all-edges`, MIT/Apache): four planes at each corner, and one ball
/// touches all four (its centre on the axis at 10 − 2√3), so each corner is that ball's
/// quadrilateral between the four rounds' contacts, fanned into two triangles: 8 planes, 12
/// cylinders and 12 sphere patches, all in closed form. Its volume is Steiner's over the
/// octahedron shrunk by r, `|x| + |y| + |z| <= a′`, a′ = 10 − 2√3:
/// V′ + S′r + M′r² + 4πr³/3 with V′ = 4a′³/3, S′ = 4√3 a′², M′ = 12 · √2 a′ · (π − θ)/2,
/// θ = arccos(−1/3) the octahedron's dihedral angle: 1270.7657089174302; its area
/// S′ + 2M′r + 4πr², 619.2950465096912.
#[test]
fn every_edge_of_an_octahedron_rounds_with_a_ball_at_each_four_plane_corner() {
    let rec = octahedron_record(10.0);
    rec.validate_built().unwrap();
    let edges: Vec<u32> = (0..12).collect();
    let r = round(&Kernel::default(), &rec, &edges, &[2.0]).expect("built in closed form");
    r.record.validate_built().unwrap();
    // 8 planes, 12 rounds, 6 corners of 2 triangles; 12 contact lines and 24 end arcs on the
    // rounds plus one great circle across each corner; 4 contacts at each corner
    assert_eq!(
        (
            r.record.faces.len(),
            r.record.edges.len(),
            r.record.vertices.len()
        ),
        (32, 54, 24)
    );
    assert_eq!(r.made.len(), 24);

    // through the blend: a valid body, its volume and area Steiner's
    let (body, order) = crate::Body::from_record(&rec, false).unwrap();
    crate::blend::blend_ordered(
        &body,
        &order,
        crate::blend::Blend::Round,
        &(0..12).collect::<Vec<_>>(),
        &[2.0],
        &[],
        crate::blend::Corners::Filled,
        crate::blend::BlendOptions::default(),
    )
    .unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // Steiner's V′ + S′r + M′r² + 4πr³/3, evaluated
    let exact = 1_270.765_708_917_430_2;
    let volume = body.volume(1e-12).unwrap();
    assert!(
        (volume - exact).abs() <= 1e-12 * exact,
        "volume {volume}, exact {exact}"
    );
    // S′ + 2M′r + 4πr², evaluated
    let exact_area = 619.295_046_509_691_2;
    let area = body.area(1e-12).unwrap();
    assert!(
        (area - exact_area).abs() <= 1e-12 * exact_area,
        "area {area}, exact {exact_area}"
    );
    let (record, _) = body.to_record().unwrap();
    assert_eq!(record.faces.len(), 32);
}

/// Every edge of the pyramid on the pentagon (12, 0), (5, 7), (−10, 6), (−12, −4), (3, −7)
/// with its apex at (0, 0, 10) rounded r 3/2. No ball touches the five side faces at the apex:
/// their offsets by r meet in three balls, each touching three of them, joined by two ridges,
/// the rounds of the faces on the edges (5, 7)–(−10, 6) and (3, −7)–(12, 0), and of the first
/// of them and the face on (−12, −4)–(3, −7), which share no edge. So the apex is three sphere
/// patches and two ridge rounds, with the five side rounds running into the spheres: 6 planes,
/// 12 cylinders and 8 sphere patches (one at each base corner), all in closed form. Its volume
/// and area are Steiner's, V′ + S′r + M′r² + 4πr³/3 and S′ + 2M′r + 4πr², over the pyramid
/// shrunk by r (its eight corners the planes' offsets' meets, M′ the sum over its edges of
/// length × the angle between the faces' normals / 2): 674.6329102073529 and 448.87110345041583.
#[test]
fn a_pentagonal_pyramid_apex_rounds_to_its_tree_of_ridges_exactly() {
    let base = [
        [12.0, 0.0, 0.0],
        [5.0, 7.0, 0.0],
        [-10.0, 6.0, 0.0],
        [-12.0, -4.0, 0.0],
        [3.0, -7.0, 0.0],
    ];
    let mut points = base.to_vec();
    points.push([0.0, 0.0, 10.0]);
    let mut faces = vec![vec![4, 3, 2, 1, 0]];
    for i in 0..5 {
        faces.push(vec![i, (i + 1) % 5, 5]);
    }
    let rec = polyhedron_record(&points, &faces);
    rec.validate_built().unwrap();
    let edges: Vec<u32> = (0..10).collect();
    let r = round(&Kernel::default(), &rec, &edges, &[1.5]).expect("built in closed form");
    r.record.validate_built().unwrap();
    assert_eq!(r.record.faces.len(), 26);
    // 10 rounds, 2 ridges, 8 corners
    assert_eq!(r.made.len(), 20);

    let (body, order) = crate::Body::from_record(&rec, false).unwrap();
    crate::blend::blend_ordered(
        &body,
        &order,
        crate::blend::Blend::Round,
        &(0..10).collect::<Vec<_>>(),
        &[1.5],
        &[],
        crate::blend::Corners::Filled,
        crate::blend::BlendOptions::default(),
    )
    .unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let rel = |a: f64, b: f64| (a - b).abs() / b;
    let volume = body.volume(1e-12).unwrap();
    assert!(rel(volume, 674.632_910_207_352_9) < 1e-9, "volume {volume}");
    let area = body.area(1e-12).unwrap();
    assert!(rel(area, 448.871_103_450_415_8) < 1e-9, "area {area}");
    let (record, _) = body.to_record().unwrap();
    assert_eq!(record.faces.len(), 26);
}
