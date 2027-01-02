//! Healing tolerance-scale defects of imported bodies: synthetic bodies that carry each defect
//! class SMLib's full check reports on an import, built as records.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::panic,
    clippy::single_match_else,
    clippy::disallowed_methods // the tests' closed-form oracles, not ops geometry
)]

use std::collections::HashMap;

use solidcore::math::det;
use solidcore_ops::check::CheckLevel;
use solidcore_ops::Body;
use solidcore_record::brep::{
    Brep as Record, Curve, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace,
    Region, Shell, Surface, Vertex,
};

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt();
    [a[0] / n, a[1] / n, a[2] / n]
}

/// A planar record face's unit normal and a point of its plane.
fn plane_of(face: &Face) -> ([f64; 3], [f64; 3]) {
    let Surface::Plane {
        origin,
        u_axis,
        v_axis,
    } = face.surface
    else {
        panic!("not a plane: {:?}", face.surface)
    };
    (unit(cross(u_axis, v_axis)), origin)
}

/// Tolerances of a synthetic body: the body's, every edge's and every vertex's.
#[derive(Clone, Copy)]
struct Tols {
    body: f64,
    edge: f64,
    vertex: f64,
}

/// A closed polyhedron record from its corner points and its faces, each a cycle of corner
/// indices counter-clockwise seen from outside: planar faces (each on the plane through its
/// first corner, its second and its last), straight edges and straight pcurves.
fn polyhedron(corners: &[[f64; 3]], cycles: &[&[usize]], tols: Tols) -> Record {
    let mut edge_of: HashMap<(usize, usize), u32> = HashMap::new();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<EdgeUseRef>> = Vec::new();
    let mut faces = Vec::new();
    for (fi, cycle) in cycles.iter().enumerate() {
        let o = corners[cycle[0]];
        let x = unit(sub(corners[cycle[1]], o));
        let z = unit(cross(x, sub(corners[cycle[cycle.len() - 1]], o)));
        let y = cross(z, x);
        let uv = |p: [f64; 3]| [dot(sub(p, o), x), dot(sub(p, o), y)];
        let mut edges = Vec::new();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for k in 0..cycle.len() {
            let (a, b) = (cycle[k], cycle[(k + 1) % cycle.len()]);
            let (e, forward) = match edge_of.get(&(b, a)) {
                Some(&e) => (e, false),
                None => {
                    let e = ends.len() as u32;
                    edge_of.insert((a, b), e);
                    ends.push((a, b));
                    uses.push(Vec::new());
                    (e, true)
                }
            };
            uses[e as usize].push(EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: k as u32,
                upper: !forward,
            });
            let (s, t) = ends[e as usize];
            for p in [uv(corners[s]), uv(corners[t])] {
                for i in 0..2 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
            edges.push(OrientedEdge {
                edge: e,
                forward,
                pcurve: Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![uv(corners[s]), uv(corners[t])],
                }
                .into(),
            });
        }
        faces.push(Face {
            nurbs: None,
            surface: Surface::Plane {
                origin: o,
                u_axis: x,
                v_axis: y,
            },
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    // Vertices in first appearance along the edges.
    let mut vertex_of: HashMap<usize, u32> = HashMap::new();
    let mut vertices = Vec::new();
    let mut number = |c: usize, vertices: &mut Vec<Vertex>| {
        *vertex_of.entry(c).or_insert_with(|| {
            vertices.push(Vertex {
                point: corners[c],
                tolerance: tols.vertex,
            });
            vertices.len() as u32 - 1
        })
    };
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(s, t), uses)| {
            let vs = [number(s, &mut vertices), number(t, &mut vertices)];
            Edge {
                nurbs: None,
                curve: Curve::Line {
                    start: corners[s],
                    end: corners[t],
                },
                interval: [0.0, 1.0],
                vertices: vs,
                tolerance: tols.edge,
                uses,
            }
        })
        .collect();
    Record {
        version: solidcore_record::brep::VERSION,
        tolerance: tols.body,
        regions: vec![
            Region {
                shells: vec![0],
                void: false,
            },
            Region {
                shells: vec![0],
                void: false,
            },
        ],
        shells: vec![Shell::Faces {
            faces: (0..cycles.len() as u32)
                .map(|face| OrientedFace {
                    face,
                    forward: true,
                })
                .collect(),
            wires: vec![],
        }],
        faces,
        edges,
        vertices,
    }
}

/// A 10 mm box whose top steps up by `step` along y = 5: the top's back half is `step` higher
/// than its front half, and a riser strip 10 long and `step` high joins them. With `step` under
/// the edge tolerance the riser is a sliver whose two long sides lie within tolerance of each
/// other, and its two end edges (on the side faces) are shorter than their tolerance.
fn hair_step_box(step: f64, tols: Tols) -> Record {
    let h = 10.0 + step;
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0, h],
        [10.0, 5.0, h],
        [10.0, 10.0, h],
        [0.0, 10.0, h],
    ];
    let cycles: [&[usize]; 8] = [
        &[0, 3, 2, 1],        // bottom
        &[4, 5, 6, 7],        // front half of the top
        &[7, 6, 9, 8],        // riser
        &[8, 9, 10, 11],      // back half of the top
        &[0, 1, 5, 4],        // front
        &[2, 3, 11, 10],      // back
        &[1, 2, 10, 9, 6, 5], // right
        &[0, 4, 7, 8, 11, 3], // left
    ];
    polyhedron(&corners, &cycles, tols)
}

/// A 50 mm block with a notch `depth` deep and 10 wide cut across its front face (y = 0) from
/// x = 20 to 30, top to bottom: the notch's floor lies at y = `depth`, joined to the front by
/// two walls `depth` wide.
fn notched_block(depth: f64, tols: Tols) -> Record {
    let outline = [
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, depth],
        [30.0, depth],
        [30.0, 0.0],
        [50.0, 0.0],
        [50.0, 50.0],
        [0.0, 50.0],
    ];
    // the outline at z = 0 (corners 0 to 7) and at z = 50 (8 to 15)
    let corners: Vec<[f64; 3]> = [0.0, 50.0]
        .iter()
        .flat_map(|&z| outline.iter().map(move |&[x, y]| [x, y, z]))
        .collect();
    let walls: Vec<[usize; 4]> = (0..8)
        .map(|i| [i, (i + 1) % 8, (i + 1) % 8 + 8, i + 8])
        .collect();
    let mut cycles: Vec<&[usize]> =
        vec![&[0, 7, 6, 5, 4, 3, 2, 1], &[8, 9, 10, 11, 12, 13, 14, 15]];
    cycles.extend(walls.iter().map(|w| &w[..]));
    polyhedron(&corners, &cycles, tols)
}

/// A U 50 mm wide and 20 high, 50 deep (z = 0 to 50): two prongs 5 wide (x = 0 to 5 and 45
/// to 50) standing on a base `base` thick, so the U's floor lies at y = `base` from x = 5 to 45.
fn thin_based_u(base: f64, tols: Tols) -> Record {
    let outline = [
        [0.0, 0.0],
        [50.0, 0.0],
        [50.0, 20.0],
        [45.0, 20.0],
        [45.0, base],
        [5.0, base],
        [5.0, 20.0],
        [0.0, 20.0],
    ];
    // the outline at z = 0 (corners 0 to 7) and at z = 50 (8 to 15)
    let corners: Vec<[f64; 3]> = [0.0, 50.0]
        .iter()
        .flat_map(|&z| outline.iter().map(move |&[x, y]| [x, y, z]))
        .collect();
    let walls: Vec<[usize; 4]> = (0..8)
        .map(|i| [i, (i + 1) % 8, (i + 1) % 8 + 8, i + 8])
        .collect();
    let mut cycles: Vec<&[usize]> =
        vec![&[0, 7, 6, 5, 4, 3, 2, 1], &[8, 9, 10, 11, 12, 13, 14, 15]];
    cycles.extend(walls.iter().map(|w| &w[..]));
    polyhedron(&corners, &cycles, tols)
}

/// [`hair_step_box`] whose step ends at the right face in a 45° triangular cap: the corner where
/// the riser, the back half of the top and the right face would meet is cut by a triangle whose
/// three sides, `step / 2` long or less, are all shorter than their tolerance, and whose area is
/// far under the face tolerance squared.
fn hair_step_box_with_cap(step: f64, tols: Tols) -> Record {
    let h = 10.0 + step;
    let d = step / 2.0;
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0, h],
        [10.0 - d, 5.0, h], // 9: the cap's corner on the riser's top side
        [10.0, 10.0, h],
        [0.0, 10.0, h],
        [10.0, 5.0 + d, h], // 12: the cap's corner on the right face's top side
        [10.0, 5.0, h - d], // 13: the cap's corner on the riser's right side
    ];
    let cycles: [&[usize]; 9] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[7, 6, 13, 9, 8],
        &[8, 9, 12, 10, 11],
        &[0, 1, 5, 4],
        &[2, 3, 11, 10],
        &[1, 2, 10, 12, 13, 6, 5],
        &[0, 4, 7, 8, 11, 3],
        &[9, 13, 12], // the cap
    ];
    polyhedron(&corners, &cycles, tols)
}

/// A 10 mm box whose bottom front edge, (0, 0, 0) to (10, 0, 0), is a cubic B-spline of three
/// Bezier pieces (interior knots of multiplicity 3) along the straight edge, the middle piece's
/// four control points one point: a span of zero length. Its pcurves on both faces are the same
/// spline in the faces' parameters.
fn box_with_a_collapsed_spline_span(tols: Tols) -> Record {
    box_with_a_short_spline_span(tols, 1e-9)
}

/// [`box_with_a_collapsed_spline_span`] whose middle piece's control points are `dt` apart in
/// the line's parameter (the edge is 10 mm long, so `10 dt` mm apart).
fn box_with_a_short_spline_span(tols: Tols, dt: f64) -> Record {
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let cycles: [&[usize]; 6] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[0, 1, 5, 4],
        &[1, 2, 6, 5],
        &[2, 3, 7, 6],
        &[3, 0, 4, 7],
    ];
    let mut rec = polyhedron(&corners, &cycles, tols);
    let (p, q) = (corners[0], corners[1]);
    let e = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Line { start, end } if (start, end) == (p, q) || (start, end) == (q, p)))
        .unwrap();
    let Curve::Line { start: a, end: b } = rec.edges[e].curve.clone() else {
        unreachable!()
    };
    let at = |t: f64| {
        [
            a[0] + t * (b[0] - a[0]),
            a[1] + t * (b[1] - a[1]),
            a[2] + t * (b[2] - a[2]),
        ]
    };
    let (m0, m1, m2, m3) = (
        at(0.5),
        at(0.5 + dt),
        at(0.5 + 2.0 * dt),
        at(0.5 + 3.0 * dt),
    );
    let points = vec![
        a,
        at(1.0 / 6.0),
        at(2.0 / 6.0),
        m0,
        m1,
        m2,
        m3,
        at(4.0 / 6.0),
        at(5.0 / 6.0),
        b,
    ];
    let knots = vec![
        0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0,
    ];
    rec.edges[e].curve = Curve::Spline {
        knots: knots.clone(),
        points: points.clone(),
    };
    rec.edges[e].interval = [0.0, 3.0];
    for u in rec.edges[e].uses.clone() {
        let face = &mut rec.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv: Vec<[f64; 2]> = points
            .iter()
            .map(|&p| [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)])
            .collect();
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = Curve2::Spline {
            knots: knots.clone(),
            points: uv,
        }
        .into();
    }
    rec
}

/// `rec` with the vertex at `corner` moved by `by`, its edges' curves left where they were: a
/// vertex/edge gap of `|by|`, which the tolerances must cover (as a file's stated accuracy does).
fn with_vertex_gap(mut rec: Record, corner: [f64; 3], by: [f64; 3]) -> Record {
    let v = rec.vertices.iter_mut().find(|v| v.point == corner).unwrap();
    v.point = [corner[0] + by[0], corner[1] + by[1], corner[2] + by[2]];
    rec
}

/// A 10 mm cube whose top face's UV trim of the edge from (0, 0, 10) to (10, 0, 10) ends
/// `short` mm before the edge's end (u = 10 - `short` on the top's plane, whose parameters are
/// millimetres along x and y): the edge's line, its vertices and every other trim are exact, so
/// at the corner (10, 0, 10) the loop's trims leave a gap of exactly `short` in 3D, and nothing
/// else in the body is off. This is what a kernel-fitted trim looks like where its fit stops
/// short of the edge's end inside the edge's tolerance.
fn cube_with_a_short_trim(short: f64, tols: Tols) -> Record {
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let cycles: [&[usize]; 6] = [
        &[0, 3, 2, 1], // bottom
        &[4, 5, 6, 7], // top
        &[0, 1, 5, 4], // front
        &[2, 3, 7, 6], // back
        &[1, 2, 6, 5], // right
        &[0, 4, 7, 3], // left
    ];
    let mut rec = polyhedron(&corners, &cycles, tols);
    let Loop::Edges { edges } = &mut rec.faces[1].loops[0] else {
        panic!("an edge loop");
    };
    assert!(
        edges[0].forward,
        "the top's first use runs from (0, 0, 10) to (10, 0, 10)"
    );
    let Curve2::Spline { points, .. } = &mut *edges[0].pcurve else {
        panic!("a straight spline pcurve");
    };
    assert_eq!(points[1], [10.0, 0.0]);
    points[1][0] -= short;
    rec
}

const TOLS: Tols = Tols {
    body: 1e-5,
    edge: 1e-3,
    vertex: 1e-3,
};

/// The failed tests of `body`'s full check, by number, sorted.
fn failed(body: &Body) -> Vec<u32> {
    let mut t = body.check(CheckLevel::All).unwrap().failed_tests();
    t.sort_unstable();
    t
}

/// Every vertex of `after` lies within `moved` of a vertex of `before` (a squeeze moves the
/// vertex it keeps to the midpoint of the two) whose tolerance is at least its own (the larger
/// of the two such vertices), and every edge of `after` runs between vertices within `moved`
/// of the ends of an edge of `before` whose tolerance is at least its own (the larger of such
/// edges): the heal grew no tolerance.
fn no_tolerance_grew(before: &Record, after: &Record, moved: f64) {
    let dist = |a: [f64; 3], b: [f64; 3]| {
        (det::powi(a[0] - b[0], 2) + det::powi(a[1] - b[1], 2) + det::powi(a[2] - b[2], 2)).sqrt()
    };
    for v in &after.vertices {
        let near: Vec<f64> = before
            .vertices
            .iter()
            .filter(|w| dist(w.point, v.point) <= moved)
            .map(|w| w.tolerance)
            .collect();
        assert!(
            !near.is_empty(),
            "a vertex at {:?} far from every vertex before",
            v.point
        );
        let most = near.iter().copied().fold(0.0, f64::max);
        assert!(
            v.tolerance <= most,
            "vertex at {:?}: {} > {most}",
            v.point,
            v.tolerance
        );
    }
    // each edge against the edges before between vertices within `moved` of its own (a
    // re-ended edge moved one end; a collapse keeps one of two edges between the same two)
    let ends = |r: &Record, e: &Edge| e.vertices.map(|i| r.vertices[i as usize].point);
    for e in &after.edges {
        let [p, q] = ends(after, e);
        let most = before
            .edges
            .iter()
            .filter(|w| {
                let [a, b] = ends(before, w);
                (dist(a, p) <= moved && dist(b, q) <= moved)
                    || (dist(a, q) <= moved && dist(b, p) <= moved)
            })
            .map(|w| w.tolerance)
            .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t))));
        let Some(most) = most else {
            panic!("an edge from {p:?} to {q:?} far from every edge before");
        };
        assert!(
            e.tolerance <= most,
            "edge from {p:?} to {q:?}: tolerance {} > {most}",
            e.tolerance
        );
    }
    assert!(after.tolerance <= before.tolerance);
}

/// Heals `rec` and checks the result: kept, valid, the counts, no tolerance grown, and the
/// volume moved by no more than the surface area times the largest certified bound (no point
/// of the boundary moved farther than that bound).
fn heals(rec: &Record, counts: [usize; 3]) -> solidcore_ops::heal::HealReport {
    let (body, order) = Body::from_record(rec, true).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    let healed = healed.unwrap();
    // every healed face is one face of the body, each once
    let mut sources = healed.face_source.clone();
    assert_eq!(sources.len(), counts[0]);
    sources.sort_unstable();
    sources.dedup();
    assert_eq!(sources.len(), counts[0]);
    assert!(sources.iter().all(|&f| f < rec.faces.len()));
    assert_eq!(healed.record.faces.len(), counts[0]);
    // and each healed face lies on its own source face's plane (the heal moves no surface)
    for (i, &src) in healed.face_source.iter().enumerate() {
        let (n0, o0) = plane_of(&rec.faces[src]);
        let (n1, o1) = plane_of(&healed.record.faces[i]);
        assert!(
            dot(n0, n1).abs() >= 1.0 - 1e-12,
            "face {i} from {src}: {n0:?} {n1:?}"
        );
        assert!(
            dot(sub(o1, o0), n0).abs() <= 1e-9,
            "face {i} from {src}: off its plane"
        );
    }
    let healed = healed.body;
    assert!(healed.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(report.after.as_ref().map(|a| a.failures), Some(0));
    assert_eq!(healed.counts().unwrap(), counts);
    let (before, _) = body.to_record().unwrap();
    let (after, _) = healed.to_record().unwrap();
    let tol = before
        .edges
        .iter()
        .map(|e| e.tolerance)
        .fold(f64::INFINITY, f64::min);
    no_tolerance_grew(&before, &after, tol);
    assert!(
        report.largest_bound > 0.0 && report.largest_bound <= tol,
        "{report:?}"
    );
    let area = 600.0 + 1.0;
    let (v0, v1) = (body.volume(1e-12).unwrap(), healed.volume(1e-12).unwrap());
    assert!((v1 - v0).abs() <= area * report.largest_bound, "{v0} {v1}");
    report
}

/// The hair step: its riser's two end edges are shorter than their tolerance (#7, and #11 for
/// each of their two uses) and its two long sides lie within tolerance of each other (#34).
/// Both end edges are squeezed into their midpoints, the eight edges that met their vertices
/// re-ended there, and the riser, now two coincident edges, collapsed: the two tops meet at one edge and the check passes.
#[test]
fn a_hair_step_heals_to_one_edge_between_its_two_tops() {
    let rec = hair_step_box(3e-4, TOLS);
    let (body, _) = Body::from_record(&rec, true).unwrap();
    assert_eq!(failed(&body), [7, 7, 11, 11, 11, 11, 34]);
    let report = heals(&rec, [7, 15, 10]);
    assert_eq!(
        (
            report.squeezed_edges,
            report.re_ended_edges,
            report.collapsed_faces
        ),
        (2, 8, 1)
    );
    assert!(report.refused.is_empty(), "{report:?}");

    // vertex tolerances below the step: no point lies within half a vertex's tolerance of both
    // tops, so a squeeze would have to grow one; it is refused, with why. The step is real by its
    // own vertices, so its loose edges come down to what they are proved to be, and it stays
    let low = hair_step_box(
        3e-4,
        Tols {
            body: 1e-5,
            edge: 1e-3,
            vertex: 1e-5,
        },
    );
    let (body, order) = Body::from_record(&low, true).unwrap();
    assert_eq!(failed(&body), [7, 7, 11, 11, 11, 11, 34]);
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(
        report
            .refused
            .iter()
            .any(|r| r.contains("off a face around it")),
        "{report:?}"
    );
    assert_eq!(
        (
            report.squeezed_edges,
            report.re_ended_edges,
            report.collapsed_faces
        ),
        (0, 0, 0)
    );
    let healed = healed.unwrap().body;
    assert!(healed.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(healed.counts().unwrap(), body.counts().unwrap());
    let (v0, v1) = (body.volume(1e-12).unwrap(), healed.volume(1e-12).unwrap());
    assert!((v1 - v0).abs() <= 1e-9, "{v0} {v1}");
    let (before, _) = body.to_record().unwrap();
    let (after, _) = healed.to_record().unwrap();
    no_tolerance_grew(&before, &after, 0.0);
}

/// The hair step on a body whose stated tolerance covers a real gap elsewhere (a corner a
/// fraction of the tolerance off its edges): the heal shrinks no tolerance to pass the check,
/// as SMLib's healer does, and grows none.
#[test]
fn a_hair_step_heals_where_the_tolerance_covers_a_real_gap() {
    let gap = 2e-4;
    let rec = with_vertex_gap(hair_step_box(3e-4, TOLS), [10.0, 0.0, 0.0], [0.0, 0.0, gap]);
    let (body, order) = Body::from_record(&rec, true).unwrap();
    assert_eq!(failed(&body), [7, 7, 11, 11, 11, 11, 34]);
    heals(&rec, [7, 15, 10]);
    // `no_tolerance_grew` is one-sided; the heal shrinks none either: the gapped corner, which
    // no squeeze moves, keeps the stated tolerance
    let (healed, _) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    let (after, _) = healed.unwrap().body.to_record().unwrap();
    let corner = after.vertices.iter().find(|v| v.point == [10.0, 0.0, gap]);
    assert_eq!(corner.map(|v| v.tolerance), Some(TOLS.vertex));

    // SMLib's own healer on the same record passes the check by shrinking: every tolerance is
    // reset under the stated one, and the gapped corner keeps the gap gain times twice its gap
    // as its zone (#17739), half the record tolerance; the check holds a gap to half the zone
    let (smlib_healed, _) = Body::from_record(&rec, false).unwrap();
    let healed = smlib_healed.check(CheckLevel::All).unwrap();
    assert!(healed.is_valid(), "{healed}");
    let (after, _) = smlib_healed.to_record().unwrap();
    for v in &after.vertices {
        assert!(v.tolerance < TOLS.vertex, "{v:?}");
        if v.point == [10.0, 0.0, gap] {
            assert!(v.tolerance / 2.0 >= 2.0 * gap, "{v:?}");
        }
    }
    assert!(
        after.vertices.iter().any(|v| v.point == [10.0, 0.0, gap]),
        "the gapped corner is kept"
    );
    assert!(after.edges.iter().all(|e| e.tolerance < TOLS.edge));
}

/// A 10 mm box whose top has `steps` hair steps ([`hair_step_box`]), up and down in turn, and
/// whose bottom is a zigzag of `teeth` ridges: the body grows with `teeth` while the faces
/// around each step, the tops and risers beside it and the two sides, stay the same.
fn hair_steps_on_ridges(step: f64, steps: usize, teeth: usize, tols: Tols) -> Record {
    // the top's outline from front to back
    let mut top = vec![[0.0, 10.0]];
    for i in 0..steps {
        let y = 10.0 * (i + 1) as f64 / (steps + 1) as f64;
        let (from, to) = if i % 2 == 0 { (0.0, step) } else { (step, 0.0) };
        top.extend([[y, 10.0 + from], [y, 10.0 + to]]);
    }
    let end = if steps.is_multiple_of(2) { 0.0 } else { step };
    top.push([10.0, 10.0 + end]);
    let mut corners: Vec<[f64; 3]> = [0.0, 10.0]
        .iter()
        .flat_map(|&x| top.iter().map(move |&[y, z]| [x, y, z]))
        .collect();
    // the folds of the bottom, along the front and then the back
    let (n, folds) = (top.len(), 2 * teeth + 1);
    let (front, back) = (corners.len(), corners.len() + folds);
    for y in [0.0, 10.0] {
        for i in 0..folds {
            let x = 10.0 * i as f64 / (folds - 1) as f64;
            corners.push([x, y, if i % 2 == 0 { 0.0 } else { 1.0 }]);
        }
    }
    let mut cycles: Vec<Vec<usize>> = (0..n - 1)
        .map(|j| vec![j, n + j, n + j + 1, j + 1])
        .collect();
    // (each starts between two square sides, so its plane is read from a square corner)
    let right = [back - 1, back + folds - 1].into_iter();
    cycles.push(right.chain((n..2 * n).rev()).collect());
    cycles.push([front].into_iter().chain(0..n).chain([back]).collect());
    cycles.push([0].into_iter().chain(front..back).chain([n]).collect());
    let behind = [2 * n - 1].into_iter().chain((back..back + folds).rev());
    cycles.push(behind.chain([n - 1]).collect());
    cycles.extend((0..folds - 1).map(|i| vec![front + i, back + i, back + i + 1, front + i + 1]));
    let cycles: Vec<&[usize]> = cycles.iter().map(Vec::as_slice).collect();
    polyhedron(&corners, &cycles, tols)
}

/// The heal of three hair steps copies, to be able to put a refused edit back, the records its
/// nine edits write and not the body for each of them (#36256). A body with 112 faces more
/// adds only the two uses of each of these faces, copied once for the whole heal: the first
/// face a shell loses gives every face use of the shell its links
/// (`topology::shell::faceuse_sibling_links`). The steps heal the same way on both bodies:
/// their six end edges squeezed, the three risers collapsed.
#[test]
fn the_records_a_heal_copies_to_undo_its_edits_do_not_grow_with_edits_times_body() {
    use solidcore::heal::tolerance_defects::heal_short_edges_and_slivers;
    use solidcore::topology::brep::p3::edit_brep;
    let heal = |teeth: usize| {
        let rec = hair_steps_on_ridges(3e-4, 3, teeth, TOLS);
        let mut k = solidcore::Kernel::default();
        let (mut b, _) = solidcore_convert::brep::to_kernel(&mut k, &rec, true).unwrap();
        let faces = b.faces().len();
        k.work_counters.reset();
        let healed = edit_brep(&mut k, &mut b, |k, b, scope| {
            heal_short_edges_and_slivers(k, b, scope.env)
        })
        .unwrap();
        assert_eq!((healed.squeezed.len(), healed.collapsed.len()), (6, 3));
        assert_eq!(b.faces().len(), faces - 3);
        (faces as u64, k.work_counters.heal_undo_records())
    };
    let (small, copied) = heal(8);
    let (large, copied_large) = heal(64);
    assert_eq!((small, large), (27, 139));
    assert!(copied > 0);
    assert_eq!(copied_large - copied, 2 * (large - small));
    // and the whole heal: three faces fewer, the check passes
    heals(&hair_steps_on_ridges(3e-4, 3, 8, TOLS), [24, 66, 44]);
}

/// Given the most changes its caller takes (#43399), a heal within them answers as without. One that
/// passes them stops there: it squeezes the six end edges and collapses no riser where five edges
/// may go, and in every case gives nothing and checks nothing. So does one that cuts a piece out of
/// an edge.
#[test]
fn a_heal_stops_once_it_changes_more_than_its_caller_takes() {
    use solidcore_ops::heal::{heal_tolerance_defects, heal_tolerance_defects_within, Most};
    let (body, order) = Body::from_record(&hair_steps_on_ridges(3e-4, 3, 8, TOLS), true).unwrap();
    let within = |squeezed, collapsed| {
        let most = Most {
            squeezed,
            collapsed,
        };
        heal_tolerance_defects_within(&body, &order, most).unwrap()
    };
    let (whole, report) = heal_tolerance_defects(&body, &order).unwrap();
    let (kept, same) = within(6, 3);
    assert_eq!(same, report);
    assert_eq!(
        kept.map(|h| (h.record, h.face_source)),
        whole.map(|h| (h.record, h.face_source))
    );
    for (squeezed, collapsed, done) in [(5, 3, 0), (6, 2, 3)] {
        let (healed, report) = within(squeezed, collapsed);
        assert!(healed.is_none() && !report.kept, "{report:?}");
        assert_eq!((report.squeezed_edges, report.collapsed_faces), (6, done));
        assert_eq!((&report.before, &report.after), (&None, &None));
        assert_eq!(
            report.why_not.as_deref(),
            Some("the heal makes more changes than its caller takes")
        );
    }
    let cut = box_with_a_collapsed_spline_span(TOLS);
    let (body, order) = Body::from_record(&cut, true).unwrap();
    let most = Most {
        squeezed: 9,
        collapsed: 9,
    };
    let (healed, report) = heal_tolerance_defects_within(&body, &order, most).unwrap();
    assert!(healed.is_none() && !report.kept, "{report:?}");
    assert_eq!((report.cut_pieces, &report.before), (1, &None));
}

/// The hair step ending in a 45° cap at the right face: four short edges squeezed (the cap's
/// sides and the riser's ends), and two slivers collapsed (the cap, then the riser).
#[test]
fn a_hair_step_with_a_triangular_cap_heals() {
    let rec = hair_step_box_with_cap(3e-4, TOLS);
    let (body, _) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(
        before.contains(&7) && before.contains(&11) && before.contains(&34),
        "{before:?}"
    );
    let report = heals(&rec, [7, 15, 10]);
    assert_eq!((report.squeezed_edges, report.collapsed_faces), (4, 2));
    let gap = with_vertex_gap(
        hair_step_box_with_cap(3e-4, TOLS),
        [10.0, 0.0, 0.0],
        [0.0, 0.0, 2e-4],
    );
    heals(&gap, [7, 15, 10]);
}

/// A box edge whose cubic spline has a piece of no length between two C0 joints (#15 on the
/// curve and on both trims): the piece is cut out, the trims made again, and the check passes.
#[test]
fn a_spline_edge_with_a_piece_of_no_length_heals() {
    let rec = box_with_a_collapsed_spline_span(TOLS);
    let (body, _) = Body::from_record(&rec, true).unwrap();
    assert_eq!(failed(&body), [15, 15, 15]);
    let report = heals(&rec, [6, 12, 8]);
    assert_eq!(report.cut_pieces, 1);
    assert_eq!((report.squeezed_edges, report.collapsed_faces), (0, 0));
}

/// The real-defect side of the cut's certificate: a middle piece the check calls one point
/// (its control points 3e-7 mm apart, under the check's 1e-6) on an edge whose tolerance is
/// 1e-8 is not cut, since cutting would move the curve farther than that tolerance; the
/// refusal names the bound and the edge keeps its curve.
#[test]
fn a_piece_longer_than_its_edge_tolerance_is_not_cut() {
    use solidcore::heal::tolerance_defects::{cut_degenerate_pieces, Healed, Refusal};
    use solidcore::topology::brep::p3::edit_brep;
    let tols = Tols {
        body: 1e-9,
        edge: 1e-8,
        vertex: 1e-8,
    };
    let rec = box_with_a_short_spline_span(tols, 1e-8);
    let mut k = solidcore::Kernel::default();
    let (mut b, order) = solidcore_convert::brep::to_kernel(&mut k, &rec, true).unwrap();
    let spline = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Spline { .. }))
        .unwrap();
    let e = order.edges[spline];
    let knots = |b: &solidcore::topology::Brep| match solidcore::topology::edge::curve(b, e)
        .unwrap()
        .unwrap()
        .kind()
    {
        solidcore::curve::curve::CurveKind::BSpline(s) => s.knots(None).unwrap(),
        _ => panic!("the edge's curve is not a spline"),
    };
    let before = knots(&b);
    let (healed, any) = edit_brep(&mut k, &mut b, |k, b, scope| {
        let mut healed = Healed::default();
        let any = cut_degenerate_pieces(k, b, scope.env, &mut healed)?;
        Ok((healed, any))
    })
    .unwrap();
    assert!(!any && healed.cut_pieces.is_empty(), "{healed:?}");
    let [(edge, Refusal::PieceTooLong(bound))] = healed.refused_edges[..] else {
        panic!("one PieceTooLong refusal: {healed:?}")
    };
    assert_eq!(edge, e);
    // the piece's control points span 3e-7 mm: the bound is at least that, past 1e-8
    assert!((3e-7 * (1.0 - 1e-6)..=1e-6).contains(&bound), "{bound}");
    assert_eq!(knots(&b), before);
}

/// A body the check passes is given back as it is: it has nothing the heal takes, so it is not
/// checked either.
#[test]
fn a_body_that_passes_is_not_healed() {
    let (body, order) = Body::from_record(&hair_step_box(3e-3, TOLS), true).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(healed.is_none() && !report.kept);
    assert_eq!(
        report.why_not.as_deref(),
        Some("nothing the heal takes could be proved")
    );
    assert_eq!((report.before, report.after), (None, None));
}

/// A block notched twice the zone tolerance deep (2e-5 at the default 1e-5) through SMLib's own
/// healer: on the bottom and the top face, the edges where the notch's two walls meet them,
/// `depth` long, leave the faces' domain side y = 0 square to it. Their far ends stand `depth`
/// off that side, past the tolerance within which two places coincide (the larger of the
/// contact tolerance and the faces' zone tolerance, 1e-5; `geom::tol::coincidence_tol_3d`),
/// so each edge leaves the side. The check read the side to upstream's intersection
/// tolerance, 2e-5 inclusive, at which the whole edge lies on it, running square to the
/// side's direction rather than along it, and refused the body (Loop test 2, "Bad Loop
/// Orient"). It is a valid solid of the block less the notch, 50³ − 10 · 50 · `depth` (to
/// 1e-6 of the notch's volume; measured within 1e-9 of it), as a notch past the band was
/// (2.1e-5, 5e-5).
#[test]
fn a_block_notched_twice_the_tolerance_deep_is_valid() {
    for tol in [1e-5, 1e-7] {
        let tols = Tols {
            body: 1e-5,
            edge: tol,
            vertex: tol,
        };
        for depth in [2e-5, 2.1e-5, 5e-5] {
            let case = format!("tolerance {tol:e}, depth {depth:e}");
            let (body, _) = Body::from_record(&notched_block(depth, tols), false)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert_eq!(failed(&body), [0_u32; 0], "{case}");
            // the block's six faces and the notch's three, with the front face in two
            assert_eq!(body.counts().unwrap(), [10, 24, 16], "{case}");
            let notch = det::powi(50.0_f64, 3) - body.volume(1e-9).unwrap();
            let want = 10.0 * 50.0 * depth;
            assert!(
                (notch - want).abs() <= 1e-6 * want,
                "{case}: {notch} vs {want}"
            );
        }
    }
}

/// A UV trim that ends short of its edge's end inside the tolerance the file gave the edge keeps
/// a tolerance that covers it through the read's heal. The loop test (`SmTrimmingTools` test 0)
/// measures a corner on the face's images of the two trims that meet there, and holds the gap to
/// the two edges' zone tolerances summed (validity-and-tolerances.md §9, invariant 6). On the cube
/// of [`cube_with_a_short_trim`] that gap is 4e-4: the read's edges (1e-3 in the record, zones of
/// 5e-4) hold it, so the body read as built is valid. The heal re-measures every edge from its
/// gaps (`Fix_TolSizes`, §7.2); it measured a loop's gap on the edges' 3D curves alone, which meet
/// exactly here, and shrank both edges to the body's zone of 1e-5, so the check refused the healed
/// body at that corner (4e-4 against 2e-5). The loop gap is now measured as the check measures
/// it, and each of the two edges takes §5.2's `1.1 · g_ee / 2`, whose sum covers the gap with the
/// gap gain's margin; every other edge still shrinks.
#[test]
fn a_trim_ending_short_of_its_edge_inside_its_tolerance_keeps_a_cover_through_the_heal() {
    let short = 4e-4;
    let rec = cube_with_a_short_trim(short, TOLS);
    let (as_built, _) = Body::from_record(&rec, true).unwrap();
    let report = as_built.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let (healed, _) = Body::from_record(&rec, false).unwrap();
    let report = healed.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let (after, _) = healed.to_record().unwrap();
    let corner = [10.0, 0.0, 10.0];
    // §5.2's 1.1 · g_ee / 2 as each edge's zone tolerance, which a record states twice
    // (`solidcore_record::brep`: the record's tolerance is the zone's double)
    // the gap as stored: the trim ends at the double nearest 10 - `short`, and 10 less that is
    // exact (Sterbenz)
    let gap = 10.0 - (10.0 - short);
    let cover = 2.0 * (1.1 * gap / 2.0);
    let ends = |e: &Edge| e.vertices.map(|v| after.vertices[v as usize].point);
    // what the heal gives an edge with no gap: the bottom's edge along y at x = 0
    let gapless = after
        .edges
        .iter()
        .find(|e| {
            ends(e) == [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]]
                || ends(e) == [[0.0, 10.0, 0.0], [0.0, 0.0, 0.0]]
        })
        .unwrap()
        .tolerance;
    assert!(gapless < TOLS.edge && gapless < cover, "{gapless}");
    let mut covering = 0;
    for e in &after.edges {
        let ends = ends(e);
        let at_corner = ends.contains(&corner);
        let on_top = ends.iter().all(|p| p[2] == 10.0);
        if at_corner && on_top {
            // the two edges whose trims meet at the corner on the top, to the part-scale rounding
            // floor (no gate below about 1e-10 at tens of millimetres:
            // definitions-and-certificates.md §5); without the trims' gap the heal leaves them at
            // the gapless edges' tolerance, 4.2e-4 under the cover
            assert!(
                (e.tolerance - cover).abs() <= 1e-10,
                "{ends:?}: {} against {cover}",
                e.tolerance
            );
            covering += 1;
        } else if !at_corner {
            // every other edge shrinks as a gapless one: the same floor of the same formula, so
            // the same value, not a measured one
            assert_eq!(e.tolerance, gapless, "{ends:?}");
        }
    }
    assert_eq!(covering, 2);
}

/// #17689: a U held to 1e-7 (a STEP file's uncertainty) whose base is 1.17e-6 thick, far past
/// its tolerance, is valid. On the U's two end faces the floor edge lies 1.17e-6 inside the
/// side of the face's domain that the base's outer edge runs along, and runs along it the
/// other way. The side test read it within the contact tolerance (1e-5), so on that side and
/// running the wrong way, and the check refused the body (Loop test 2, once on each end face),
/// while the surface's own tolerance holds the two places apart. The thickest base here is the
/// contact tolerance itself; the thinnest is the reporter's. The body is taken as SolidCraft
/// takes an imported one, trusted, so the check sees it as built. With its edges held to the
/// contact tolerance, the floor edge lies on the side within its own tolerance, and the body
/// is refused as before.
#[test]
fn a_u_whose_base_is_well_past_a_tight_tolerance_thick_is_valid() {
    let tols = Tols {
        body: 1e-7,
        edge: 1e-7,
        vertex: 1e-7,
    };
    for base in [1.17e-6, 2e-6, 1e-5] {
        let case = format!("base {base:e}");
        let (body, _) = Body::from_record(&thin_based_u(base, tols), true)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        assert_eq!(failed(&body), [0_u32; 0], "{case}");
        // the U's two end faces and its eight sides
        assert_eq!(body.counts().unwrap(), [10, 24, 16], "{case}");
        let want = 50.0 * 20.0 * 50.0 - 40.0 * (20.0 - base) * 50.0;
        let volume = body.volume(1e-9).unwrap();
        assert!(
            (volume - want).abs() <= 1e-9 * want,
            "{case}: {volume} vs {want}"
        );
    }
    // edges held to 1e-5 may lie on the side: the floor edge, within its own tolerance of it
    // and running the wrong way, still fails Loop test 2 on each end face, and within that
    // tolerance it coincides with the base's outer edge (Face test 34, which the side band
    // does not reach)
    let loose_edges = Tols {
        body: 1e-7,
        edge: 1e-5,
        vertex: 1e-5,
    };
    for base in [1.17e-6, 2e-6] {
        let case = format!("edges at 1e-5, base {base:e}");
        let (body, _) = Body::from_record(&thin_based_u(base, loose_edges), true)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        assert_eq!(failed(&body), [2, 2, 34, 34], "{case}");
    }
}

/// A body the check fails for a defect the heal cannot prove away (a spline piece the check
/// calls one point, on an edge whose tolerance is far smaller than the piece) is given back as
/// it is without its full check: with no edit proved there is nothing to compare, and the full
/// check is the costliest step of the heal. The refusal says why the piece stays.
#[test]
fn a_body_with_nothing_the_heal_takes_is_given_back_unchecked() {
    let tols = Tols {
        body: 1e-9,
        edge: 1e-8,
        vertex: 1e-8,
    };
    let rec = box_with_a_short_spline_span(tols, 1e-8);
    let (body, order) = Body::from_record(&rec, true).unwrap();
    assert!(failed(&body).contains(&15), "{:?}", failed(&body));
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(healed.is_none() && !report.kept);
    assert_eq!(
        report.why_not.as_deref(),
        Some("nothing the heal takes could be proved")
    );
    assert_eq!((report.before, report.after), (None, None));
    assert_eq!(
        report.cut_pieces + report.squeezed_edges + report.collapsed_faces,
        0
    );
    assert!(
        report
            .refused
            .iter()
            .any(|r| r.starts_with("short edge left:")),
        "{:?}",
        report.refused
    );
}

/// The real-defect side of the squeeze's certificate: the riser's end edge, a hair shorter than
/// its tolerance, is squeezed into its midpoint; a hair longer, the edges re-ended there would
/// lie more than half their tolerance off the face they leave (SMLib holds a tolerance to twice
/// the gap), so it is refused with that bound, and nothing changes.
#[test]
fn an_edge_a_hair_longer_than_its_tolerance_is_not_squeezed() {
    use solidcore::heal::tolerance_defects::{collapse_short_edge, Refusal};
    use solidcore::topology::brep::p3::edit_brep;
    let riser_end = |rec: &Record, step: f64| {
        let (a, b) = ([0.0, 5.0, 10.0], [0.0, 5.0, 10.0 + step]);
        rec.edges
            .iter()
            .position(|e| matches!(e.curve, Curve::Line { start, end } if (start, end) == (a, b) || (start, end) == (b, a)))
            .unwrap()
    };
    let mut k = solidcore::Kernel::default();
    let probe = hair_step_box(3e-4, TOLS);
    let (b, order) = solidcore_convert::brep::to_kernel(&mut k, &probe, true).unwrap();
    let tol =
        solidcore::topology::edge::tolerance(&b, order.edges[riser_end(&probe, 3e-4)]).unwrap();
    for (scale, squeezed) in [(0.999, true), (1.001, false)] {
        let step = scale * tol;
        let rec = hair_step_box(step, TOLS);
        let (mut b, order) = solidcore_convert::brep::to_kernel(&mut k, &rec, true).unwrap();
        let e = order.edges[riser_end(&rec, step)];
        let (edges, vertices) = (b.edge_list().len(), b.vertex_list().len());
        let r = edit_brep(&mut k, &mut b, |k, b, scope| {
            collapse_short_edge(k, b, scope.env, e, None)
        })
        .unwrap();
        match r {
            Ok(s) => {
                assert!(squeezed, "{scale}");
                // the edge lies within half its length of its midpoint
                assert!(
                    s.bound <= tol && s.bound >= 0.5 * step * (1.0 - 1e-9),
                    "{} {step}",
                    s.bound
                );
                assert!(s.re_ended.iter().all(|(_, g)| *g <= 0.5 * tol), "{s:?}");
                assert_eq!(
                    (b.edge_list().len(), b.vertex_list().len()),
                    (edges - 1, vertices - 1)
                );
            }
            Err(Refusal::NeighbourOffFace(_, _, Some(g))) => {
                assert!(!squeezed, "{scale}");
                assert!(g > 0.5 * tol, "{g} {tol}");
                assert_eq!(
                    (b.edge_list().len(), b.vertex_list().len()),
                    (edges, vertices)
                );
            }
            Err(other) => panic!("{scale}: {other:?}"),
        }
    }
}

/// [`box_with_a_short_spline_span`] whose bottom front edge has five Bezier pieces, the second
/// and the fourth each with control points `dt` apart in the line's parameter (`10 dt` mm): two
/// pieces the check calls one point, on the one edge. The curve is the line at its own
/// parameter.
fn box_with_two_short_spline_spans(tols: Tols, dt: f64) -> Record {
    let mut rec = box_with_a_short_spline_span(tols, dt);
    let e = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Spline { .. }))
        .unwrap();
    let Curve::Spline { points: old, .. } = rec.edges[e].curve.clone() else {
        unreachable!()
    };
    let (a, b) = (old[0], old[old.len() - 1]);
    let at = |t: f64| {
        [
            a[0] + t * (b[0] - a[0]),
            a[1] + t * (b[1] - a[1]),
            a[2] + t * (b[2] - a[2]),
        ]
    };
    let short = |t: f64| [at(t + dt), at(t + 2.0 * dt), at(t + 3.0 * dt)];
    let mut points = vec![a, at(0.1), at(0.2), at(0.3)];
    points.extend(short(0.3));
    let t = 0.3 + 3.0 * dt;
    points.extend([
        at(t + (0.6 - t) / 3.0),
        at(t + 2.0 * (0.6 - t) / 3.0),
        at(0.6),
    ]);
    points.extend(short(0.6));
    let t = 0.6 + 3.0 * dt;
    points.extend([at(t + (1.0 - t) / 3.0), at(t + 2.0 * (1.0 - t) / 3.0), b]);
    // each piece's parameter length is its share of the line, so the curve runs at one speed
    // (the face-gap certificate follows the curve by its parameter, and does not close on a
    // piece that is short in space and long in parameter)
    let (s1, s2) = (0.3 + 3.0 * dt, 0.6 + 3.0 * dt);
    let knots = vec![
        0.0, 0.0, 0.0, 0.0, 0.3, 0.3, 0.3, s1, s1, s1, 0.6, 0.6, 0.6, s2, s2, s2, 1.0, 1.0, 1.0,
        1.0,
    ];
    assert_eq!(points.len() + 4, knots.len());
    rec.edges[e].curve = Curve::Spline {
        knots: knots.clone(),
        points: points.clone(),
    };
    rec.edges[e].interval = [0.0, 1.0];
    for u in rec.edges[e].uses.clone() {
        let face = &mut rec.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv: Vec<[f64; 2]> = points
            .iter()
            .map(|&p| [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)])
            .collect();
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = Curve2::Spline {
            knots: knots.clone(),
            points: uv,
        }
        .into();
    }
    rec
}

/// #17708 review: two pieces of no length on one edge are bounded together. Each cut is bounded
/// from the curve the cut before left, so the curve moves from the one read by up to the sum of
/// the bounds: with the edge's tolerance between one piece's span and two, the first piece is
/// cut and the second refused with the sum, past the tolerance.
#[test]
fn two_cuts_on_one_edge_are_bounded_by_their_sum() {
    use solidcore::heal::tolerance_defects::{cut_degenerate_pieces, Healed, Refusal};
    use solidcore::topology::brep::p3::edit_brep;
    // each short piece spans 3 dt of the 10 mm edge: 3e-7 mm
    let (dt, span) = (1e-8, 3e-7);
    let tol = 1.5 * span;
    let tols = Tols {
        body: 1e-9,
        edge: tol,
        vertex: tol,
    };
    let rec = box_with_two_short_spline_spans(tols, dt);
    let mut k = solidcore::Kernel::default();
    let (mut b, order) = solidcore_convert::brep::to_kernel(&mut k, &rec, true).unwrap();
    let spline = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Spline { .. }))
        .unwrap();
    let e = order.edges[spline];
    // the edge's tolerance between one piece's span and two
    let healed = edit_brep(&mut k, &mut b, |k, b, scope| {
        solidcore::topology::edge::set_tolerance(b, e, tol, false, false)?;
        let mut healed = Healed::default();
        cut_degenerate_pieces(k, b, scope.env, &mut healed)?;
        Ok(healed)
    })
    .unwrap();
    let [(cut, moved)] = healed.cut_pieces[..] else {
        panic!("one edge cut: {healed:?}")
    };
    assert_eq!(cut, e);
    assert!((span * (1.0 - 1e-6)..=tol).contains(&moved), "{moved}");
    let [(edge, Refusal::PieceTooLong(total))] = healed.refused_edges[..] else {
        panic!("the second cut refused: {healed:?}")
    };
    assert_eq!(edge, e);
    assert!(
        total > tol && total >= 2.0 * span * (1.0 - 1e-6),
        "{total} {tol}"
    );
}

/// The hair step with its riser's two end edges squeezed (as the heal's first step does): the
/// riser is a face bounded by its two long sides, between the same two vertices. The brep, the
/// riser and its two edges.
fn squeezed_riser(
    k: &mut solidcore::Kernel,
) -> (
    solidcore::topology::Brep,
    solidcore::topology::FaceId,
    [solidcore::topology::EdgeId; 2],
) {
    use solidcore::heal::tolerance_defects::{collapse_short_edges, squeeze_targets, Healed};
    use solidcore::topology::brep::p3::edit_brep;
    use solidcore::topology::{brep::p1, edge};
    let (mut b, _) =
        solidcore_convert::brep::to_kernel(k, &hair_step_box(3e-4, TOLS), true).unwrap();
    edit_brep(k, &mut b, |k, b, scope| {
        let targets = squeeze_targets(k, b)?;
        collapse_short_edges(k, b, scope.env, &targets, &mut Healed::default())
    })
    .unwrap();
    let mut on: HashMap<solidcore::topology::FaceId, Vec<solidcore::topology::EdgeId>> =
        HashMap::new();
    for e in p1::edges(&b, None).unwrap() {
        for f in edge::faces(&b, e, None).unwrap() {
            on.entry(f).or_default().push(e);
        }
    }
    let riser: Vec<_> = on.iter().filter(|(_, es)| es.len() == 2).collect();
    let [(f, es)] = riser[..] else {
        panic!("one two-edge face: {riser:?}")
    };
    (b, *f, [es[0], es[1]])
}

/// What collapsing the two-edge faces of `b` does after `change`: the faces collapsed and the
/// faces refused.
fn collapse_after(
    k: &mut solidcore::Kernel,
    b: &mut solidcore::topology::Brep,
    change: impl FnOnce(
        &mut solidcore::topology::Brep,
        &mut solidcore::topology::edge::NotifyEnv<'_>,
    ) -> solidcore::Result<()>,
) -> solidcore::heal::tolerance_defects::Healed {
    use solidcore::heal::tolerance_defects::{collapse_coincident_two_edge_faces, Healed};
    use solidcore::topology::brep::p3::edit_brep;
    edit_brep(k, b, |k, b, scope| {
        change(b, scope.env)?;
        let mut healed = Healed::default();
        collapse_coincident_two_edge_faces(k, b, scope.env, &mut healed)?;
        Ok(healed)
    })
    .unwrap()
}

/// The real-defect side of the sliver collapse's certificate (#17708 review): a riser whose two
/// sides are a hair farther apart than the kept edge's tolerance is not collapsed, and the
/// refusal names the bound; one whose removed edge has the larger tolerance is not collapsed
/// either (collapsing would grow the kept edge's), while the same tolerance on the kept edge
/// collapses it.
#[test]
fn a_sliver_wider_than_its_tolerance_or_losing_the_larger_tolerance_is_not_collapsed() {
    use solidcore::heal::tolerance_defects::Refusal;
    use solidcore::topology::{edge, vertex};
    let mut k = solidcore::Kernel::default();
    let (_, f, [e1, e2]) = squeezed_riser(&mut k);
    // As squeezed, the riser collapses.
    let (mut b, ..) = squeezed_riser(&mut k);
    let healed = collapse_after(&mut k, &mut b, |_, _| Ok(()));
    assert_eq!(healed.collapsed.len(), 1, "{healed:?}");
    let tol = TOLS.edge;
    // One side bowed in its middle a hair past the tolerance, away from the other.
    for side in [e1, e2] {
        let (mut b, ..) = squeezed_riser(&mut k);
        let bow = 1.01 * tol;
        let healed = collapse_after(&mut k, &mut b, |b, env| {
            let (s, t) = edge::start_end_vertices(b, side)?;
            let (p, q) = (vertex::point(b, s.unwrap())?, vertex::point(b, t.unwrap())?);
            let mid = (p + q) * 0.5;
            // a quadratic Bezier is `bow` from its chord at its middle when its middle control
            // point is twice that off the chord
            let off = solidcore::math::Vec3::new(0.0, 0.0, 2.0 * bow);
            let cpts = [p, mid + off, q]
                .map(solidcore::nurbs::math::CPoint::from_point)
                .to_vec();
            let nurb = solidcore::nurbs::crv_basic::Curve::new(
                cpts,
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )?;
            let c = solidcore::curve::curve::Curve::from(
                solidcore::nurbs::b_spline_curve::BSplineCurve::from_nurb(nurb, 3, false),
            );
            let interval = solidcore::curve::curve::p2::CurveEvaluate::natural_interval(&c);
            let options = edge::SetCurveOptions {
                delete_old_curve: true,
                ..edge::SetCurveOptions::default()
            };
            edge::set_curve(b, side, Some(c), options, env, [None, None])?;
            edge::set_interval(b, side, &interval)
        });
        assert!(healed.collapsed.is_empty(), "{healed:?}");
        let [(face, Refusal::NotCoincident(d))] = healed.refused_faces[..] else {
            panic!("refused as not coincident: {healed:?}")
        };
        assert_eq!(face, f);
        assert!(d >= bow * (1.0 - 1e-9) && d > tol, "{d} {bow}");
    }
    // The larger tolerance on each side in turn: removed, it refuses; kept, it collapses.
    let mut outcomes = Vec::new();
    for side in [e1, e2] {
        let (mut b, ..) = squeezed_riser(&mut k);
        let healed = collapse_after(&mut k, &mut b, |b, _| {
            edge::set_tolerance(b, side, 2.0 * tol, false, false)
        });
        outcomes.push(match (&healed.collapsed[..], &healed.refused_faces[..]) {
            ([_], []) => "collapsed",
            ([], [(face, Refusal::WouldGrow)]) if *face == f => "would grow",
            _ => panic!("{healed:?}"),
        });
    }
    outcomes.sort_unstable();
    assert_eq!(outcomes, ["collapsed", "would grow"]);
}

/// #21915: the sliver collapse never swallows a cancellation. A counting token first counts
/// the polls of collapsing the squeezed riser, `whole`; a token cancelled at each poll in turn
/// then stops the collapse with `Cancelled`, the zero-area test's polls among them, instead of
/// reporting the riser refused as `NotZeroArea` (or any other answer).
#[test]
fn the_sliver_collapse_stops_on_a_cancel_at_any_poll() {
    use solidcore::heal::tolerance_defects::{collapse_coincident_two_edge_faces, Healed};
    use solidcore::kernel::CancelToken;
    use solidcore::topology::brep::p3::edit_brep;
    let collapse = |token: CancelToken| {
        let mut k = solidcore::Kernel::default();
        let (mut b, ..) = squeezed_riser(&mut k);
        k.set_cancel_token(token);
        edit_brep(&mut k, &mut b, |k, b, scope| {
            let mut healed = Healed::default();
            collapse_coincident_two_edge_faces(k, b, scope.env, &mut healed)?;
            Ok(healed)
        })
    };
    let probe = CancelToken::after_polls(u64::MAX);
    let healed = collapse(probe.clone()).unwrap();
    assert_eq!(healed.collapsed.len(), 1, "{healed:?}");
    let whole = probe.polls().unwrap();
    assert!(whole >= 2, "the collapse polls {whole} times");
    let answered: Vec<_> = (1..=whole)
        .filter_map(|n| match collapse(CancelToken::after_polls(n)) {
            Err(e) if e.is_cancelled() => None,
            other => Some((n, format!("{other:?}"))),
        })
        .collect();
    assert!(
        answered.is_empty(),
        "of {whole} polls, a cancel at these did not stop the collapse: {answered:?}"
    );
}

/// The squeeze's clusters are found under the kernel's token: a cancelled heal stops there too,
/// before the squeeze's own edge limit is checked; not cancelled, the hair step's riser ends
/// squeeze to their targets.
#[test]
fn squeeze_targets_stop_when_cancelled() {
    use solidcore::heal::tolerance_defects::squeeze_targets;
    let mut k = solidcore::Kernel::default();
    let (b, _) =
        solidcore_convert::brep::to_kernel(&mut k, &hair_step_box(3e-4, TOLS), true).unwrap();
    assert!(!squeeze_targets(&k, &b).unwrap().is_empty());
    let token = solidcore::kernel::CancelToken::new();
    token.cancel();
    k.set_cancel_token(token);
    assert!(squeeze_targets(&k, &b).unwrap_err().is_cancelled());
}

/// #17708 review: a NaN tolerance on either side of a sliver refuses its collapse, and no NaN
/// reaches the edge kept.
#[test]
fn a_sliver_with_a_nan_tolerance_is_not_collapsed() {
    use solidcore::topology::edge;
    let mut k = solidcore::Kernel::default();
    let (_, f, [e1, e2]) = squeezed_riser(&mut k);
    for side in [e1, e2] {
        let (mut b, ..) = squeezed_riser(&mut k);
        let healed = collapse_after(&mut k, &mut b, |b, _| {
            edge::set_tolerance(b, side, f64::NAN, false, false)
        });
        assert!(healed.collapsed.is_empty(), "{healed:?}");
        assert!(
            matches!(healed.refused_faces[..], [(face, _)] if face == f),
            "{healed:?}"
        );
        assert!(solidcore::topology::brep::p1::edges(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&e| e != side)
            .all(|e| !edge::tolerance(&b, e).unwrap().is_nan()));
    }
}

/// A cut whose curve no longer ends on its vertex is refused, and nothing is cut: the spline
/// box's pieces of no length, with the spline edge's vertex tolerances 0 (so the trimmed form's
/// ends, a rounding off the vertices, are farther than the vertices' tolerances).
#[test]
fn a_cut_whose_curve_misses_its_vertex_is_refused_and_nothing_is_cut() {
    use solidcore::heal::tolerance_defects::{cut_degenerate_pieces, Healed, Refusal};
    use solidcore::topology::brep::p3::edit_brep;
    use solidcore::topology::{edge, vertex};
    let mut k = solidcore::Kernel::default();
    let tol = 3e-6;
    let rec = box_with_two_short_spline_spans(
        Tols {
            body: 1e-9,
            edge: tol,
            vertex: tol,
        },
        1e-8,
    );
    let (mut b, order) = solidcore_convert::brep::to_kernel(&mut k, &rec, true).unwrap();
    let spline = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Spline { .. }))
        .unwrap();
    let e = order.edges[spline];
    let before = format!("{:?}", edge::curve(&b, e).unwrap());
    let healed = edit_brep(&mut k, &mut b, |k, b, scope| {
        let (s, t) = edge::start_end_vertices(b, e)?;
        vertex::set_tolerance(b, s.unwrap(), 0.0, false, false)?;
        vertex::set_tolerance(b, t.unwrap(), 0.0, false, false)?;
        let mut healed = Healed::default();
        let any = cut_degenerate_pieces(k, b, scope.env, &mut healed)?;
        assert!(!any, "nothing is cut");
        Ok(healed)
    })
    .unwrap();
    assert!(healed.cut_pieces.is_empty(), "{healed:?}");
    let [(edge_refused, Refusal::CutEnd(d))] = healed.refused_edges[..] else {
        panic!("one CutEnd refusal: {healed:?}");
    };
    assert_eq!(edge_refused, e);
    assert!(
        d > 0.0 && d < 1e-9,
        "a rounding off the vertex, above its tolerance 0: {d}"
    );
    assert_eq!(
        format!("{:?}", edge::curve(&b, e).unwrap()),
        before,
        "the curve is as read"
    );
}

/// A squeeze whose re-ended neighbour misses the new point (the edge's own vertices at
/// tolerance 0), or whose neighbour's far end misses its own vertex (the neighbours' far
/// vertices at tolerance 0), is refused with `NeighbourEnd`, and the edge stays.
#[test]
fn a_squeeze_whose_neighbour_misses_a_vertex_is_refused() {
    use solidcore::heal::tolerance_defects::{collapse_short_edge, Refusal};
    use solidcore::topology::brep::p3::edit_brep;
    use solidcore::topology::{edge, vertex};
    let mut k = solidcore::Kernel::default();
    let step = 3e-4;
    let (a, z) = ([0.0, 5.0, 10.0], [0.0, 5.0, 10.0 + step]);
    for far in [false, true] {
        let rec = hair_step_box(step, TOLS);
        let (mut b, order) = solidcore_convert::brep::to_kernel(&mut k, &rec, true).unwrap();
        let riser = rec
            .edges
            .iter()
            .position(|e| matches!(e.curve, Curve::Line { start, end } if (start, end) == (a, z) || (start, end) == (z, a)))
            .unwrap();
        let e = order.edges[riser];
        let r = edit_brep(&mut k, &mut b, |k, b, scope| {
            let (s, t) = edge::start_end_vertices(b, e)?;
            let (s, t) = (s.unwrap(), t.unwrap());
            if far {
                for x in [s, t] {
                    for n in vertex::edges(b, x, None)? {
                        let (p, q) = edge::start_end_vertices(b, n)?;
                        for y in [p, q].into_iter().flatten().filter(|y| *y != s && *y != t) {
                            vertex::set_tolerance(b, y, 0.0, false, false)?;
                        }
                    }
                }
            } else {
                vertex::set_tolerance(b, s, 0.0, false, false)?;
                vertex::set_tolerance(b, t, 0.0, false, false)?;
            }
            collapse_short_edge(k, b, scope.env, e, None)
        })
        .unwrap();
        let Err(Refusal::NeighbourEnd(n, d)) = r else {
            panic!("far {far}: a NeighbourEnd refusal: {r:?}");
        };
        assert_ne!(n, e);
        assert!(
            d > 0.0 && d < 1e-9,
            "far {far}: a rounding off the vertex: {d}"
        );
        assert!(b.edge(e).is_ok(), "far {far}: the edge stays");
    }
}

/// A 10 mm box whose front top edge, (0, 0, 10) to (10, 0, 10), is a quadratic B-spline with
/// its middle control point `2 bow` above the edge's midpoint, in the front face's plane y = 0:
/// the edge lies on the front face, and its height over the top face z = 10 is
/// `4 bow t (1 - t)`, so its gap to the top face is `bow`, at its middle. Its x is `10 t`, so the
/// top face's straight pcurve is the curve's foot at every parameter, and the front face's
/// pcurve is the same quadratic in that plane's parameters.
fn box_with_a_bowed_top_edge(bow: f64, tols: Tols) -> Record {
    slab_with_a_bowed_top_edge(bow, 10.0, tols)
}

/// [`box_with_a_bowed_top_edge`] with the box `depth` deep (its back face at y = `depth`).
fn slab_with_a_bowed_top_edge(bow: f64, depth: f64, tols: Tols) -> Record {
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, depth, 0.0],
        [0.0, depth, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, depth, 10.0],
        [0.0, depth, 10.0],
    ];
    let cycles: [&[usize]; 6] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[0, 1, 5, 4],
        &[1, 2, 6, 5],
        &[2, 3, 7, 6],
        &[3, 0, 4, 7],
    ];
    let mut rec = polyhedron(&corners, &cycles, tols);
    bow_edge(&mut rec, corners[4], corners[5], bow);
    rec
}

/// Bows the line edge from `p` to `q` (one of constant y and z, along x) into a quadratic
/// B-spline in its face of constant y, its middle control point `2 bow` along z from the edge's
/// midpoint (`bow` signed): its gap to its face of constant z is `|bow|`, at its middle. That face's
/// pcurve is the straight foot, the other face's the quadratic in its parameters.
fn bow_edge(rec: &mut Record, p: [f64; 3], q: [f64; 3], bow: f64) {
    spline_edge(rec, p, q, |a, b| {
        let middle = [
            (a[0] + b[0]) / 2.0,
            (a[1] + b[1]) / 2.0,
            (a[2] + b[2]) / 2.0 + 2.0 * bow,
        ];
        (vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![a, middle, b])
    });
}

/// Makes the line edge from `p` to `q` (one of constant y and z, along x) the B-spline `shape`
/// gives from the line's start and end, `(knots, points)`, in its face of constant y. The curve's
/// x must run linearly in its parameter from start to end, so that its face of constant z takes
/// the straight foot as its pcurve, and the other face the curve itself in its parameters.
fn spline_edge(
    rec: &mut Record,
    p: [f64; 3],
    q: [f64; 3],
    shape: impl Fn([f64; 3], [f64; 3]) -> (Vec<f64>, Vec<[f64; 3]>),
) {
    let e = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Line { start, end } if (start, end) == (p, q) || (start, end) == (q, p)))
        .unwrap();
    let Curve::Line { start: a, end: b } = rec.edges[e].curve.clone() else {
        unreachable!()
    };
    let (knots, points) = shape(a, b);
    let (k0, k1) = (knots[0], knots[knots.len() - 1]);
    rec.edges[e].interval = [k0, k1];
    rec.edges[e].curve = Curve::Spline {
        knots: knots.clone(),
        points: points.clone(),
    };
    for u in rec.edges[e].uses.clone() {
        let face = &mut rec.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv = |p: [f64; 3]| [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)];
        let normal = cross(u_axis, v_axis);
        // on the face of constant z the pcurve is the straight foot; on the face of constant y
        // the curve itself
        let pcurve = if normal[2].abs() > 0.5 {
            Curve2::Spline {
                knots: vec![k0, k0, k1, k1],
                points: vec![uv(a), uv(b)],
            }
        } else {
            Curve2::Spline {
                knots: knots.clone(),
                points: points.iter().map(|&p| uv(p)).collect(),
            }
        };
        // the face's domain holds the pcurve (its control points bound it)
        if let Curve2::Spline { points, .. } = &pcurve {
            for p in points {
                for (range, &x) in face.domain.iter_mut().zip(p) {
                    range[0] = range[0].min(x);
                    range[1] = range[1].max(x);
                }
            }
        }
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = pcurve.into();
    }
}

/// A prism along x, 10 long and 10 high, whose cross-section is `bottom_depth` deep (in y) at its
/// foot z = 0 and `top_depth` at z = 10, its back face the plane between; its front top edge
/// bowed up by `top_bow` and its front bottom edge down by `bottom_bow` ([`bow_edge`]).
fn prism_with_two_bowed_edges(
    top_bow: f64,
    bottom_bow: f64,
    bottom_depth: f64,
    top_depth: f64,
    tols: Tols,
) -> Record {
    let (mut rec, corners) = prism(bottom_depth, top_depth, tols);
    bow_edge(&mut rec, corners[4], corners[5], top_bow);
    bow_edge(&mut rec, corners[0], corners[1], -bottom_bow);
    rec
}

/// The prism of [`prism_with_two_bowed_edges`] with its front top edge bowed up by `top_bow` and
/// its front bottom edge the chain of [`bump_edge`], its bump `h` deep.
fn prism_with_a_bowed_top_and_a_bumped_foot(top_bow: f64, h: f64, tols: Tols) -> Record {
    let (mut rec, corners) = prism(0.1, 0.1, tols);
    bow_edge(&mut rec, corners[4], corners[5], top_bow);
    bump_edge(&mut rec, corners[0], corners[1], h);
    rec
}

/// The straight-edged prism of [`prism_with_two_bowed_edges`] and its corners.
fn prism(bottom_depth: f64, top_depth: f64, tols: Tols) -> (Record, [[f64; 3]; 8]) {
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, bottom_depth, 0.0],
        [0.0, bottom_depth, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, top_depth, 10.0],
        [0.0, top_depth, 10.0],
    ];
    let cycles: [&[usize]; 6] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[0, 1, 5, 4],
        &[1, 2, 6, 5],
        &[2, 3, 7, 6],
        &[3, 0, 4, 7],
    ];
    (polyhedron(&corners, &cycles, tols), corners)
}

/// Makes the line edge from `p` to `q` (as [`spline_edge`]) a chain of ten cubic Bézier spans over
/// [0, 10], its control points evenly spaced along the line, the third of its third span moved `h`
/// along +z and the second of its fourth span `h` along -z: the chain stays tangent-continuous
/// (C1) at every joint. The two spans' offsets from the line are `3 t^2 (1 - t) h` and
/// `3 t (1 - t)^2 h` (t each one's own parameter), at most `4 h / 9`, at `t = 2 / 3` and `1 / 3`;
/// the healer's and the check's gap samples, at the ends and middle of every span of a curve of
/// ten spans, read at most `3 h / 8` there.
fn bump_edge(rec: &mut Record, p: [f64; 3], q: [f64; 3], h: f64) {
    spline_edge(rec, p, q, |a, b| {
        let mut knots = vec![0.0; 4];
        for k in 1..10 {
            knots.extend([f64::from(k); 3]);
        }
        knots.extend([10.0; 4]);
        let points = (0..=30)
            .map(|i| {
                let s = f64::from(i) / 30.0;
                let dz = match i {
                    8 => h,
                    10 => -h,
                    _ => 0.0,
                };
                [
                    a[0] + s * (b[0] - a[0]),
                    a[1] + s * (b[1] - a[1]),
                    a[2] + s * (b[2] - a[2]) + dz,
                ]
            })
            .collect();
        (knots, points)
    });
}

/// The STEP reader's covered edge can exceed the body's width limit even though
/// the curve and trims fit a smaller tube. The width of that tube is measured on
/// the stored geometry; a larger bow at the very same edge must still be refused.
#[test]
fn an_imported_edge_tightens_only_when_its_whole_gap_fits() {
    // The check's limit is 1000 times the body's zone. A displaced vertex
    // elsewhere exposes a different gap once Test 59 passes.
    let limit = TOLS.body * 500.0;
    for (bow, vertex_gap, fits) in [
        (0.75 * limit, 0.0, true),
        (1.25 * limit, 0.0, false),
        (0.75 * limit, 3e-4, false),
    ] {
        let mut rec = with_vertex_gap(
            box_with_a_bowed_top_edge(bow, TOLS),
            [10.0, 10.0, 0.0],
            [0.0, 0.0, vertex_gap],
        );
        let e = rec
            .edges
            .iter_mut()
            .find(|e| matches!(e.curve, Curve::Spline { .. }))
            .unwrap();
        e.tolerance = 4.0 * limit;
        for v in e.vertices {
            rec.vertices[v as usize].tolerance = e.tolerance;
        }
        let (body, order) = Body::from_record(&rec, true).unwrap();
        assert!(failed(&body).contains(&59));
        let (out, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
        assert_eq!(out.is_some(), fits, "{report:?}");
        if vertex_gap > 0.0 {
            assert_eq!(report.tightened_edges, 1);
            assert!(report.after.as_ref().is_some_and(|c| !c.is_valid()));
        }
        if let Some(out) = out {
            let (before, _) = body.to_record().unwrap();
            let (saved, _) = out.body.to_record().unwrap();
            assert_eq!(saved.tolerance, TOLS.body);
            assert_eq!(saved.faces, before.faces);
            assert_eq!(
                saved.edges.iter().map(|e| &e.curve).collect::<Vec<_>>(),
                before.edges.iter().map(|e| &e.curve).collect::<Vec<_>>()
            );
            let e = saved
                .edges
                .iter()
                .find(|e| matches!(e.curve, Curve::Spline { .. }))
                .unwrap();
            assert!(bow <= e.tolerance / 2.0 && e.tolerance / 2.0 < limit);
            let (read, _) = Body::from_record(&saved, true).unwrap();
            assert!(failed(&read).is_empty());
            assert_eq!((report.tightened_edges, report.tightened_vertices), (1, 2));
            assert_eq!(report.largest_bound, 0.0);
        }
    }
}

/// A trim end on an unchanged neighbour can need the original vertex width even
/// when its 3D edge meets the vertex exactly and the wide edge fits a smaller tube.
#[test]
fn tightening_an_edge_keeps_a_vertex_that_still_covers_a_neighbours_trim() {
    let limit = TOLS.body * 500.0;
    let bow = 0.25 * limit;
    for longer_support in [false, true] {
        let mut rec = box_with_a_bowed_top_edge(bow, TOLS);
        let e = rec
            .edges
            .iter_mut()
            .find(|e| matches!(e.curve, Curve::Spline { .. }))
            .unwrap();
        e.tolerance = 4.0 * limit;
        for v in e.vertices {
            rec.vertices[v as usize].tolerance = e.tolerance;
        }
        let v = e.vertices[0];
        let [guarded, clear] = e.vertices.map(|i| rec.vertices[i as usize].point);
        let original_radius = rec.vertices[v as usize].tolerance / 2.0;
        let other = rec
            .edges
            .iter_mut()
            .find(|e| e.vertices.contains(&v) && matches!(e.curve, Curve::Line { .. }))
            .unwrap();
        let end = usize::from(other.vertices[1] == v);
        // The record accepts a relative difference between edge and pcurve parameters.
        // Give both a large parameter origin so a longer trim is representable.
        let base = 1e7;
        if longer_support {
            let Curve::Line { start, end } = other.curve else {
                unreachable!()
            };
            other.interval = [base, base + 1.0];
            other.curve = Curve::Spline {
                knots: vec![base, base, base + 1.0, base + 1.0],
                points: vec![start, end],
            };
        }
        for (n, u) in other.uses.iter().enumerate() {
            let Loop::Edges { edges } = &mut rec.faces[u.face as usize].loops[u.r#loop as usize]
            else {
                unreachable!()
            };
            let Curve2::Spline { points, knots } = &mut *edges[u.position as usize].pcurve else {
                unreachable!()
            };
            if longer_support {
                for t in knots.iter_mut() {
                    *t += base;
                }
                // Only this use is off at the active end; both its natural ends are exact.
                if n == 0 {
                    if end == 0 {
                        knots[..2].fill(base - 0.001);
                    } else {
                        knots[2..].fill(base + 1.001);
                    }
                }
            } else if n == 0 {
                // Move the natural trim end inward so it stays inside the face domain.
                let opposite = points[1 - end];
                for (coordinate, target) in points[end].iter_mut().zip(opposite) {
                    *coordinate += (target - *coordinate) * (limit / 10.0);
                }
            }
        }
        let (body, order) = Body::from_record(&rec, true).unwrap();
        let (out, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
        let Some(out) = out else {
            panic!("expected the healed body, longer_support={longer_support}: {report:?}");
        };
        let radius_at = |point| {
            out.record
                .vertices
                .iter()
                .find(|v| v.point == point)
                .unwrap()
                .tolerance
                / 2.0
        };
        let guarded_radius = radius_at(guarded);
        let clear_radius = radius_at(clear);
        assert_eq!(
            guarded_radius, original_radius,
            "longer_support={longer_support}"
        );
        assert!(
            (bow..limit).contains(&clear_radius),
            "clear endpoint radius {clear_radius}, longer_support={longer_support}"
        );
        assert_eq!(
            (report.tightened_edges, report.tightened_vertices),
            (1, 1),
            "{report:?}"
        );
    }
}

/// SMLib's healer (`Fix_TolSizes`, run by `Body::from_record(rec, false)`) gives an edge
/// `1.1 g - 1e-5` for a sampled edge/face gap `g`. An imported edge whose gap is under the limit
/// the pointer check holds an edge to (1000 times the body's 1e-5, `SmBrep` test 59), but over
/// 0.91 of it, was given a tolerance the check refuses, and its end vertices with it (test 82).
/// Its tolerance is now the certified bound of the gap, which is the bow: covered, and under the
/// limit. Where the formula stays under the limit nothing changes, the body's tolerance with it.
/// A gap past the limit is
/// [`an_edge_whose_gap_is_past_the_check_limit_raises_the_body_tolerance_to_hold_it`].
#[test]
fn an_edge_whose_gap_is_under_the_check_limit_heals_to_a_tolerance_under_it() {
    let limit = 1000.0 * 1e-5;
    let zone_of = |body: &Body, bow: f64| {
        let (healed, _) = body.to_record().unwrap();
        // the bowed edge: the one whose curve is the quadratic (a record holds twice the zone)
        let e = healed
            .edges
            .iter()
            .find(|e| matches!(&e.curve, Curve::Spline { points, .. } if points.len() == 3))
            .unwrap_or_else(|| panic!("bow {bow}: no bowed edge in {:?}", healed.edges));
        e.tolerance / 2.0
    };

    // 0.95 of the limit: the formula's 1.1 * 9.5e-3 - 1e-5 = 1.044e-2 is past it
    let bow = 0.95 * limit;
    let (body, _) = Body::from_record(&box_with_a_bowed_top_edge(bow, TOLS), false).unwrap();
    assert_eq!(failed(&body), Vec::<u32>::new());
    assert_eq!(body.tolerance().unwrap(), 1e-5);
    let zone = zone_of(&body, bow);
    assert!(bow <= zone && zone < limit, "zone {zone}");
    // the bound's own scale is a hundredth of the limit
    assert!(zone <= bow + limit / 100.0, "zone {zone}");

    // half the limit: the formula, unchanged
    let bow = 0.5 * limit;
    let (body, _) = Body::from_record(&box_with_a_bowed_top_edge(bow, TOLS), false).unwrap();
    assert_eq!(failed(&body), Vec::<u32>::new());
    assert_eq!(body.tolerance().unwrap(), 1e-5);
    let zone = zone_of(&body, bow);
    let formula = 1.1 * bow - 1e-5;
    assert!(
        (zone - formula).abs() <= 1e-3 * formula,
        "zone {zone}, formula {formula}"
    );
}

/// #21097: a 1 m box read with every tolerance 2e-5 (a zone of 1e-5, as a file stating 2e-5
/// gives) and no gap. The heal sets the body's tolerance to its size class's, 1e-4 for a longest
/// edge between 500 and 50 000 (validity-and-tolerances.md §7.2 step 2), but judged its faces,
/// edges and vertices against the 1e-5 it was read with: none was re-measured, so all stayed
/// under 0.99 of the body's and the pointer check refused them (`SmBrep` tests 6, 60 and 83).
/// Every local tolerance is now at least the body's (§5.1, invariant 5): the formula floors each
/// at 1e-4, a gapless box needs no more, and the check passes.
#[test]
fn a_large_box_read_at_a_tolerance_under_its_size_class_heals_to_one_band() {
    let s = 1000.0;
    let corners = [
        [0.0, 0.0, 0.0],
        [s, 0.0, 0.0],
        [s, s, 0.0],
        [0.0, s, 0.0],
        [0.0, 0.0, s],
        [s, 0.0, s],
        [s, s, s],
        [0.0, s, s],
    ];
    let cycles: [&[usize]; 6] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[0, 1, 5, 4],
        &[1, 2, 6, 5],
        &[2, 3, 7, 6],
        &[3, 0, 4, 7],
    ];
    let tols = Tols {
        body: 2e-5,
        edge: 2e-5,
        vertex: 2e-5,
    };
    let (body, _) = Body::from_record(&polyhedron(&corners, &cycles, tols), false).unwrap();
    assert_eq!(failed(&body), Vec::<u32>::new());
    assert_eq!(body.tolerance().unwrap(), 1e-4);
    let (healed, _) = body.to_record().unwrap();
    for t in healed
        .edges
        .iter()
        .map(|e| e.tolerance)
        .chain(healed.vertices.iter().map(|v| v.tolerance))
    {
        assert!(t / 2.0 >= 1e-4, "{t}");
    }
}

/// #21097: an imported edge whose enclosed gap is past the limit the pointer check holds an edge
/// to (1000 times the body's tolerance, `SmBrep` test 59). The heal gave the body its size class's
/// tolerance, 1e-5 for this 10 mm box, whatever the edge needed, and the check refused the edge
/// and its end vertices (test 82). The body's tolerance now holds the edge: the certified bound
/// of the edge's gap over 990 (the check's 1% margin under the limit), so the edge's tolerance is
/// the bound and under the limit.
///
/// The bowed edge's gap to the top face is the bow (`box_with_a_bowed_top_edge`), and its
/// certified bound is within the bound's own scale (a hundredth of the size class's limit, 1e-4)
/// above it. So for a bow `g` the body's tolerance is between `g / 990` and `(g + 1e-4) / 990`,
/// the edge's zone between `g` and `g + 1e-4`, and the check passes. 1.05 of the limit and #21097's
/// 0.0125 both. Every other entity is at least the body's tolerance (invariant 5).
#[test]
fn an_edge_whose_gap_is_past_the_check_limit_raises_the_body_tolerance_to_hold_it() {
    for bow in [1.05 * 1e-2, 0.0125] {
        let rec = box_with_a_bowed_top_edge(bow, TOLS);
        let (body, _) = Body::from_record(&rec, false).unwrap();
        assert_eq!(failed(&body), Vec::<u32>::new(), "bow {bow}");
        let body_tol = body.tolerance().unwrap();
        assert!(
            bow / 990.0 <= body_tol && body_tol <= (bow + 1e-4) / 990.0,
            "bow {bow}: body {body_tol}"
        );
        let (healed, _) = body.to_record().unwrap();
        let zone = healed
            .edges
            .iter()
            .find(|e| matches!(&e.curve, Curve::Spline { points, .. } if points.len() == 3))
            .unwrap()
            .tolerance
            / 2.0;
        assert!(
            bow <= zone && zone <= bow + 1e-4 && zone < 1000.0 * body_tol,
            "bow {bow}: zone {zone}, body {body_tol}"
        );
        for t in healed
            .edges
            .iter()
            .map(|e| e.tolerance)
            .chain(healed.vertices.iter().map(|v| v.tolerance))
        {
            assert!(
                t / 2.0 >= body_tol,
                "bow {bow}: {t} under the body's {body_tol}"
            );
        }
    }
}

/// #21097 review: a raised body tolerance lifts the check's limit, and the check proves no vertex
/// ball clear below it, but the bowed edge's end vertices take the edge's tolerance, past the size
/// class's limit (1e-2). In a slab 0.01 deep, the back face, which those vertices do not bound,
/// lies 0.01 from each, inside the 0.0125 ball #21097's bow gives them. The heal raised the body
/// and the check passed a ball that reaches the back face (validity-and-tolerances.md §8: "A tube
/// must stay clear of what it does not bound"). The raise now needs every such ball proved clear:
/// this body keeps its size class's 1e-5 and the check refuses the edge, as before the raise. A
/// slab 0.1 deep leaves the back face outside the ball, and the body is raised as in
/// [`an_edge_whose_gap_is_past_the_check_limit_raises_the_body_tolerance_to_hold_it`].
#[test]
fn a_raise_whose_end_vertex_balls_would_reach_a_face_they_do_not_bound_is_not_taken() {
    let bow = 0.0125;
    let (body, _) = Body::from_record(&slab_with_a_bowed_top_edge(bow, 0.01, TOLS), false).unwrap();
    assert_eq!(body.tolerance().unwrap(), 1e-5);
    assert!(failed(&body).contains(&59), "{:?}", failed(&body));

    let (body, _) = Body::from_record(&slab_with_a_bowed_top_edge(bow, 0.1, TOLS), false).unwrap();
    assert_eq!(failed(&body), Vec::<u32>::new());
    let body_tol = body.tolerance().unwrap();
    assert!(
        bow / 990.0 <= body_tol && body_tol <= (bow + 1e-4) / 990.0,
        "body {body_tol}"
    );
}

/// #21097 review: with two edges past the size class's limit, the larger sets the raise, and the
/// end vertices of both are proved clear at the tolerance their edges get under it. The prism's
/// top edge bows 0.03 and raises the body to about 3.03e-5, a limit of about 0.0303. Its bottom
/// edge bows 0.018: its formula `1.1 g - def`, about 0.0198, reaches the size class's limit
/// (1e-2), so it takes its certified bound, the bow 0.018 to within the bound's scale (1e-4),
/// under a raise as without one ([`a_raise_keeps_the_size_class_s_threshold_for_a_certified_gap`]),
/// and its end vertices are floored at that. The prism is 0.1 deep at its top, where the top
/// edge's 0.03 balls clear the back face. At a foot 0.019 deep the bottom edge's balls clear it
/// too, and the body is raised with a check that passes. At a foot 0.0175 deep they reach it: the
/// body keeps its size class's 1e-5 and the check refuses the edges, as before the raise.
#[test]
fn a_raise_proves_each_end_vertex_ball_at_the_tolerance_its_edge_gets_under_it() {
    let rec = prism_with_two_bowed_edges(0.03, 0.018, 0.0175, 0.1, TOLS);
    let (body, _) = Body::from_record(&rec, false).unwrap();
    assert_eq!(body.tolerance().unwrap(), 1e-5);
    assert!(failed(&body).contains(&59), "{:?}", failed(&body));

    for foot in [0.019, 0.03] {
        let rec = prism_with_two_bowed_edges(0.03, 0.018, foot, 0.1, TOLS);
        let (body, _) = Body::from_record(&rec, false).unwrap();
        assert_eq!(failed(&body), Vec::<u32>::new(), "foot {foot}");
        let body_tol = body.tolerance().unwrap();
        assert!(
            (0.03 / 990.0..=(0.03 + 1e-4) / 990.0).contains(&body_tol),
            "foot {foot}: body {body_tol}"
        );
        // the bottom edge holds its bound, and its end vertices at least that
        let (healed, _) = body.to_record().unwrap();
        let bottom = healed
            .edges
            .iter()
            .find(|e| {
                e.vertices
                    .iter()
                    .all(|&v| healed.vertices[v as usize].point[2] == 0.0)
                    && matches!(&e.curve, Curve::Spline { points, .. } if points.len() == 3)
            })
            .unwrap();
        let zone = bottom.tolerance / 2.0;
        assert!(
            (0.018..=0.018 + 1e-4).contains(&zone),
            "foot {foot}: bottom edge {zone}"
        );
        for &v in &bottom.vertices {
            assert!(healed.vertices[v as usize].tolerance >= bottom.tolerance);
        }
    }
}

/// #21097 review: a vertex is re-measured only where its tolerance was judged bad, by equality to
/// its gap formula. A gapless corner read at its size class's tolerance (a zone of 1e-5, a record's
/// 2e-5) is judged right; the raise lifts it to exactly the body's tolerance, so it is not below
/// the body either, and it kept that while the bowed edge it ends took 0.0125: a vertex under its
/// edge (validity-and-tolerances.md §9 invariant 5). The ends of the edges a raised body's step
/// sets are now re-measured where they are below them, and the formula floors them at the edge.
#[test]
fn a_raised_edge_s_end_vertices_read_at_the_size_class_tolerance_are_floored_at_it() {
    let tols = Tols {
        vertex: 2e-5,
        ..TOLS
    };
    let (body, _) = Body::from_record(&box_with_a_bowed_top_edge(0.0125, tols), false).unwrap();
    assert_eq!(failed(&body), Vec::<u32>::new());
    assert!(body.tolerance().unwrap() > 1e-5);
    let (healed, _) = body.to_record().unwrap();
    for e in &healed.edges {
        for &v in &e.vertices {
            let t = healed.vertices[v as usize].tolerance;
            assert!(
                t >= e.tolerance,
                "vertex {v}: {t} under its edge's {}",
                e.tolerance
            );
        }
    }
}

/// #21097 review: the heal can be called on a list of vertices, edges and faces
/// (`topology::brep::p1::heal_brep`), and `Fix_TolSizes` measures and proves only those. A
/// vertex the list leaves out was not proved clear: the prism (top edge bowed 0.03, foot 0.015
/// deep, top 0.1) with its corner at the origin read at a zone of 0.02, past the size class's
/// limit (1e-2) and under the 0.0303 limit the raise gives the check, whose ball reaches the back
/// face 0.015 away. Healed with every vertex but that one, the body was raised to about 3.03e-5,
/// and the check, which proves no ball below its limit, would pass that vertex. A raise is now
/// taken only when the targets are the whole body: on that list the body keeps its size class's
/// 1e-5. Healed whole, the same body is raised (the corner is re-measured at its formula).
#[test]
fn a_heal_on_part_of_the_body_does_not_raise_its_tolerance() {
    use solidcore::heal::face_props::HealerOpType;
    use solidcore::topology::brep::p1::heal_brep;
    let mut rec = prism_with_two_bowed_edges(0.03, 0.0, 0.015, 0.1, TOLS);
    let corner = rec
        .vertices
        .iter()
        .position(|v| v.point == [0.0, 0.0, 0.0])
        .unwrap();
    rec.vertices[corner].tolerance = 0.04;
    let heal = |part: bool| {
        let mut k = solidcore::Kernel::default();
        let (mut b, order) = solidcore_convert::brep::to_kernel(&mut k, &rec, true).unwrap();
        let vertices: Vec<_> = b
            .vertex_list()
            .iter()
            .copied()
            .filter(|&v| !part || v != order.vertices[corner])
            .collect();
        let edges = b.edge_list().to_vec();
        let faces = b.face_list().to_vec();
        heal_brep(
            &mut k,
            &mut b,
            HealerOpType::All,
            Some(&vertices),
            Some(&edges),
            Some(&faces),
            false,
        )
        .unwrap();
        b.tolerance()
    };
    assert_eq!(heal(true), 1e-5);
    let whole = heal(false);
    assert!(
        (0.03 / 990.0..=(0.03 + 1e-4) / 990.0).contains(&whole),
        "whole body: {whole}"
    );
}

/// Record edge `edge`'s sampled edge/face gap and its gap formula as the healer reads `rec`
/// untrusted (the tolerance its props call for, with which they compare the edge's read one).
fn healer_gap_formula(rec: &Record, edge: usize) -> (f64, f64) {
    use solidcore::geom::tol::brep_size_calc_gap_zone_tol_3d;
    use solidcore::heal::face_props::HealerOpType;
    use solidcore::heal::heal_data::p1::HealBrepTargets;
    use solidcore::heal::heal_data::p2::HealData;
    use solidcore::topology::brep::p1::HealLoopHandle;
    let mut k = solidcore::Kernel::default();
    let (mut b, order) = solidcore_convert::brep::to_kernel(&mut k, rec, true).unwrap();
    let mut heal = HealData::<HealLoopHandle>::default();
    heal.heal_brep(
        &mut k,
        Some(&mut b),
        HealerOpType::CacheEdgeprops,
        HealBrepTargets::default(),
        false,
    )
    .unwrap();
    let p = heal
        .tgt_edge_props
        .iter()
        .filter_map(|&id| heal.edge_props.get(id))
        .find(|p| p.edge == Some(order.edges[edge]))
        .unwrap();
    let (ee, ef) = (
        p.max_edge_edge_gap_length(&b).unwrap(),
        p.max_edge_face_gap_length(&b).unwrap(),
    );
    (ef, brep_size_calc_gap_zone_tol_3d(&k, ee, ef, &b, None))
}

/// The record index of the bottom edge of [`prism_with_two_bowed_edges`], the bowed one on z = 0.
fn bowed_foot(rec: &Record) -> usize {
    rec.edges
        .iter()
        .position(|e| {
            e.vertices
                .iter()
                .all(|&v| rec.vertices[v as usize].point[2] == 0.0)
                && matches!(&e.curve, Curve::Spline { points, .. } if points.len() == 3)
        })
        .unwrap()
}

/// #21097 review of #25838: under a raise, no edge holds a tolerance at or past the size class's
/// limit (1e-2) that is not its certified bound. Two edges reached it.
/// - **Kept at the limit.** The prism's top edge (bowed 0.03) raises the body to about 3.03e-5.
///   Its bottom edge's bow is bisected until the healer's own gap formula for it lies within
///   1e-12 below the limit, and the edge is read at exactly the limit: within `EFF_ZERO` of its
///   formula, so the heal keeps it, and past the limit, so the raise re-measures it. Its formula
///   at the size class's tolerance is under the limit, so it took its sampled formula at the
///   raised body, about 0.00998. It now takes its certified bound, the bow to within 1e-4.
/// - **Over the limit only at the raised tolerance.** The top edge bowed 0.98 raises the body to
///   about 9.9e-4 (the prism 2 deep, so its balls clear the back face). The formula takes
///   `1.1 g` where it is under the gap `g`, and the raised body's tolerance it subtracts takes it
///   there: the bottom edge bowed 0.009095 has a formula of `1.1 g - 1e-5 = 0.0099945` at the
///   class's tolerance, under the limit, but `1.1 g = 0.0100045` at the raised body's, past it,
///   which it took, a sample past the limit. It now takes its certified bound.
///
/// In both the body is raised and the check's report is valid.
#[test]
fn a_raise_certifies_every_edge_it_leaves_at_or_past_the_class_limit() {
    let limit = 1000.0 * 1e-5;
    // kept at the limit: the largest bow whose formula is under the limit
    let foot = bowed_foot(&prism_with_two_bowed_edges(0.03, 0.009, 0.1, 0.1, TOLS));
    let formula_of = |bow: f64| {
        let rec = prism_with_two_bowed_edges(0.03, bow, 0.1, 0.1, TOLS);
        healer_gap_formula(&rec, foot).1
    };
    let (mut lo, mut hi) = (0.0090, 0.0092);
    assert!(formula_of(lo) < limit && formula_of(hi) >= limit);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if formula_of(mid) < limit {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let formula = formula_of(lo);
    assert!(
        formula < limit && limit - formula < 1e-12,
        "bow {lo}: formula {formula}"
    );
    let mut kept = prism_with_two_bowed_edges(0.03, lo, 0.1, 0.1, TOLS);
    kept.edges[foot].tolerance = 2.0 * limit;

    // over the limit only at the raised tolerance
    let over = prism_with_two_bowed_edges(0.98, 0.009095, 2.0, 2.0, TOLS);

    let mut wrong = Vec::new();
    for (name, rec, bow, raised) in [("kept", &kept, lo, 0.03), ("over", &over, 0.009095, 0.98)] {
        let (body, _) = Body::from_record(rec, false).unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        if !report.is_valid() {
            wrong.push(format!("{name}: {}", report.text));
        }
        // raised to hold the top edge's bound, within the read clamp (1e-4 of the vertices'
        // size, 1e-3 here)
        let body_tol = body.tolerance().unwrap();
        if !(raised / 990.0..=1e-3).contains(&body_tol) {
            wrong.push(format!("{name}: body {body_tol}"));
        }
        let zone = body.to_record().unwrap().0.edges[foot].tolerance / 2.0;
        if !(bow..=bow + 1e-4).contains(&zone) {
            wrong.push(format!(
                "{name}: the bottom edge's zone {zone}, its bow {bow}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// #21097 follow-up: a raise lifted the threshold from which an edge needs the certified bound of
/// its gap along with the check's limit. The prism's top edge (bowed 0.03) raises the body to
/// about 3.03e-5, a limit of about 0.0303. Its bottom edge is a C1 chain of ten cubic spans, two
/// bumped `h = 0.04` off the floor ([`bump_edge`]): the gap samples, the healer's and the check's
/// alike, read `3 h / 8 = 0.015`, the formula `1.1 * 0.015 - 1e-5 = 0.01649`, past the size
/// class's limit (1e-2); the gap is `4 h / 9 = 0.01778`. Under the raise the edge kept that
/// formula, whether read at exactly it (kept) or at any other tolerance (re-measured: under the
/// raised limit the formula stood), a tolerance under its gap that the check, sampling the same
/// points, passed. The threshold now stays the size class's limit under a raise
/// (validity-and-tolerances.md §8: a bound must be a bound): the edge takes its certified bound,
/// kept or not, and the body is raised as before with a check that passes.
#[test]
fn a_raise_keeps_the_size_class_s_threshold_for_a_certified_gap() {
    let h = 0.04;
    let mut rec = prism_with_a_bowed_top_and_a_bumped_foot(0.03, h, TOLS);
    let foot = rec
        .edges
        .iter()
        .position(|e| matches!(&e.curve, Curve::Spline { points, .. } if points.len() == 31))
        .unwrap();
    let (ef, formula) = healer_gap_formula(&rec, foot);
    assert!((ef - 3.0 * h / 8.0).abs() < 1e-12, "sampled gap {ef}");
    assert!(
        1e-2 <= formula && formula < 4.0 * h / 9.0,
        "formula {formula}"
    );

    // read at its formula (a record holds twice the zone), so kept; and read at another
    // tolerance, so re-measured: either way the edge holds its certified bound, the gap `4 h / 9`
    // to within the bound's own scale (a hundredth of the size class's limit, 1e-4), and the
    // body is raised by the top edge as before
    let gap = 4.0 * h / 9.0;
    for read in [2.0 * formula, TOLS.edge] {
        rec.edges[foot].tolerance = read;
        let (body, _) = Body::from_record(&rec, false).unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "read {read}: {}", report.text);
        assert_eq!(failed(&body), Vec::<u32>::new(), "read {read}");
        let body_tol = body.tolerance().unwrap();
        assert!(
            (0.03 / 990.0..=(0.03 + 1e-4) / 990.0).contains(&body_tol),
            "read {read}: body {body_tol}"
        );
        let zone = body.to_record().unwrap().0.edges[foot].tolerance / 2.0;
        assert!(
            (gap..=gap + 1e-4).contains(&zone),
            "read {read}: the edge's zone {zone}, its gap {gap}"
        );
    }
}

/// #21097: past the clamp the read puts on a stored zone tolerance (1e-4 of the vertices' size,
/// validity-and-tolerances.md §7.1; 1e-3 for this box, whose farthest coordinate is 10) the
/// body's tolerance is not raised: a bow of 1 needs `1 / 990 = 1.01e-3`. The body keeps its size
/// class's 1e-5 and the check refuses the edge, as before.
#[test]
fn an_edge_whose_gap_needs_a_body_tolerance_past_the_read_clamp_is_left_to_the_check() {
    let (body, _) = Body::from_record(&box_with_a_bowed_top_edge(1.0, TOLS), false).unwrap();
    assert_eq!(body.tolerance().unwrap(), 1e-5);
    assert!(failed(&body).contains(&59), "{:?}", failed(&body));
}

#[test]
fn a_trusted_cube_with_a_gapped_corner_is_reported() {
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let cycles: [&[usize]; 6] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[0, 1, 5, 4],
        &[2, 3, 7, 6],
        &[1, 2, 6, 5],
        &[0, 4, 7, 3],
    ];
    let gap_of = |gap: f64, corner_tol: Option<f64>, edge_tol: Option<f64>| {
        let mut r = with_vertex_gap(
            polyhedron(&corners, &cycles, TOLS),
            [10.0, 0.0, 0.0],
            [0.0, 0.0, gap],
        );
        let c = r
            .vertices
            .iter()
            .position(|v| v.point == [10.0, 0.0, gap])
            .unwrap() as u32;
        if let Some(t) = corner_tol {
            r.vertices[c as usize].tolerance = t;
        }
        if let Some(t) = edge_tol {
            for e in r.edges.iter_mut().filter(|e| e.vertices.contains(&c)) {
                e.tolerance = t;
            }
        }
        let (body, _) = Body::from_record(&r, true).unwrap();
        failed(&body)
    };
    // The gap is inside half the corner's 1e-3 tolerance.
    assert!(gap_of(2e-4, None, None).is_empty());
    // A 3e-4 corner leaves a 2e-4 gap over its 1.5e-4 limit: the four vertex/edge and
    // vertex/face gap tests report it.
    assert_eq!(
        gap_of(2e-4, Some(3e-4), None),
        vec![0, 0, 0, 1, 1, 2, 2, 2, 3]
    );
    // Where the edge curve's end is farther than the vertex and edge tolerances allow, the
    // pointer check reports test 61 before the tolerance pass runs.
    assert_eq!(gap_of(2e-4, Some(1e-5), Some(1e-5)), vec![61, 61, 61]);
    assert_eq!(gap_of(2e-3, None, None), vec![61, 61, 61]);
    // An edge tolerance wide enough for the curve end lets the tolerance pass report the
    // 2e-3 gap itself.
    assert_eq!(
        gap_of(2e-3, Some(1e-3), Some(3e-3)),
        vec![0, 0, 0, 1, 1, 2, 2, 2, 3]
    );
}

/// A block `size` wide on a square base whose top is a ridge `ridge` long along x at half its
/// width, `size / 2` high: two trapezoids meet at the ridge, two triangles end it. The ridge is
/// an edge between two large faces, and no face is small.
fn ridge_block(size: f64, ridge: f64, tols: Tols) -> Record {
    let (m, h) = (0.5 * size, 0.5 * size);
    let corners = [
        [0.0, 0.0, 0.0],
        [size, 0.0, 0.0],
        [size, size, 0.0],
        [0.0, size, 0.0],
        [m - 0.5 * ridge, m, h],
        [m + 0.5 * ridge, m, h],
    ];
    let cycles: [&[usize]; 5] = [
        &[0, 3, 2, 1], // bottom
        &[0, 1, 5, 4], // front
        &[2, 3, 4, 5], // back
        &[1, 2, 5],    // right
        &[3, 0, 4],    // left
    ];
    polyhedron(&corners, &cycles, tols)
}

/// The healer's degenerate-edge test is certified against the edge's own tolerance (#17738): on
/// a 0.1 block read with tolerances of 1e-6 (a record holds twice the zone: 5e-7), a ridge 4.5e-6
/// long is longer than its tolerance (5e-7 as read, 1e-6 once the healer has set the body's from
/// its size class), so it is a real edge and the healed body is the record's. The sampled test
/// read the context's approximation tolerance (5e-6), called the ridge degenerate and squeezed it
/// into one end, which left the four edges at the other 4.5e-6 off their vertex.
#[test]
fn the_healer_keeps_an_edge_longer_than_its_tolerance() {
    let tols = Tols {
        body: 1e-6,
        edge: 1e-6,
        vertex: 1e-6,
    };
    let rec = ridge_block(0.1, 4.5e-6, tols);
    let (trusted, _) = Body::from_record(&rec, true).unwrap();
    assert_eq!(failed(&trusted), [0u32; 0]);
    // an untrusted record is healed as it is built; its order is known only when the healer
    // left its topology as it was
    let (healed, _) = Body::from_record(&rec, false).unwrap();
    assert_eq!(healed.counts().unwrap(), [5, 9, 6]);
    assert_eq!(failed(&healed), [0u32; 0]);
    // the healer sets the body's tolerance from its size class; no edge or vertex was grown
    // past it to cover a squeeze
    let (after, _) = healed.to_record().unwrap();
    assert!(
        after.edges.iter().all(|e| e.tolerance <= after.tolerance)
            && after
                .vertices
                .iter()
                .all(|v| v.tolerance <= after.tolerance),
        "{after:?}"
    );
}

/// The hair step's riser end edges, `step` long, as the healer's edge cache lists them as
/// degenerate, and the B-rep with its record order.
fn degenerate_riser_ends(
    k: &mut solidcore::Kernel,
    step: f64,
) -> (
    solidcore::topology::Brep,
    solidcore::heal::heal_data::p2::HealData<solidcore::EntityRef>,
) {
    use solidcore::heal::face_props::HealerOpType;
    use solidcore::heal::heal_data::p2::HealData;
    use solidcore::topology::brep::p1;
    let (mut b, _) =
        solidcore_convert::brep::to_kernel(k, &hair_step_box(step, TOLS), true).unwrap();
    let (vs, es, fs) = (
        p1::vertices(&b, None).unwrap(),
        p1::edges(&b, None).unwrap(),
        p1::faces(&b, None).unwrap(),
    );
    assert_eq!((fs.len(), es.len(), vs.len()), (8, 18, 12));
    let mut h = HealData::<solidcore::EntityRef>::with_targets(&vs, &es, &fs);
    h.cache_edge_props(k, &mut b, HealerOpType::CacheEdgeprops)
        .unwrap();
    (b, h)
}

/// The healer's degenerate-edge step on the hair step (#17738), whose edges' tolerance is 5e-4
/// (half the record's 1e-3). The riser's two end edges, 3e-4 long, lie within that tolerance of
/// their midpoints (the certified bound), so the cache lists them, though the sampled test read
/// only the context's approximation tolerance (5e-6) and listed none. Each is squeezed into its
/// midpoint and the four edges that met its vertices are re-ended there: every edge's curve ends
/// at its vertices, not at the vertex removed, and no tolerance grows. End edges 7.5e-4 long, a
/// half longer than their tolerance, are real edges, though they too lie within it of their
/// midpoints: the cache lists none.
#[test]
fn the_healer_squeezes_an_edge_within_its_tolerance_and_re_ends_its_neighbours() {
    use solidcore::heal::face_props::HealerOpType;
    use solidcore::topology::{brep::p1, edge, vertex};
    let mut k = solidcore::Kernel::default();
    let (_, long) = degenerate_riser_ends(&mut k, 7.5e-4);
    assert!(long.bad_edge_props_degen_edges.prob_array.is_empty());

    let (mut b, mut h) = degenerate_riser_ends(&mut k, 3e-4);
    assert_eq!(h.bad_edge_props_degen_edges.prob_array.len(), 2);
    let tol_of = |b: &solidcore::topology::Brep| {
        (
            p1::edges(b, None)
                .unwrap()
                .into_iter()
                .map(|e| (e, edge::tolerance(b, e).unwrap()))
                .collect::<HashMap<_, _>>(),
            p1::vertices(b, None)
                .unwrap()
                .into_iter()
                .map(|v| (v, vertex::tolerance(b, v).unwrap()))
                .collect::<HashMap<_, _>>(),
        )
    };
    let (edge_tol, vertex_tol) = tol_of(&b);
    assert!(
        edge_tol.values().all(|&t| (t - 5e-4).abs() <= 1e-15),
        "{edge_tol:?}"
    );
    h.fix_degen_edges(&mut k, &mut b, HealerOpType::FixDegenEdges)
        .unwrap();
    let (vs, es) = (
        p1::vertices(&b, None).unwrap(),
        p1::edges(&b, None).unwrap(),
    );
    assert_eq!((es.len(), vs.len()), (16, 10));
    // the survivors sit at the riser ends' midpoints
    for x in [0.0, 10.0] {
        let mid = solidcore::math::Point3::new(x, 5.0, 10.0 + 1.5e-4);
        assert!(
            vs.iter()
                .any(|&v| vertex::point(&b, v).unwrap().distance(mid) <= 1e-12),
            "no vertex at {mid:?}"
        );
    }
    for &e in &es {
        let (Some(s), Some(t)) = edge::start_end_vertices(&b, e).unwrap() else {
            panic!("{e:?} without its vertices")
        };
        let c = edge::curve(&b, e).unwrap().unwrap();
        let iv = edge::interval(&b, e).unwrap();
        for (at, v) in [(iv.min(), s), (iv.max(), t)] {
            let gap = c
                .evaluate_point(&k, at)
                .unwrap()
                .distance(vertex::point(&b, v).unwrap());
            assert!(gap <= 1e-12, "{e:?} ends {gap} off its vertex");
        }
    }
    // every edge and vertex kept has the tolerance it was read with, or less
    let (edge_after, vertex_after) = tol_of(&b);
    for (e, t) in edge_after {
        assert!(t <= edge_tol[&e], "{e:?}: {t} from {}", edge_tol[&e]);
    }
    for (v, t) in vertex_after {
        assert!(t <= vertex_tol[&v], "{v:?}: {t} from {}", vertex_tol[&v]);
    }
}

/// The check names the edge each failed test is about, so a body's bad edge can be found (#22929):
/// each line of the zero-length spline span's three failures ends with the kernel edge's index.
#[test]
fn the_check_names_the_edge_of_each_failed_test() {
    let rec = box_with_a_collapsed_spline_span(TOLS);
    let bad = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Spline { .. }))
        .unwrap();
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert_eq!(report.failed_tests(), [15, 15, 15]);
    let named = format!("[edge {}]", order.edges[bad].index());
    for line in report.text.lines() {
        assert!(line.ends_with(&named), "{line}");
    }
}

fn box_corners(w: f64, d: f64, h: f64) -> [[f64; 3]; 8] {
    [
        [0.0, 0.0, 0.0],
        [w, 0.0, 0.0],
        [w, d, 0.0],
        [0.0, d, 0.0],
        [0.0, 0.0, h],
        [w, 0.0, h],
        [w, d, h],
        [0.0, d, h],
    ]
}

const BOX_CYCLES: &[&[usize]] = &[
    &[0, 3, 2, 1],
    &[4, 5, 6, 7],
    &[0, 1, 5, 4],
    &[1, 2, 6, 5],
    &[2, 3, 7, 6],
    &[3, 0, 4, 7],
];

fn bad_gap_failed(body: &Body) -> Vec<String> {
    body.check(CheckLevel::All)
        .unwrap()
        .text
        .lines()
        .filter(|l| l.contains("SmBrep::Test #"))
        .map(str::to_string)
        .collect()
}

#[test]
fn repair_bad_gaps_covers_lifted_edge_to_zero_failures() {
    let mut rec = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-5,
            edge: 1e-5,
            vertex: 1e-5,
        },
    );
    // Lift edge 0 (between corners 0 and 3) by 3e-4 mm off z=0 and x=0 faces so Test #4 and #0/#2 fail.
    let Curve::Line { start, end } = &mut rec.edges[0].curve else {
        panic!("expected line")
    };
    start[2] += 3.0e-4;
    end[2] += 3.0e-4;

    let (body, order) = Body::from_record(&rec, true).unwrap();
    assert!(
        !bad_gap_failed(&body).is_empty(),
        "expected Bad Gap failures"
    );
    let before_vol = body.volume(1e-6).unwrap();

    let (repaired, report) = solidcore_ops::heal::repair_bad_gaps(&body, &order, 0.2).unwrap();
    let healed = repaired.expect("expected repaired body");
    assert!(report.kept);
    assert!(report.grown_edges >= 1);
    assert!(report.after.as_ref().unwrap().is_valid(), "{report:?}");
    let after_vol = healed.body.volume(1e-6).unwrap();
    assert!(
        (after_vol - before_vol).abs() < 1e-3,
        "{after_vol} vs {before_vol}"
    );
}

#[test]
fn repair_bad_gaps_recenters_displaced_vertex_and_covers_spread_ends() {
    // 1. Displaced vertex -> re-centered cleanly.
    let mut rec = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-5,
            edge: 1e-5,
            vertex: 1e-5,
        },
    );
    // 0.015 mm fails `Body::check` on main and after #19593, and stays within `max_gap = 0.2` mm.
    rec.vertices[0].point[0] += 1.5e-2;
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let (repaired, report) = solidcore_ops::heal::repair_bad_gaps(&body, &order, 0.2).unwrap();
    assert!(repaired.is_some(), "{report:?}");
    assert!(report.kept && report.moved_vertices >= 1);
    assert!(report.after.as_ref().unwrap().is_valid(), "{report:?}");

    // 2. Spread edge ends at a vertex (cannot collapse to zero by moving alone) -> vertex tolerance grown.
    let mut rec2 = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-5,
            edge: 1e-5,
            vertex: 1e-5,
        },
    );
    let mut moved_curve = false;
    for e in &mut rec2.edges {
        if e.vertices[0] == 0 {
            if let Curve::Line { start, .. } = &mut e.curve {
                start[0] += 2.0e-4;
                moved_curve = true;
                break;
            }
        } else if e.vertices[1] == 0 {
            if let Curve::Line { end, .. } = &mut e.curve {
                end[0] += 2.0e-4;
                moved_curve = true;
                break;
            }
        }
    }
    assert!(moved_curve);
    let (body2, order2) = Body::from_record(&rec2, true).unwrap();
    let (repaired2, report2) = solidcore_ops::heal::repair_bad_gaps(&body2, &order2, 0.2).unwrap();
    assert!(repaired2.is_some());
    assert!(report2.kept && report2.grown_vertices >= 1);
    assert!(report2.after.as_ref().unwrap().is_valid(), "{report2:?}");
}

#[test]
fn repair_bad_gaps_refuses_excessive_short_edge_or_reaching_gaps() {
    // 1. Gap > max_gap
    let mut rec_over = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-3,
            edge: 1e-3,
            vertex: 1e-3,
        },
    );
    if let Curve::Line { start, end } = &mut rec_over.edges[0].curve {
        start[2] += 0.35;
        end[2] += 0.35;
    }
    let (body_over, order_over) = Body::from_record(&rec_over, true).unwrap();
    let (res_over, rep_over) =
        solidcore_ops::heal::repair_bad_gaps(&body_over, &order_over, 0.2).unwrap();
    assert!(res_over.is_none());
    assert!(
        !rep_over.kept
            && rep_over
                .refused
                .iter()
                .any(|r| r.contains("could not be certified within repair limit")),
        "{rep_over:?}"
    );

    // 2. Exceeds 1000x ratio limit (body = 1e-6 -> edge limit = 1e-3, gap = 2e-3)
    let mut rec_ratio = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-6,
            edge: 1e-6,
            vertex: 1e-6,
        },
    );
    if let Curve::Line { start, end } = &mut rec_ratio.edges[0].curve {
        start[2] += 2.0e-3;
        end[2] += 2.0e-3;
    }
    let (body_ratio, order_ratio) = Body::from_record(&rec_ratio, true).unwrap();
    let (res_ratio, rep_ratio) =
        solidcore_ops::heal::repair_bad_gaps(&body_ratio, &order_ratio, 0.2).unwrap();
    assert!(res_ratio.is_none());
    assert!(!rep_ratio.kept && rep_ratio.refused.iter().any(|r| r.contains("ratio limit")));

    // 3. Thin plate where edge tube reaches opposite face (`z=6e-4` is `4e-4` from `z=1e-3` top face)
    let mut rec_thin = polyhedron(
        &box_corners(10.0, 10.0, 1.0e-3),
        BOX_CYCLES,
        Tols {
            body: 1e-5,
            edge: 1e-5,
            vertex: 1e-5,
        },
    );
    if let Curve::Line { start, end } = &mut rec_thin.edges[0].curve {
        start[2] += 6.0e-4;
        end[2] += 6.0e-4;
    }
    let (body_thin, order_thin) = Body::from_record(&rec_thin, true).unwrap();
    let (res_thin, rep_thin) =
        solidcore_ops::heal::repair_bad_gaps(&body_thin, &order_thin, 0.2).unwrap();
    assert!(res_thin.is_none());
    assert!(
        !rep_thin.kept
            && rep_thin
                .refused
                .iter()
                .any(|r| r.contains("non-incident topology"))
    );

    // 4. Short vertical edge whose length (1.5e-4) < needed tolerance (2e-4) -> ExceedsEdgeLength
    let mut rec_short = polyhedron(
        &box_corners(10.0, 10.0, 1.5e-4),
        BOX_CYCLES,
        Tols {
            body: 1e-4,
            edge: 1e-4,
            vertex: 1e-4,
        },
    );
    let v_edge = rec_short
        .edges
        .iter_mut()
        .find(|e| match e.curve {
            Curve::Line { start, end } => (start[2] - end[2]).abs() > 1.0e-5,
            _ => false,
        })
        .expect("vertical edge");
    if let Curve::Line { start, end } = &mut v_edge.curve {
        start[0] -= 2.0e-4;
        end[0] -= 2.0e-4;
    }
    let (body_short, order_short) = Body::from_record(&rec_short, true).unwrap();
    let (res_short, rep_short) =
        solidcore_ops::heal::repair_bad_gaps(&body_short, &order_short, 0.2).unwrap();
    assert!(res_short.is_none());
    assert!(
        !rep_short.kept && rep_short.refused.iter().any(|r| r.contains("edge length")),
        "{rep_short:?}"
    );

    // 5. Clean body untouched
    let rec_clean = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-5,
            edge: 1e-5,
            vertex: 1e-5,
        },
    );
    let (body_clean, order_clean) = Body::from_record(&rec_clean, true).unwrap();
    let (res_clean, rep_clean) =
        solidcore_ops::heal::repair_bad_gaps(&body_clean, &order_clean, 0.2).unwrap();
    assert!(res_clean.is_none() && !rep_clean.kept);
}

#[test]
fn repair_bad_gaps_returns_cancelled_when_stopped() {
    let mut rec = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-5,
            edge: 1e-5,
            vertex: 1e-5,
        },
    );
    rec.vertices[0].point[0] += 3.0e-4;
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    let res = solidcore_ops::cancel::within(&token, || {
        solidcore_ops::heal::repair_bad_gaps(&body, &order, 0.2)
    });
    assert!(matches!(res, Err(solidcore_ops::Error::Cancelled)));
}

#[test]
fn repair_bad_gaps_rejects_invalid_face_order() {
    let rec = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-5,
            edge: 1e-5,
            vertex: 1e-5,
        },
    );
    let (body, mut order) = Body::from_record(&rec, true).unwrap();

    // Missing face
    let mut partial = order.clone();
    partial.faces.pop();
    assert!(matches!(
        solidcore_ops::heal::repair_bad_gaps(&body, &partial, 0.2),
        Err(solidcore_ops::Error::Argument)
    ));

    // Duplicate face (even if length matches or differs)
    let mut dup = order.clone();
    dup.faces[1] = dup.faces[0];
    assert!(matches!(
        solidcore_ops::heal::repair_bad_gaps(&body, &dup, 0.2),
        Err(solidcore_ops::Error::Argument)
    ));

    // Out-of-range / non-existent face id
    order.faces[0] = solidcore::topology::FaceId::from_index(999);
    assert!(matches!(
        solidcore_ops::heal::repair_bad_gaps(&body, &order, 0.2),
        Err(solidcore_ops::Error::Argument)
    ));
}
#[test]
fn heal_tolerance_defects_keeps_good_squeezes_when_another_edge_is_refused() {
    // 1. Early geometric proof refusal on left riser keeps right riser squeeze.
    let mut rec = hair_step_box(3e-4, TOLS);
    for v in &mut rec.vertices {
        if v.point[0].abs() < 1e-9 && (v.point[1] - 5.0).abs() < 1e-9 {
            v.tolerance = 1e-5;
        }
    }
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let v0 = body.volume(1e-12).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    let healed = healed.expect("one valid short edge should still be kept");
    assert!(report.kept, "{report:?}");
    assert_eq!(report.squeezed_edges, 1, "{report:?}");
    assert_eq!(report.re_ended_edges, 4, "{report:?}");
    assert!(!report.refused.is_empty(), "{report:?}");
    let before = report.before.as_ref().unwrap();
    let after = report.after.as_ref().unwrap();
    assert!(after.failures < before.failures, "{report:?}");

    let (before_rec, _) = body.to_record().unwrap();
    let (after_rec, _) = healed.body.to_record().unwrap();
    assert!(
        report.largest_bound > 0.0 && report.largest_bound <= TOLS.edge,
        "{report:?}"
    );
    no_tolerance_grew(&before_rec, &after_rec, report.largest_bound);

    let v1 = healed.body.volume(1e-12).unwrap();
    assert!((v1 - v0).abs() <= 1.0, "volume drifted: {v0} -> {v1}");

    // 2. Late rollback inside `try_certified_edit`: left riser passes `certified_neighbours`
    // geometric proofs (same TOLS on all left-riser vertices/neighbours) but fails local check
    // because the re-ended top edge crosses a valid blind pocket opening on the `x = 0` face.
    // Right riser squeeze is still kept and the rejected left neighbourhood remains unchanged.
    let step = 8e-4;
    let h = 10.0 + step;
    let tols_late = Tols {
        body: 1e-5,
        edge: 2e-3,
        vertex: 2e-3,
    };
    let corners = [
        [0.0, 0.0, 0.0],   // 0
        [10.0, 0.0, 0.0],  // 1
        [10.0, 10.0, 0.0], // 2
        [0.0, 10.0, 0.0],  // 3
        [0.0, 0.0, 10.0],  // 4
        [10.0, 0.0, 10.0], // 5
        [10.0, 5.0, 10.0], // 6
        [0.0, 5.0, 10.0],  // 7
        [0.0, 5.0, h],     // 8
        [10.0, 5.0, h],    // 9
        [10.0, 10.0, h],   // 10
        [0.0, 10.0, h],    // 11
        // Pocket corners on x = 0 (12..=15) and back wall x = 5 (16..=19):
        [0.0, 5.5, 10.00045], // 12
        [0.0, 5.5, 10.00060], // 13
        [0.0, 7.5, 10.00060], // 14
        [0.0, 7.5, 10.00045], // 15
        [5.0, 5.5, 10.00045], // 16
        [5.0, 5.5, 10.00060], // 17
        [5.0, 7.5, 10.00060], // 18
        [5.0, 7.5, 10.00045], // 19
    ];
    let cycles13: [&[usize]; 13] = [
        &[0, 3, 2, 1],        // 0: bottom
        &[4, 5, 6, 7],        // 1: front top
        &[7, 6, 9, 8],        // 2: riser
        &[8, 9, 10, 11],      // 3: back top
        &[0, 1, 5, 4],        // 4: front
        &[2, 3, 11, 10],      // 5: back
        &[1, 2, 10, 9, 6, 5], // 6: right
        &[16, 17, 18, 19],    // 7: pocket back wall
        &[12, 13, 17, 16],    // 8: pocket front wall
        &[13, 14, 18, 17],    // 9: pocket ceiling
        &[14, 15, 19, 18],    // 10: pocket back side
        &[15, 12, 16, 19],    // 11: pocket floor (+z)
        &[0, 4, 7, 8, 11, 3], // 12: left (last so inner pocket edges are already canonical)
    ];
    let mut rec_late = polyhedron(&corners, &cycles13, tols_late);
    // Wire the pocket opening CW cycle (15 -> 14 -> 13 -> 12) as inner loop 1 on left face 12.
    let left_fi = 12usize;
    let surface_left = rec_late.faces[left_fi].surface.clone();
    let Surface::Plane {
        origin,
        u_axis,
        v_axis,
    } = surface_left
    else {
        unreachable!()
    };
    let uv_left = |p: [f64; 3]| {
        let d = sub(p, origin);
        [dot(d, u_axis), dot(d, v_axis)]
    };
    let pocket_open = [15usize, 14, 13, 12];
    let mut inner_edges = Vec::new();
    for k in 0..4 {
        let (a, b) = (corners[pocket_open[k]], corners[pocket_open[(k + 1) % 4]]);
        let (ei, edge) = rec_late
            .edges
            .iter()
            .enumerate()
            .find(|(_, e)| {
                matches!(e.curve, Curve::Line { start, end }
                    if (start == a && end == b) || (start == b && end == a))
            })
            .expect("pocket opening edge");
        let Curve::Line { start, end } = edge.curve else {
            unreachable!()
        };
        let forward = start == a && end == b;
        inner_edges.push(OrientedEdge {
            edge: ei as u32,
            forward,
            pcurve: Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![uv_left(start), uv_left(end)],
            }
            .into(),
        });
    }
    rec_late.faces[left_fi]
        .loops
        .push(Loop::Edges { edges: inner_edges });
    // Register pocket opening loop 1 edgeuses on each edge and tighten pocket edge tols.
    for k in 0..4 {
        let oe = match &rec_late.faces[left_fi].loops[1] {
            Loop::Edges { edges } => &edges[k],
            Loop::Vertex { .. } => unreachable!(),
        };
        rec_late.edges[oe.edge as usize].uses.push(EdgeUseRef {
            face: left_fi as u32,
            r#loop: 1,
            position: k as u32,
            upper: !oe.forward,
        });
    }
    for v in &mut rec_late.vertices {
        if (v.point[1] - 5.5).abs() < 1e-9 || (v.point[1] - 7.5).abs() < 1e-9 {
            v.tolerance = 1e-5;
        }
    }
    for e in &mut rec_late.edges {
        let Curve::Line { start, end } = e.curve else {
            continue;
        };
        if (start[1] - 5.5).abs() < 1e-9
            || (start[1] - 7.5).abs() < 1e-9
            || (end[1] - 5.5).abs() < 1e-9
            || (end[1] - 7.5).abs() < 1e-9
        {
            e.tolerance = 1e-5;
        }
    }
    let (body_late, order_late) = Body::from_record(&rec_late, true).unwrap();
    let (healed_late, report_late) =
        solidcore_ops::heal::heal_tolerance_defects(&body_late, &order_late).unwrap();
    let healed_late = healed_late.expect("right riser squeeze should still be kept");
    assert!(report_late.kept, "{report_late:?}");
    assert_eq!(report_late.squeezed_edges, 1, "{report_late:?}");
    assert!(
        report_late
            .refused
            .iter()
            .any(|r| r.contains("the edit would fail an additional check")
                || r.contains("remaking a trim after the edit")),
        "expected late CheckRegressed/TrimFailed refusal in report, got: {:?}",
        report_late.refused
    );
    let (after_late_rec, _) = healed_late.body.to_record().unwrap();
    // Both original left-riser endpoints must still exist untouched after rollback.
    assert!(after_late_rec
        .vertices
        .iter()
        .any(|v| v.point == [0.0, 5.0, 10.0]));
    assert!(after_late_rec
        .vertices
        .iter()
        .any(|v| v.point == [0.0, 5.0, h]));
    no_tolerance_grew(&rec_late, &after_late_rec, report_late.largest_bound);
}

#[test]
fn heal_curve_cusps_rebuilds_2d_uv_trim_spike_on_box_and_pole_surface() {
    // 1. Box face whose 2D UV trim has an interior hairpin spike failing SmBSplineCurve::Test #13.
    let tols = Tols {
        body: 1e-4,
        edge: 5e-3,
        vertex: 5e-3,
    };
    let mut rec = polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, tols);
    // Find bottom-front edge (0,0,0) -> (10,0,0) and replace its pcurve on the z=0 face with
    // a cubic spline that travels from (0,0) to (10,0) but has a narrow hairpin spike at u=5.
    let ei = rec
        .edges
        .iter()
        .position(|e| {
            matches!(e.curve, Curve::Line { start, end }
                if (start == [0.0, 0.0, 0.0] && end == [10.0, 0.0, 0.0])
                || (start == [10.0, 0.0, 0.0] && end == [0.0, 0.0, 0.0]))
        })
        .expect("bottom-front edge") as u32;
    let e_pts = match rec.edges[ei as usize].curve {
        Curve::Line { start, end } => [start, end],
        _ => unreachable!(),
    };
    let forward_line = e_pts[0][0] < e_pts[1][0];
    rec.edges[ei as usize].interval = [0.0, 1.0];
    rec.edges[ei as usize].curve = Curve::Line {
        start: e_pts[0],
        end: e_pts[1],
    };

    // Build a clamped cubic spline in 2D UV along [0, 10] x {0} on z=0 plane (u = x, v = y, or negated)
    // matching the edge parameterization t in [0, 1], with a narrow 3-point hairpin spike around t = 0.5.
    for face in &mut rec.faces {
        if let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = &face.surface
        {
            let normal = cross(*u_axis, *v_axis);
            if normal[2].abs() > 0.9 && origin[2].abs() < 1e-9 {
                let project_uv = |p: [f64; 3]| -> [f64; 2] {
                    let d = sub(p, *origin);
                    [dot(d, *u_axis), dot(d, *v_axis)]
                };
                let uv0 = project_uv(e_pts[0]);
                let uv1 = project_uv(e_pts[1]);
                let lerp = |t: f64| {
                    [
                        uv0[0] + t * (uv1[0] - uv0[0]),
                        uv0[1] + t * (uv1[1] - uv0[1]),
                    ]
                };
                let n = [-(uv1[1] - uv0[1]) / 10.0, (uv1[0] - uv0[0]) / 10.0];
                let offset = |t: f64, s: f64| {
                    let b = lerp(t);
                    [b[0] + s * n[0], b[1] + s * n[1]]
                };
                let _ = forward_line;
                let knots = vec![
                    0.0, 0.0, 0.0, 0.0, 0.25, 0.4999, 0.49998, 0.5, 0.50002, 0.5001, 0.75, 1.0,
                    1.0, 1.0, 1.0,
                ];
                let pts = vec![
                    lerp(0.0),
                    lerp(0.08),
                    lerp(0.20),
                    lerp(0.35),
                    offset(0.4999, 0.0),
                    offset(0.5, 2e-3),
                    offset(0.5001, 0.0),
                    lerp(0.65),
                    lerp(0.80),
                    lerp(0.92),
                    lerp(1.0),
                ];
                for l in &mut face.loops {
                    if let Loop::Edges { edges } = l {
                        for oe in edges {
                            if oe.edge == ei {
                                oe.pcurve = Curve2::Spline {
                                    knots: knots.clone(),
                                    points: pts.clone(),
                                }
                                .into();
                            }
                        }
                    }
                }
            }
        }
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before_chk = body.check(CheckLevel::All).unwrap();
    assert!(
        before_chk.text.contains("Test #13"),
        "expected Test #13 failure before heal, got:\n{}",
        before_chk.text
    );
    let (healed_opt, report) = solidcore_ops::heal::heal_curve_cusps(&body, &order).unwrap();
    assert!(report.kept, "expected heal kept: {report:?}");
    assert!(report.healed_trims >= 1, "{report:?}");
    let healed = healed_opt.unwrap();
    let after_chk = healed.body.check(CheckLevel::All).unwrap();
    assert_eq!(after_chk.failures, 0, "after:\n{}", after_chk.text);
    let (after_rec, _) = healed.body.to_record().unwrap();
    no_tolerance_grew(&rec, &after_rec, 0.0);
}

#[test]
fn heal_curve_cusps_heals_2d_uv_trim_near_collapsed_pole_without_dog_leg() {
    // Open single-face B-spline surface with a collapsed pole at v = -1.0 (all u points identical),
    // trimmed by a 3-edge loop where the slanted curved edge passes near the pole and its 2D
    // pcurve carries a spurious UV spike. Checks that healing clears Test #13 without introducing
    // SmEdgeuse::Test #20 (dog-leg near pole) or raising tolerances.
    let mut ctrl = Vec::new();
    for ui in 0..4 {
        let u = f64::from(ui) / 3.0;
        let angle = u * 0.4;
        let row = vec![
            [0.0, 0.0, 0.0], // collapsed pole at v = -1.0
            [0.3 * angle.sin(), 0.3 * angle.cos(), 0.05],
            [1.0 * angle.sin(), 1.0 * angle.cos(), 0.1],
            [2.0 * angle.sin(), 2.0 * angle.cos(), 0.1],
        ];
        ctrl.push(row);
    }
    let u_knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let v_knots = vec![-1.0, -1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 0.0];
    let surf = Surface::Spline {
        u_knots: u_knots.clone(),
        v_knots: v_knots.clone(),
        points: ctrl.clone(),
    };
    let eval_s =
        |u: f64, v: f64| solidcore_ops::pcurve::surface_points(&surf, &[[u, v]]).unwrap()[0];
    let p_pole = eval_s(0.0, -1.0);
    let p_u0_v0 = eval_s(0.0, 0.0);
    let p_u1_v0 = eval_s(1.0, 0.0);

    // Build edge 2 as the exact u = 0 iso-curve from (0, 0) down to (0, -1) (CCW with e0, e1).
    let e2_knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let e2_pts: Vec<[f64; 3]> = (0..4).rev().map(|j| ctrl[0][j]).collect();
    let e2_curve = Curve::Spline {
        knots: e2_knots,
        points: e2_pts,
    };

    // Edge 2 pcurve matches t in [0, 1] -> (0.0, -t) except for a sharp hairpin
    // spike at t = 0.5 shooting out in u (C2 interior knots, triggering Test #13).
    let pc2_knots = vec![
        0.0, 0.0, 0.0, 0.0, 0.25, 0.4999, 0.49998, 0.5, 0.50002, 0.5001, 0.75, 1.0, 1.0, 1.0, 1.0,
    ];
    let base_uv = |t: f64| -> [f64; 2] { [0.0, -t] };
    let spike_uv = |t: f64, du: f64| -> [f64; 2] {
        let [u, v] = base_uv(t);
        [u + du, v]
    };
    let pc2_pts = vec![
        base_uv(0.0),
        base_uv(0.08),
        base_uv(0.20),
        base_uv(0.35),
        spike_uv(0.4999, 0.0),
        spike_uv(0.5, 0.03),
        spike_uv(0.5001, 0.0),
        base_uv(0.65),
        base_uv(0.80),
        base_uv(0.92),
        base_uv(1.0),
    ];

    // Edge 0: u = 1, v from -1 (pole) up to 0
    let e0_pts: Vec<[f64; 3]> = (0..4).map(|j| ctrl[3][j]).collect();
    // Edge 1: v = 0, u from 1 down to 0
    let e1_pts: Vec<[f64; 3]> = (0..4).rev().map(|i| ctrl[i][3]).collect();

    let rec = Record {
        version: solidcore_record::brep::VERSION,
        tolerance: 1e-4,
        vertices: vec![
            Vertex {
                point: p_pole,
                tolerance: 1e-3,
            },
            Vertex {
                point: p_u1_v0,
                tolerance: 1e-3,
            },
            Vertex {
                point: p_u0_v0,
                tolerance: 1e-3,
            },
        ],
        edges: vec![
            Edge {
                nurbs: None,
                curve: Curve::Spline {
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    points: e0_pts,
                },
                interval: [0.0, 1.0],
                vertices: [0, 1],
                tolerance: 5e-3,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                }],
            },
            Edge {
                nurbs: None,
                curve: Curve::Spline {
                    knots: u_knots,
                    points: e1_pts,
                },
                interval: [0.0, 1.0],
                vertices: [1, 2],
                tolerance: 5e-3,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 1,
                    upper: false,
                }],
            },
            Edge {
                nurbs: None,
                curve: e2_curve,
                interval: [0.0, 1.0],
                vertices: [2, 0],
                tolerance: 5e-3,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 2,
                    upper: false,
                }],
            },
        ],
        faces: vec![Face {
            nurbs: None,
            surface: surf,
            domain: [[0.0, 1.0], [-1.0, 0.0]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: Curve2::Spline {
                            knots: vec![0.0, 0.0, 1.0, 1.0],
                            points: vec![[1.0, -1.0], [1.0, 0.0]],
                        }
                        .into(),
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: Curve2::Spline {
                            knots: vec![0.0, 0.0, 1.0, 1.0],
                            points: vec![[1.0, 0.0], [0.0, 0.0]],
                        }
                        .into(),
                    },
                    OrientedEdge {
                        edge: 2,
                        forward: true,
                        pcurve: Curve2::Spline {
                            knots: pc2_knots,
                            points: pc2_pts,
                        }
                        .into(),
                    },
                ],
            }],
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: Vec::new(),
        }],
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
    };

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before_chk = body.check(CheckLevel::All).unwrap();
    assert!(
        before_chk.text.contains("Test #13"),
        "expected Test #13 before heal, got:\n{}",
        before_chk.text
    );
    let (healed_opt, report) = solidcore_ops::heal::heal_curve_cusps(&body, &order).unwrap();
    assert!(report.kept, "expected pole trim heal kept: {report:?}");
    let healed = healed_opt.unwrap();
    let after_chk = healed.body.check(CheckLevel::All).unwrap();
    assert_eq!(after_chk.failures, 0, "after:\n{}", after_chk.text);
    let (after_rec, _) = healed.body.to_record().unwrap();
    no_tolerance_grew(&rec, &after_rec, 0.0);
}

#[test]
fn heal_curve_cusps_heals_3d_cusp_and_refuses_out_of_tolerance_cusp() {
    let tols = Tols {
        body: 1e-4,
        edge: 5e-3,
        vertex: 5e-3,
    };
    let make_box_with_3d_cusp = |amplitude: f64, box_tols: Tols| -> Record {
        let mut rec = polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, box_tols);
        let ei = rec
            .edges
            .iter()
            .position(|e| {
                matches!(e.curve, Curve::Line { start, end }
                    if (start == [0.0, 0.0, 0.0] && end == [10.0, 0.0, 0.0])
                    || (start == [10.0, 0.0, 0.0] && end == [0.0, 0.0, 0.0]))
            })
            .expect("bottom-front edge") as u32;
        let Curve::Line { start: a, end: b } = rec.edges[ei as usize].curve else {
            unreachable!()
        };
        let lerp = |t: f64| {
            [
                a[0] + t * (b[0] - a[0]),
                a[1] + t * (b[1] - a[1]),
                a[2] + t * (b[2] - a[2]),
            ]
        };
        let bump = |t: f64, dz: f64| {
            let p = lerp(t);
            [p[0], p[1], p[2] + dz]
        };
        let knots = vec![
            0.0, 0.0, 0.0, 0.0, 0.25, 0.4999, 0.49995, 0.5, 0.50005, 0.5001, 0.75, 1.0, 1.0, 1.0,
            1.0,
        ];
        let pts = vec![
            lerp(0.0),
            lerp(0.08),
            lerp(0.20),
            lerp(0.35),
            bump(0.4999, 0.3 * amplitude),
            bump(0.5, amplitude),
            bump(0.5001, 0.3 * amplitude),
            lerp(0.65),
            lerp(0.80),
            lerp(0.92),
            lerp(1.0),
        ];
        rec.edges[ei as usize].interval = [0.0, 1.0];
        rec.edges[ei as usize].curve = Curve::Spline { knots, points: pts };
        for face in &mut rec.faces {
            if let Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } = &face.surface
            {
                let uv = |p: [f64; 3]| -> [f64; 2] {
                    let d = sub(p, *origin);
                    [dot(d, *u_axis), dot(d, *v_axis)]
                };
                for l in &mut face.loops {
                    if let Loop::Edges { edges } = l {
                        for oe in edges {
                            if oe.edge == ei {
                                oe.pcurve = Curve2::Spline {
                                    knots: vec![0.0, 0.0, 1.0, 1.0],
                                    points: vec![uv(a), uv(b)],
                                }
                                .into();
                            }
                        }
                    }
                }
            }
        }
        rec
    };

    // 1. 3D cusp amplitude 1.5e-3 (< 0.5 * edge_tol = 2.5e-3): split/refit heals to 0 failures.
    let rec_heal = make_box_with_3d_cusp(1.5e-3, tols);
    let (body_heal, order_heal) = Body::from_record(&rec_heal, true).unwrap();
    let before_chk = body_heal.check(CheckLevel::All).unwrap();
    assert!(
        before_chk.text.contains("Test #14"),
        "expected Test #14 before heal, got:\n{}",
        before_chk.text
    );
    let (healed_opt, report) =
        solidcore_ops::heal::heal_curve_cusps(&body_heal, &order_heal).unwrap();
    assert!(report.kept, "expected 3D cusp heal kept: {report:?}");
    let healed = healed_opt.unwrap();
    let after_chk = healed.body.check(CheckLevel::All).unwrap();
    assert_eq!(after_chk.failures, 0, "after:\n{}", after_chk.text);
    let (after_rec, _) = healed.body.to_record().unwrap();
    no_tolerance_grew(&rec_heal, &after_rec, 0.0);

    // 2. Excess curve domain outside edge interval failing #14 is trimmed exactly without altering edge geometry.
    let mut rec_trim = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1e-4,
            edge: 1e-3,
            vertex: 1e-3,
        },
    );
    let ei_trim = rec_trim
        .edges
        .iter()
        .position(|e| {
            matches!(e.curve, Curve::Line { start, end }
                if (start == [0.0, 0.0, 0.0] && end == [10.0, 0.0, 0.0])
                || (start == [10.0, 0.0, 0.0] && end == [0.0, 0.0, 0.0]))
        })
        .expect("bottom-front edge") as u32;
    let Curve::Line { start: ta, end: tb } = rec_trim.edges[ei_trim as usize].curve else {
        unreachable!()
    };
    let dir_x = tb[0] - ta[0];
    let pt_at = |t: f64| [ta[0] + t * dir_x, ta[1], ta[2]];
    let knots_trim = vec![
        -0.5, -0.5, -0.5, -0.5, -0.251, -0.2501, -0.25, -0.2499, -0.249, 0.0, 0.0, 0.0, 1.0, 1.0,
        1.0, 1.0,
    ];
    let pts_trim = vec![
        pt_at(-0.5),
        pt_at(-0.4),
        pt_at(-0.3),
        [pt_at(-0.251)[0], 0.0, 0.0],
        [pt_at(-0.25)[0], 0.0, 0.02],
        [pt_at(-0.249)[0], 0.0, 0.0],
        pt_at(-0.1),
        pt_at(-0.02),
        ta,
        pt_at(1.0 / 3.0),
        pt_at(2.0 / 3.0),
        tb,
    ];
    // Verify knot count matches control point count (`13 + 3 + 1 = 17`)
    assert_eq!(knots_trim.len(), pts_trim.len() + 4);
    rec_trim.edges[ei_trim as usize].interval = [0.0, 1.0];
    rec_trim.edges[ei_trim as usize].curve = Curve::Spline {
        knots: knots_trim,
        points: pts_trim,
    };
    for face in &mut rec_trim.faces {
        if let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = &face.surface
        {
            let uv = |p: [f64; 3]| -> [f64; 2] {
                let d = sub(p, *origin);
                [dot(d, *u_axis), dot(d, *v_axis)]
            };
            for l in &mut face.loops {
                if let Loop::Edges { edges } = l {
                    for oe in edges {
                        if oe.edge == ei_trim {
                            oe.pcurve = Curve2::Spline {
                                knots: vec![0.0, 0.0, 1.0, 1.0],
                                points: vec![uv(ta), uv(tb)],
                            }
                            .into();
                        }
                    }
                }
            }
        }
    }
    let (body_trim, order_trim) = Body::from_record(&rec_trim, true).unwrap();
    let trim_before = body_trim.check(CheckLevel::All).unwrap();
    assert!(
        trim_before.text.contains("SmBSplineCurve::Test #14"),
        "expected Test #14 failure before interval trim heal, got: {}",
        trim_before.text
    );
    let (healed_trim, rep_trim) =
        solidcore_ops::heal::heal_curve_cusps(&body_trim, &order_trim).unwrap();
    assert!(rep_trim.kept && rep_trim.trimmed_edges >= 1, "{rep_trim:?}");
    let ht = healed_trim.unwrap();
    assert_eq!(ht.body.check(CheckLevel::All).unwrap().failures, 0);
    let (after_trim_rec, _) = ht.body.to_record().unwrap();
    let trimmed_edge = after_trim_rec
        .edges
        .iter()
        .find(|e| matches!(e.curve, Curve::Spline { .. }))
        .expect("repaired spline edge");
    if let Curve::Spline { knots, .. } = &trimmed_edge.curve {
        assert_eq!(
            (knots.first().copied(), knots.last().copied()),
            (Some(0.0), Some(1.0)),
            "expected trimmed spline domain [0.0, 1.0], got {knots:?}"
        );
    }
    no_tolerance_grew(&rec_trim, &after_trim_rec, 0.0);

    // 3. Large 3D spike amplitude 0.05 (>> edge_tol = 1e-4) -> safely refused, nothing changed.
    let small_tols = Tols {
        body: 1e-5,
        edge: 1e-4,
        vertex: 1e-4,
    };
    let rec_refuse = make_box_with_3d_cusp(0.05, small_tols);
    let (body_refuse, order_refuse) = Body::from_record(&rec_refuse, true).unwrap();
    let (refused_opt, rep_refuse) =
        solidcore_ops::heal::heal_curve_cusps(&body_refuse, &order_refuse).unwrap();
    assert!(refused_opt.is_none() && !rep_refuse.kept, "{rep_refuse:?}");

    // 4. Cancellation respected cleanly.
    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    let cancelled = solidcore_ops::cancel::within(&token, || {
        solidcore_ops::heal::heal_curve_cusps(&body_heal, &order_heal)
    });
    assert!(matches!(cancelled, Err(solidcore_ops::Error::Cancelled)));
}

/// A box with three edges that turn too sharply, one within its tolerance and two far past it. The
/// heal of what can be healed keeps the first and pays for the body's check to decide that. The heal
/// of every cusp gives nothing back, ends at the first edge it can't heal and leaves that check out,
/// as its caller would refuse the body with one cusp left anyway.
#[test]
fn heal_every_curve_cusp_gives_nothing_for_a_body_with_one_left() {
    let tols = Tols {
        body: 1e-4,
        edge: 5e-3,
        vertex: 5e-3,
    };
    let with_cusp = |mut rec: Record, ends: [[f64; 3]; 2], amplitude: f64| -> Record {
        let ei = rec
            .edges
            .iter()
            .position(|e| {
                matches!(e.curve, Curve::Line { start, end }
                    if [start, end] == ends || [end, start] == ends)
            })
            .expect("an edge of the box") as u32;
        let Curve::Line { start: a, end: b } = rec.edges[ei as usize].curve else {
            unreachable!()
        };
        let lerp = |t: f64| {
            [
                a[0] + t * (b[0] - a[0]),
                a[1] + t * (b[1] - a[1]),
                a[2] + t * (b[2] - a[2]),
            ]
        };
        let bump = |t: f64, dz: f64| {
            let p = lerp(t);
            [p[0], p[1], p[2] + dz]
        };
        let knots = vec![
            0.0, 0.0, 0.0, 0.0, 0.25, 0.4999, 0.49995, 0.5, 0.50005, 0.5001, 0.75, 1.0, 1.0, 1.0,
            1.0,
        ];
        let pts = vec![
            lerp(0.0),
            lerp(0.08),
            lerp(0.20),
            lerp(0.35),
            bump(0.4999, 0.3 * amplitude),
            bump(0.5, amplitude),
            bump(0.5001, 0.3 * amplitude),
            lerp(0.65),
            lerp(0.80),
            lerp(0.92),
            lerp(1.0),
        ];
        rec.edges[ei as usize].interval = [0.0, 1.0];
        rec.edges[ei as usize].curve = Curve::Spline { knots, points: pts };
        for face in &mut rec.faces {
            if let Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } = &face.surface
            {
                let uv = |p: [f64; 3]| -> [f64; 2] {
                    let d = sub(p, *origin);
                    [dot(d, *u_axis), dot(d, *v_axis)]
                };
                for l in &mut face.loops {
                    if let Loop::Edges { edges } = l {
                        for oe in edges {
                            if oe.edge == ei {
                                oe.pcurve = Curve2::Spline {
                                    knots: vec![0.0, 0.0, 1.0, 1.0],
                                    points: vec![uv(a), uv(b)],
                                }
                                .into();
                            }
                        }
                    }
                }
            }
        }
        rec
    };

    let front = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
    let back = [[0.0, 10.0, 0.0], [10.0, 10.0, 0.0]];
    let top = [[0.0, 10.0, 10.0], [10.0, 10.0, 10.0]];
    let one = with_cusp(
        polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, tols),
        front,
        1.5e-3,
    );
    let (body, order) = Body::from_record(&one, true).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_every_curve_cusp(&body, &order).unwrap();
    assert!(report.kept && report.refused.is_empty(), "{report:?}");
    let left = healed.unwrap().body.check(CheckLevel::All).unwrap();
    assert_eq!(left.failures, 0, "{}", left.text);

    let three = with_cusp(with_cusp(one, back, 0.05), top, 0.05);
    let (body, order) = Body::from_record(&three, true).unwrap();
    let (_, some) = solidcore_ops::heal::heal_curve_cusps(&body, &order).unwrap();
    assert!(
        some.split_edges + some.refit_edges > 0 && some.before.is_some(),
        "{some:?}"
    );
    assert_eq!(some.refused.len(), 2, "{some:?}");
    let (healed, report) = solidcore_ops::heal::heal_every_curve_cusp(&body, &order).unwrap();
    assert!(healed.is_none() && !report.kept, "{report:?}");
    assert!(report.before.is_none(), "{report:?}");
    assert_eq!(report.refused.len(), 1, "{report:?}");
}

#[test]
fn heal_curve_cusps_keeps_smooth_compressed_domain_curve_and_trim() {
    // On [0, 1], each first derivative control has nonnegative components
    // summing to at least 3*r*k_bez. Both second derivative controls have norm
    // below 3*r. Thus the radius is at least |P'|^2 / |P''| >= 1.5*r*k_bez^2,
    // above 0.022 throughout the arc. The box diagonal sqrt(2)*r gives a
    // radius threshold below 8e-6. Compressing the parameter changes neither
    // this radius bound nor the plane's exact copy of the curve in UV.
    let t_max = 8.0e-5;
    let r = 0.05;
    let k_bez = 0.552_284_749_8;
    let arc_pts_3d = vec![
        [0.0, 0.0, 0.0],
        [r * k_bez, 0.0, 0.0],
        [r, r * (1.0 - k_bez), 0.0],
        [r, r, 0.0],
    ];
    let arc_pts_2d: Vec<[f64; 2]> = arc_pts_3d.iter().map(|p| [p[0], p[1]]).collect();
    let arc_knots = vec![0.0, 0.0, 0.0, 0.0, t_max, t_max, t_max, t_max];
    let surf = Surface::Plane {
        origin: [0.0, 0.0, 0.0],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let line_uv = |a: [f64; 3], b: [f64; 3]| Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[a[0], a[1]], [b[0], b[1]]],
    };

    let v0 = [0.0, 0.0, 0.0];
    let v1 = [r, r, 0.0];
    let v2 = [0.0, r, 0.0];
    let rec = Record {
        version: solidcore_record::brep::VERSION,
        tolerance: 1e-4,
        vertices: vec![
            Vertex {
                point: v0,
                tolerance: 4e-4,
            },
            Vertex {
                point: v1,
                tolerance: 4e-4,
            },
            Vertex {
                point: v2,
                tolerance: 4e-4,
            },
        ],
        edges: vec![
            Edge {
                nurbs: None,
                curve: Curve::Spline {
                    knots: arc_knots.clone(),
                    points: arc_pts_3d,
                },
                interval: [0.0, t_max],
                vertices: [0, 1],
                tolerance: 4e-4,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                }],
            },
            Edge {
                nurbs: None,
                curve: Curve::Line { start: v1, end: v2 },
                interval: [0.0, 1.0],
                vertices: [1, 2],
                tolerance: 4e-4,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 1,
                    upper: false,
                }],
            },
            Edge {
                nurbs: None,
                curve: Curve::Line { start: v2, end: v0 },
                interval: [0.0, 1.0],
                vertices: [2, 0],
                tolerance: 4e-4,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 2,
                    upper: false,
                }],
            },
        ],
        faces: vec![Face {
            nurbs: None,
            surface: surf,
            domain: [[-0.01, r + 0.01], [-0.01, r + 0.01]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: Curve2::Spline {
                            knots: arc_knots,
                            points: arc_pts_2d,
                        }
                        .into(),
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: line_uv(v1, v2).into(),
                    },
                    OrientedEdge {
                        edge: 2,
                        forward: true,
                        pcurve: line_uv(v2, v0).into(),
                    },
                ],
            }],
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: Vec::new(),
        }],
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
    };

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    assert_eq!(
        check.failures, 0,
        "compressed curve and trim:\n{}",
        check.text
    );
    let (before, _) = body.to_record().unwrap();
    let (healed, report) = solidcore_ops::heal::heal_curve_cusps(&body, &order).unwrap();
    assert!(healed.is_none() && !report.kept, "{report:?}");
    let (after, _) = body.to_record().unwrap();
    assert_eq!(after, before);
}

/// Closed unit cube where one bottom-front edge carries a short foldback hook near its end
/// vertex (amplitude about half the edge tolerance: shorter than the tolerance, so splitting is
/// invalid). Both the 3D spline and the matching planar 2D UV trim fail Test #14 / Test #13.
fn cube_with_a_hooked_edge() -> Record {
    let tols = Tols {
        body: 1e-4,
        edge: 1e-2,
        vertex: 1e-2,
    };
    let mut rec = polyhedron(&box_corners(1.0, 1.0, 1.0), BOX_CYCLES, tols);
    let ei = rec
        .edges
        .iter()
        .position(|e| {
            matches!(e.curve, Curve::Line { start, end }
                if (start == [0.0, 0.0, 0.0] && end == [1.0, 0.0, 0.0])
                || (start == [1.0, 0.0, 0.0] && end == [0.0, 0.0, 0.0]))
        })
        .unwrap() as u32;
    let Curve::Line { start: a, end: b } = rec.edges[ei as usize].curve else {
        unreachable!()
    };
    let dir = sub(b, a);
    let pt_along = |s: f64, dz: f64| -> [f64; 3] {
        [a[0] + s * dir[0], a[1] + s * dir[1], a[2] + s * dir[2] + dz]
    };
    // Clamped cubic on [-0.1, 0.0] with 4 spans (mults [4, 2, 2, 2, 4] -> 10 cpts, 14 knots):
    // clean stem up to s ~ 0.996, then sharp turnaround at s = 1.0035 back to s = 1.0.
    let knots = vec![
        -0.1, -0.1, -0.1, -0.1, -0.02, -0.02, -0.004, -0.004, -0.002, -0.002, 0.0, 0.0, 0.0, 0.0,
    ];
    let pts = vec![
        pt_along(0.0, 0.0),
        pt_along(0.28, 0.0),
        pt_along(0.62, 0.0),
        pt_along(0.95, 0.0),
        pt_along(0.985, 0.0),
        pt_along(0.998, 0.0005),
        pt_along(1.0035, 0.0009),
        pt_along(1.0025, 0.0006),
        pt_along(1.001, 0.0002),
        pt_along(1.0, 0.0),
    ];
    assert_eq!(knots.len(), pts.len() + 4);
    rec.edges[ei as usize].interval = [-0.1, 0.0];
    rec.edges[ei as usize].curve = Curve::Spline {
        knots: knots.clone(),
        points: pts.clone(),
    };

    for face in &mut rec.faces {
        if let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = &face.surface
        {
            let uv = |p: [f64; 3]| -> [f64; 2] {
                let d = sub(p, *origin);
                [dot(d, *u_axis), dot(d, *v_axis)]
            };
            let pts2: Vec<[f64; 2]> = pts.iter().map(|&p| uv(p)).collect();
            for l in &mut face.loops {
                if let Loop::Edges { edges } = l {
                    for oe in edges {
                        if oe.edge == ei {
                            oe.pcurve = Curve2::Spline {
                                knots: knots.clone(),
                                points: pts2.clone(),
                            }
                            .into();
                        }
                    }
                }
            }
        }
    }
    rec
}

#[test]
fn heal_curve_cusps_bridges_near_endpoint_foldback_hook_and_syncs_trim() {
    let rec = cube_with_a_hooked_edge();
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before_chk = body.check(CheckLevel::All).unwrap();
    assert!(
        before_chk.text.contains("Test #14"),
        "expected Test #14 before heal, got:\n{}",
        before_chk.text
    );
    assert!(
        before_chk.text.contains("Test #13"),
        "expected Test #13 before heal, got:\n{}",
        before_chk.text
    );

    let (healed_opt, report) = solidcore_ops::heal::heal_curve_cusps(&body, &order).unwrap();
    assert!(report.kept, "expected foldback hook heal kept: {report:?}");
    let healed = healed_opt.unwrap();
    let after_chk = healed.body.check(CheckLevel::All).unwrap();
    assert_eq!(after_chk.failures, 0, "after:\n{}", after_chk.text);
    let (after_rec, _) = healed.body.to_record().unwrap();
    no_tolerance_grew(&rec, &after_rec, 0.0);
}

fn u_channel_record(slot_width: f64, tols: Tols) -> Record {
    let x_l = 5.0;
    let x_r = x_l + slot_width;
    let corners = vec![
        [0.0, 0.0, 0.0],    // 0
        [10.0, 0.0, 0.0],   // 1
        [10.0, 10.0, 0.0],  // 2
        [x_r, 10.0, 0.0],   // 3
        [x_r, 2.0, 0.0],    // 4
        [x_l, 2.0, 0.0],    // 5
        [x_l, 10.0, 0.0],   // 6
        [0.0, 10.0, 0.0],   // 7
        [0.0, 0.0, 10.0],   // 8
        [10.0, 0.0, 10.0],  // 9
        [10.0, 10.0, 10.0], // 10
        [x_r, 10.0, 10.0],  // 11
        [x_r, 2.0, 10.0],   // 12
        [x_l, 2.0, 10.0],   // 13
        [x_l, 10.0, 10.0],  // 14
        [0.0, 10.0, 10.0],  // 15
    ];
    let cycles: &[&[usize]] = &[
        &[7, 6, 5, 4, 3, 2, 1, 0],       // bottom (z = 0)
        &[8, 9, 10, 11, 12, 13, 14, 15], // top (z = 10)
        &[0, 1, 9, 8],                   // front (y = 0)
        &[1, 2, 10, 9],                  // right (x = 10)
        &[2, 3, 11, 10],                 // back right (y = 10)
        &[3, 4, 12, 11],                 // right slot wall (x = x_r)
        &[4, 5, 13, 12],                 // slot floor (y = 2)
        &[5, 6, 14, 13],                 // left slot wall (x = x_l)
        &[6, 7, 15, 14],                 // back left (y = 10)
        &[7, 0, 8, 15],                  // left (x = 0)
    ];
    polyhedron(&corners, cycles, tols)
}

#[test]
fn repair_bad_gaps_snaps_off_vertex_curves_when_vertex_ball_reaches_other_topology() {
    let mut rec = u_channel_record(
        0.004,
        Tols {
            body: 1.0e-5,
            edge: 1.0e-5,
            vertex: 1.0e-5,
        },
    );
    // Corner (5.0, 10.0, 10.0) sits 0.004 mm from the non-incident right slot wall (x = 5.004).
    let target_pt = [5.0, 10.0, 10.0];
    let v_idx = rec
        .vertices
        .iter()
        .position(|v| v.point == target_pt)
        .expect("corner vertex") as u32;
    let mut pulled = 0;
    for e in &mut rec.edges {
        if let Curve::Line { start, end } = &mut e.curve {
            if e.vertices[0] == v_idx && start[2] == 10.0 && end[2] == 0.0 {
                start[2] -= 0.02;
                pulled += 1;
            } else if e.vertices[1] == v_idx && end[2] == 10.0 && start[2] == 0.0 {
                end[2] -= 0.02;
                pulled += 1;
            } else if e.vertices[0] == v_idx && start[1] == 10.0 && end[1] == 2.0 {
                start[1] -= 0.02;
                pulled += 1;
            } else if e.vertices[1] == v_idx && end[1] == 10.0 && start[1] == 2.0 {
                end[1] -= 0.02;
                pulled += 1;
            }
        }
    }
    assert_eq!(pulled, 2);

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(!before.is_valid(), "expected failures before heal");

    let (res, rep) = solidcore_ops::heal::repair_bad_gaps(&body, &order, 0.2).unwrap();
    let healed = res.unwrap_or_else(|| panic!("expected snapped-edge repair, rep={rep:?}"));
    assert!(rep.kept, "{rep:?}");
    assert!(rep.snapped_edges >= 2, "{rep:?}");
    assert!(rep.refused.is_empty(), "{rep:?}");
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        after.is_valid(),
        "expected 0 failures after repair:\n{}",
        after.text
    );
}

#[test]
fn repair_bad_gaps_rebuilds_stale_uv_trim_on_failing_loop() {
    let mut rec = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1.0e-5,
            edge: 1.0e-5,
            vertex: 1.0e-5,
        },
    );
    // Corrupt one UV trim endpoint on face 0 while leaving all 3D curves and vertices exact.
    if let Loop::Edges { edges } = &mut rec.faces[0].loops[0] {
        if let Curve2::Spline { points, .. } = &mut *edges[0].pcurve {
            points[0][0] += 0.5;
        } else {
            panic!("expected spline pcurve");
        }
    } else {
        panic!("expected edge loop");
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(!before.is_valid(), "expected loop trim failure before heal");

    let (res, rep) = solidcore_ops::heal::repair_bad_gaps(&body, &order, 0.2).unwrap();
    let healed = res.unwrap_or_else(|| panic!("expected stale UV trim rebuild, rep={rep:?}"));
    assert!(rep.kept, "{rep:?}");
    assert!(rep.rebuilt_trims >= 1, "{rep:?}");
    assert!(rep.refused.is_empty(), "{rep:?}");
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        after.is_valid(),
        "expected 0 failures after trim rebuild:\n{}",
        after.text
    );
}

#[test]
fn repair_bad_gaps_reports_refusal_for_unrepairable_endpoint_and_trim_gaps() {
    let mut rec = polyhedron(
        &box_corners(10.0, 10.0, 10.0),
        BOX_CYCLES,
        Tols {
            body: 1.0e-5,
            edge: 1.0e-5,
            vertex: 1.0e-5,
        },
    );
    // Pull an edge endpoint 0.35 mm off its vertex along the edge direction (stays on incident faces, exceeds max_gap = 0.1 mm).
    if let Curve::Line { start, .. } = &mut rec.edges[0].curve {
        start[1] += 0.35;
    } else {
        panic!("expected line edge");
    }
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let (res, rep) = solidcore_ops::heal::repair_bad_gaps(&body, &order, 0.1).unwrap();
    assert!(res.is_none() && !rep.kept, "{rep:?}");
    assert!(
        rep.refused
            .iter()
            .any(|r| r.starts_with("edge left:") && r.contains("exceeds repair limit")),
        "expected edge endpoint-limit refusal for unrepairable #61 gap: {rep:?}"
    );
}

/// A closed circle shared by a cylinder and a 45-degree cone whose rational NURBS form has a
/// tiny fifth quarter past 180 degrees (`SmBSplineCurve::Test #15` and cascading
/// `SmPolarConversion::Test #3 / #1`): the healer rebuilds it as a clean canonical circle aligned
/// at the seam vertex, certifies its gaps analytically against both surfaces, passes all checks
/// with zero tolerance growth, and preserves volume.
#[test]
fn a_closed_circle_with_a_hair_fifth_quarter_is_rebuilt_clean() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::{make_cone, make_cylinder};
    use solidcore_record::brep::Frame;

    let cyl = make_cylinder([0.0, 0.0, 0.0], 2.35, 10.0).unwrap();
    let cone = make_cone([0.0, 0.0, 10.0], 2.35, 1.0, 1.35).unwrap();
    let solid = boolean(cyl, cone, BooleanOp::Union).unwrap().unwrap();
    let want_vol = solid.volume(1e-9).unwrap();
    let (mut rec, _) = solid.to_record().unwrap();

    // Locate the shared closed circle edge at z = 10, radius 2.35 between cylinder and cone.
    let ei = rec
        .edges
        .iter()
        .position(|e| {
            matches!(
                e.curve,
                Curve::Circle { ref frame, radius }
                    if (radius - 2.35).abs() < 1e-6 && (frame.origin[2] - 10.0).abs() < 1e-6
            )
        })
        .expect("shared z=10 circle edge");

    let Curve::Circle { frame, radius } = rec.edges[ei].curve.clone() else {
        unreachable!()
    };
    // Orient the circle's frame opposite the seam vertex so the joint lies near 180 deg, and
    // build a 5-quarter rational NURBS form with a 2e-11 rad fifth quarter (< PIECE_POLE_TOL).
    let v_idx = rec.edges[ei].vertices[0] as usize;
    let delta_rad = 2.0e-11_f64;
    let vp = rec.vertices[v_idx].point;
    let dir_v = unit(sub(vp, frame.origin));
    let x_rot = [-dir_v[0], -dir_v[1], -dir_v[2]];
    let y_rot = cross([0.0, 0.0, 1.0], x_rot);

    let pt_at = |ang: f64, w: f64| -> [f64; 4] {
        let (c, s) = (ang.cos(), ang.sin());
        let p = [
            frame.origin[0] + (radius / w) * (c * x_rot[0] + s * y_rot[0]),
            frame.origin[1] + (radius / w) * (c * x_rot[1] + s * y_rot[1]),
            frame.origin[2] + (radius / w) * (c * x_rot[2] + s * y_rot[2]),
        ];
        [w * p[0], w * p[1], w * p[2], w]
    };
    let q = std::f64::consts::FRAC_PI_2;
    let th = [
        std::f64::consts::PI + delta_rad,
        std::f64::consts::PI + q,
        2.0 * std::f64::consts::PI,
        2.0 * std::f64::consts::PI + q,
        3.0 * std::f64::consts::PI,
        3.0 * std::f64::consts::PI + delta_rad,
    ];
    let mut bad_h = vec![pt_at(th[0], 1.0)];
    for arc in th.windows(2) {
        let (a, b) = (arc[0], arc[1]);
        let mid = 0.5 * (a + b);
        let half = 0.5 * (b - a);
        bad_h.push(pt_at(mid, half.cos()));
        bad_h.push(pt_at(b, 1.0));
    }
    let [t0, t1] = rec.edges[ei].interval;
    let bad_knots: Vec<f64> = [
        0.0,
        0.0,
        0.0,
        0.25,
        0.25,
        0.5,
        0.5,
        0.75,
        0.75,
        1.0 - 1e-11,
        1.0 - 1e-11,
        1.0,
        1.0,
        1.0,
    ]
    .into_iter()
    .map(|u| t0 + u * (t1 - t0))
    .collect();
    rec.edges[ei].curve = Curve::Circle {
        frame: Frame {
            origin: frame.origin,
            x_axis: x_rot,
            y_axis: y_rot,
        },
        radius,
    };
    rec.edges[ei].nurbs = Some(
        (Curve::RationalSpline {
            knots: bad_knots,
            homogeneous: bad_h,
        })
        .into(),
    );
    rec.edges[ei].tolerance = 1e-4;
    rec.vertices[v_idx].tolerance = 1e-4;

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(
        before.contains(&15) && before.contains(&3) && before.contains(&1),
        "expected Test #15 and PolarConversion #3/#1 before heal, got {before:?}"
    );

    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    let healed = healed.unwrap();
    assert_eq!(failed(&healed.body), [0_u32; 0]);
    assert!(report.cut_pieces >= 1, "{report:?}");
    no_tolerance_grew(&rec, &healed.record, report.largest_bound);
    let vol = healed.body.volume(1e-9).unwrap();
    assert!(
        (vol - want_vol).abs() <= 1e-6 * want_vol,
        "{vol} vs {want_vol}"
    );
}

/// Rational B-splines with varying positive weights and degenerate clamped first/last C0 spans
/// are cut cleanly within edge tolerance, leaving no failed checks and preserving volume.
#[test]
fn a_rational_bspline_and_end_span_degenerate_pieces_are_cut() {
    let mut rec = polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, TOLS);
    let (p, q) = ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    let e = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Line { start, end } if (start, end) == (p, q) || (start, end) == (q, p)))
        .unwrap();
    let Curve::Line { start: a, end: b } = rec.edges[e].curve.clone() else {
        unreachable!()
    };
    let pt = |t: f64, w: f64| {
        [
            w * (a[0] + t * (b[0] - a[0])),
            w * (a[1] + t * (b[1] - a[1])),
            w * (a[2] + t * (b[2] - a[2])),
            w,
        ]
    };
    let dt = 1e-12_f64;
    // Clamped first span collapsed at a (t in [0, dt]), active middle span, clamped last span collapsed at b.
    let hom = vec![
        pt(0.0, 1.0),
        pt(0.3 * dt, 1.4),
        pt(0.6 * dt, 0.8),
        pt(dt, 1.2),
        pt(0.33, 0.9),
        pt(0.66, 1.3),
        pt(1.0 - dt, 1.1),
        pt(1.0 - 0.6 * dt, 0.7),
        pt(1.0 - 0.3 * dt, 1.5),
        pt(1.0, 1.0),
    ];
    let knots = vec![
        0.0,
        0.0,
        0.0,
        0.0,
        1.0 / 3.0,
        1.0 / 3.0,
        1.0 / 3.0,
        2.0 / 3.0,
        2.0 / 3.0,
        2.0 / 3.0,
        1.0,
        1.0,
        1.0,
        1.0,
    ];
    rec.edges[e].curve = Curve::RationalSpline {
        knots: knots.clone(),
        homogeneous: hom.clone(),
    };
    rec.edges[e].interval = [0.0, 1.0];
    for u in rec.edges[e].uses.clone() {
        let face = &mut rec.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv_h: Vec<[f64; 3]> = hom
            .iter()
            .map(|&[xw, yw, zw, w]| {
                let pt3 = [xw / w, yw / w, zw / w];
                let d = sub(pt3, origin);
                [w * dot(d, u_axis), w * dot(d, v_axis), w]
            })
            .collect();
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = Curve2::RationalSpline {
            knots: knots.clone(),
            homogeneous: uv_h,
        }
        .into();
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(
        before.contains(&15),
        "expected Test #15 before heal: {before:?}"
    );
    let (healed_opt, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    let healed = healed_opt.unwrap();
    let chk = healed.body.check(CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "expected 0 failures after heal, got: {chk}");
    assert!(report.cut_pieces >= 1, "{report:?}");
    no_tolerance_grew(&rec, &healed.record, report.largest_bound);
    let vol = healed.body.volume(1e-9).unwrap();
    assert!((vol - 1000.0).abs() <= 1e-6, "{vol}");
}

/// Non-C0 internal poles (knot multiplicity < degree) and coincident end control points on
/// non-tangent faces are both healed cleanly without tolerance growth.
#[test]
fn a_non_c0_internal_pole_and_coincident_start_cpts_are_healed() {
    // 1. Non-C0 internal pole: interior multiplicity-2 knots bounding a degenerate span.
    let mut rec_pole = polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, TOLS);
    let (p, q) = ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    let e = rec_pole
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Line { start, end } if (start, end) == (p, q) || (start, end) == (q, p)))
        .unwrap();
    let Curve::Line { start: a, end: b } = rec_pole.edges[e].curve.clone() else {
        unreachable!()
    };
    let at = |t: f64| {
        [
            a[0] + t * (b[0] - a[0]),
            a[1] + t * (b[1] - a[1]),
            a[2] + t * (b[2] - a[2]),
        ]
    };
    // Exact straight-line degree-3 B-spline with multiplicity-2 interior knots bracketing
    // a 1e-11 span around t = 0.5 (Greville abscissae keep all 4 active control points
    // within 2e-10 mm < PIECE_POLE_TOL).
    let d = 1.0e-11_f64;
    let knots_pole = vec![
        0.0,
        0.0,
        0.0,
        0.0,
        0.5 - d,
        0.5 - d,
        0.5,
        0.5,
        0.5 + d,
        0.5 + d,
        0.5 + 2.0 * d,
        0.5 + 2.0 * d,
        1.0,
        1.0,
        1.0,
        1.0,
    ];
    let n_cpts = knots_pole.len() - 4;
    let pts_pole: Vec<[f64; 3]> = (0..n_cpts)
        .map(|i| at((knots_pole[i + 1] + knots_pole[i + 2] + knots_pole[i + 3]) / 3.0))
        .collect();
    rec_pole.edges[e].curve = Curve::Spline {
        knots: knots_pole.clone(),
        points: pts_pole.clone(),
    };
    rec_pole.edges[e].interval = [0.0, 1.0];
    for u in rec_pole.edges[e].uses.clone() {
        let face = &mut rec_pole.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv: Vec<[f64; 2]> = pts_pole
            .iter()
            .map(|&pt| [dot(sub(pt, origin), u_axis), dot(sub(pt, origin), v_axis)])
            .collect();
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = Curve2::Spline {
            knots: knots_pole.clone(),
            points: uv,
        }
        .into();
    }
    let (body_pole, _) = Body::from_record(&rec_pole, true).unwrap();
    assert!(failed(&body_pole).contains(&15));
    heals(&rec_pole, [6, 12, 8]);

    // 2. Coincident start control points on a box edge (adjacent faces meet at 90 degrees).
    let mut rec_end = polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, TOLS);
    let e2 = rec_end
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Line { start, end } if (start, end) == (p, q) || (start, end) == (q, p)))
        .unwrap();
    let Curve::Line { start: a2, end: b2 } = rec_end.edges[e2].curve.clone() else {
        unreachable!()
    };
    let at2 = |t: f64| {
        [
            a2[0] + t * (b2[0] - a2[0]),
            a2[1] + t * (b2[1] - a2[1]),
            a2[2] + t * (b2[2] - a2[2]),
        ]
    };
    let pts_end = vec![a2, a2, at2(0.5), b2];
    let knots_end = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    rec_end.edges[e2].curve = Curve::Spline {
        knots: knots_end.clone(),
        points: pts_end.clone(),
    };
    rec_end.edges[e2].interval = [0.0, 1.0];
    for u in rec_end.edges[e2].uses.clone() {
        let face = &mut rec_end.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv: Vec<[f64; 2]> = pts_end
            .iter()
            .map(|&pt| [dot(sub(pt, origin), u_axis), dot(sub(pt, origin), v_axis)])
            .collect();
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = Curve2::Spline {
            knots: knots_end.clone(),
            points: uv,
        }
        .into();
    }
    let (body_end, _) = Body::from_record(&rec_end, true).unwrap();
    assert!(!failed(&body_end).is_empty());
    heals(&rec_end, [6, 12, 8]);
}

/// A body whose 3D curves are clean lines while one 2D UV trim has a degenerate piece of no
/// length: `clean_degenerate_trims` fixes the trim without touching tolerances.
#[test]
fn a_degenerate_2d_uv_trim_is_cleaned_without_growing_tolerances() {
    let mut rec = polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, TOLS);
    let u = rec.edges[0].uses[0];
    let Curve::Line { start: a, end: b } = rec.edges[0].curve else {
        unreachable!()
    };
    let face = &mut rec.faces[u.face as usize];
    let Surface::Plane {
        origin,
        u_axis,
        v_axis,
    } = face.surface
    else {
        unreachable!()
    };
    let uv_at = |t: f64| {
        let pt = [
            a[0] + t * (b[0] - a[0]),
            a[1] + t * (b[1] - a[1]),
            a[2] + t * (b[2] - a[2]),
        ];
        [dot(sub(pt, origin), u_axis), dot(sub(pt, origin), v_axis)]
    };
    let dt = 1e-12;
    let pts = vec![
        uv_at(0.0),
        uv_at(1.0 / 6.0),
        uv_at(2.0 / 6.0),
        uv_at(0.5),
        uv_at(0.5 + 0.3 * dt),
        uv_at(0.5 + 0.6 * dt),
        uv_at(0.5 + dt),
        uv_at(4.0 / 6.0),
        uv_at(5.0 / 6.0),
        uv_at(1.0),
    ];
    let knots = vec![
        0.0,
        0.0,
        0.0,
        0.0,
        1.0 / 3.0,
        1.0 / 3.0,
        1.0 / 3.0,
        2.0 / 3.0,
        2.0 / 3.0,
        2.0 / 3.0,
        1.0,
        1.0,
        1.0,
        1.0,
    ];
    let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
        unreachable!()
    };
    edges[u.position as usize].pcurve = Curve2::Spline { knots, points: pts }.into();

    let (body, order) = Body::from_record(&rec, true).unwrap();
    assert_eq!(failed(&body), [15]);
    let (healed_opt, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    let healed = healed_opt.unwrap();
    assert!(healed.body.check(CheckLevel::All).unwrap().is_valid());
    assert!(report.cut_pieces >= 1, "{report:?}");
    no_tolerance_grew(&rec, &healed.record, report.largest_bound);
    let vol = healed.body.volume(1e-9).unwrap();
    assert!((vol - 1000.0).abs() <= 1e-6, "{vol}");
}

/// Refusal: a coincident start control-point pair whose trim would move the curve past a tight
/// `edge_tol` (`1e-7`) is refused cleanly and leaves the body untouched.
#[test]
fn a_degenerate_end_piece_longer_than_edge_tolerance_is_refused() {
    let tiny = Tols {
        body: 1e-7,
        edge: 1e-7,
        vertex: 1e-7,
    };
    let mut rec = polyhedron(
        &box_corners(100_000.0, 100_000.0, 100_000.0),
        BOX_CYCLES,
        tiny,
    );
    let e = 0;
    let Curve::Line { start: a, end: b } = rec.edges[e].curve else {
        unreachable!()
    };
    let mid = [
        0.5 * (a[0] + b[0]),
        0.5 * (a[1] + b[1]),
        0.5 * (a[2] + b[2]),
    ];
    // Minimum 1e-6 trim on [a, a, mid, b] shifts by ~1.5e-7 > 1e-7.
    let pts = vec![a, a, mid, b];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    rec.edges[e].curve = Curve::Spline {
        knots: knots.clone(),
        points: pts.clone(),
    };
    rec.edges[e].interval = [0.0, 1.0];
    for u in rec.edges[e].uses.clone() {
        let face = &mut rec.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv: Vec<[f64; 2]> = pts
            .iter()
            .map(|&pt| [dot(sub(pt, origin), u_axis), dot(sub(pt, origin), v_axis)])
            .collect();
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = Curve2::Spline {
            knots: knots.clone(),
            points: uv,
        }
        .into();
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(
        before.contains(&3),
        "expected Test #3 (coincident start control points) before heal, got {before:?}"
    );
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(healed.is_none() && !report.kept, "{report:?}");
    let over_budget = report
        .refused
        .iter()
        .find_map(|msg| {
            let rest = msg.strip_prefix(
                "short edge left: cutting a piece of no length out of the edge's curve moves it ",
            )?;
            rest.strip_suffix(" mm")?.parse::<f64>().ok()
        })
        .unwrap_or_else(|| panic!("expected PieceTooLong refusal, got {:?}", report.refused));
    assert!(
        over_budget > 1e-7,
        "expected over-budget bound > 1e-7, got {over_budget:e}"
    );
}

#[test]
fn heal_periodic_seams_fixes_partial_and_full_cylinders_without_tolerance_growth() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_box, make_cylinder, BooleanOp};

    let raise_tols = |rec: &mut Record, tol: f64| {
        rec.tolerance = rec.tolerance.max(tol);
        for e in &mut rec.edges {
            e.tolerance = e.tolerance.max(tol);
        }
        for v in &mut rec.vertices {
            v.tolerance = v.tolerance.max(tol);
        }
    };

    // 1. Half cylinder (y >= 0) re-backed with a closed 360-deg periodic cylinder whose
    // seam sits 0.0005 rad (~0.005 mm on R=10) from the y=0 straight edge (SmFace::Test #36).
    let cyl = make_cylinder([0.0, 0.0, 0.0], 10.0, 20.0).unwrap();
    let (cyl_rec, _) = cyl.to_record().unwrap();
    let cyl_side = cyl_rec
        .faces
        .iter()
        .find(|f| matches!(f.surface, Surface::Cylinder { .. }))
        .unwrap()
        .clone();
    let cutter = make_box([-15.0, -15.0, -1.0], [30.0, 15.0, 22.0]).unwrap();
    let half_cyl = boolean(cyl, cutter, BooleanOp::Subtract).unwrap().unwrap();
    let (mut partial_rec, _) = half_cyl.to_record().unwrap();
    raise_tols(&mut partial_rec, 0.02);

    let shift_rad = -0.0005_f64;
    let (s, c) = det::sin_cos(shift_rad);
    for f in &mut partial_rec.faces {
        if !matches!(f.surface, Surface::Cylinder { .. }) {
            continue;
        }
        let mut surf = cyl_side.surface.clone();
        if let Surface::Cylinder { frame, .. } = &mut surf {
            let rot = |p: [f64; 3]| [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]];
            frame.x_axis = rot(frame.x_axis);
            frame.y_axis = rot(frame.y_axis);
        }
        let mut nurbs = cyl_side.nurbs.clone();
        let (u_min, u_period, v_min, v_period) = if let Some(Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        }) = nurbs.as_deref_mut()
        {
            for row in homogeneous.iter_mut() {
                for h in row.iter_mut() {
                    let nx = h[0] * c - h[1] * s;
                    let ny = h[0] * s + h[1] * c;
                    h[0] = nx;
                    h[1] = ny;
                }
            }
            let du = u_knots.len().saturating_sub(homogeneous.len() + 1);
            let dv = v_knots
                .len()
                .saturating_sub(homogeneous.first().map_or(0, Vec::len) + 1);
            let n_v = homogeneous.first().map_or(0, Vec::len);
            (
                u_knots[du],
                u_knots[homogeneous.len()] - u_knots[du],
                v_knots[dv],
                v_knots[n_v] - v_knots[dv],
            )
        } else {
            (0.0, std::f64::consts::TAU, 0.0, 20.0)
        };
        let uv_of = |p: [f64; 3]| -> [f64; 2] {
            let a = (det::atan2(p[1], p[0]) - shift_rad).rem_euclid(std::f64::consts::TAU);
            let u = u_min + a * (u_period / std::f64::consts::TAU);
            let v = v_min + (p[2] / 20.0) * v_period;
            [u, v]
        };
        f.surface = surf;
        f.nurbs = nurbs;
        f.domain = [
            [
                u_min + 0.0005 * (u_period / std::f64::consts::TAU),
                u_min + (std::f64::consts::PI + 0.0005) * (u_period / std::f64::consts::TAU),
            ],
            [v_min, v_min + v_period],
        ];
        for lp in &mut f.loops {
            let Loop::Edges { edges } = lp else { continue };
            for oe in edges {
                let ed = &partial_rec.edges[oe.edge as usize];
                let p0 = partial_rec.vertices[ed.vertices[0] as usize].point;
                let p1 = partial_rec.vertices[ed.vertices[1] as usize].point;
                let [t0, t1] = ed.interval;
                let uv0 = uv_of(p0);
                let uv1 = uv_of(p1);
                oe.pcurve = Curve2::Spline {
                    knots: vec![t0, t0, t1, t1],
                    points: vec![uv0, uv1],
                }
                .into();
            }
        }
    }
    let (partial_body, partial_order) = Body::from_record(&partial_rec, true).unwrap();
    let before_check = partial_body.check(CheckLevel::All).unwrap();
    assert!(
        !before_check.is_valid(),
        "expected near-miss check failure on partial cylinder"
    );
    let before_vol = partial_body.volume(1e-6).unwrap();
    let before_area = partial_body.area(1e-6).unwrap();

    let (healed_opt, report) =
        solidcore_ops::heal::heal_periodic_seams(&partial_body, &partial_order).unwrap();
    assert!(report.kept, "expected seam heal kept: {report:?}");
    let healed = healed_opt.unwrap();
    let after_check = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        after_check.is_valid(),
        "expected 0 failures after partial cylinder heal: {}",
        after_check.text
    );
    assert!(healed.record.edges.iter().all(|e| e.uses.len() == 2));
    assert!((healed.body.volume(1e-6).unwrap() - before_vol).abs() < 1e-4);
    assert!((healed.body.area(1e-6).unwrap() - before_area).abs() < 1e-4);
    assert_eq!(healed.face_source.len(), healed.record.faces.len());
    assert_eq!(
        healed.face_source,
        (0..partial_rec.faces.len()).collect::<Vec<_>>()
    );
    no_tolerance_grew(&partial_rec, &healed.record, 1e-6);

    // 2. Permuted input order and split full-cylinder seam: descendants must point to the
    // split cylinder face's permuted input index and untouched cap faces to their own inputs.
    let mut split_rec = cyl_rec;
    let seam_idx = split_rec
        .edges
        .iter()
        .position(|e| e.uses.len() == 2 && e.uses[0].face == e.uses[1].face)
        .unwrap() as u32;
    let cyl_fi = split_rec.edges[seam_idx as usize].uses[0].face as usize;
    let Loop::Edges { edges } = &split_rec.faces[cyl_fi].loops[0] else {
        panic!("expected edge loop on cylinder");
    };
    let mut non_seam = edges
        .iter()
        .filter(|oe| oe.edge != seam_idx)
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(non_seam.len(), 2);
    let oe1 = non_seam.pop().unwrap();
    let oe0 = non_seam.pop().unwrap();
    for (loop_idx, oe) in [&oe0, &oe1].into_iter().enumerate() {
        for u in &mut split_rec.edges[oe.edge as usize].uses {
            if u.face == cyl_fi as u32 {
                u.r#loop = loop_idx as u32;
                u.position = 0;
            }
        }
    }
    split_rec.faces[cyl_fi].loops = vec![
        Loop::Edges { edges: vec![oe0] },
        Loop::Edges { edges: vec![oe1] },
    ];
    split_rec.edges.remove(seam_idx as usize);
    for f in &mut split_rec.faces {
        for lp in &mut f.loops {
            let Loop::Edges { edges } = lp else { continue };
            for oe in edges {
                if oe.edge > seam_idx {
                    oe.edge -= 1;
                }
            }
        }
    }
    let (split_body, split_order) = Body::from_record(&split_rec, true).unwrap();
    let orig_cyl_idx = split_rec
        .faces
        .iter()
        .position(|f| matches!(f.surface, Surface::Cylinder { .. }))
        .unwrap();
    let mut perm_order = split_order.clone();
    perm_order.faces.rotate_left(1);
    let expected_cyl_idx = (orig_cyl_idx + split_order.faces.len() - 1) % split_order.faces.len();
    let (split_healed_opt, split_report) =
        solidcore_ops::heal::heal_periodic_seams(&split_body, &perm_order).unwrap();
    assert!(
        split_report.kept,
        "expected full-cylinder split heal kept: {split_report:?}"
    );
    let split_healed = split_healed_opt.unwrap();
    assert_eq!(
        split_healed.face_source.len(),
        split_healed.record.faces.len()
    );
    let cyl_out_count = split_healed
        .face_source
        .iter()
        .filter(|&&idx| idx == expected_cyl_idx)
        .count();
    assert!(
        cyl_out_count >= 1,
        "expected split cylinder source index {expected_cyl_idx}"
    );
    for (out_idx, &src_idx) in split_healed.face_source.iter().enumerate() {
        if src_idx != expected_cyl_idx {
            let orig_idx = (src_idx + 1) % split_order.faces.len();
            assert_eq!(
                std::mem::discriminant(&split_healed.record.faces[out_idx].surface),
                std::mem::discriminant(&split_rec.faces[orig_idx].surface)
            );
        }
    }

    // 3. Clean body untouched, cancellation, and invalid face order.
    let (clean_res, clean_rep) =
        solidcore_ops::heal::heal_periodic_seams(&healed.body, &healed.body.to_record().unwrap().1)
            .unwrap();
    assert!(clean_res.is_none() && !clean_rep.kept);

    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    let cancelled = solidcore_ops::cancel::within(&token, || {
        solidcore_ops::heal::heal_periodic_seams(&partial_body, &partial_order)
    });
    assert!(matches!(cancelled, Err(solidcore_ops::Error::Cancelled)));

    let mut bad_order = partial_order.clone();
    bad_order.faces.pop();
    assert!(matches!(
        solidcore_ops::heal::heal_periodic_seams(&partial_body, &bad_order),
        Err(solidcore_ops::Error::Argument)
    ));
}

#[test]
fn short_rational_arc_edge_far_from_origin_squeezes_cleanly() {
    let shift = [110.0, 117.0, 107.0];
    let step = 3e-4;
    let h = 10.0 + step;
    let base_corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0, h],
        [10.0, 5.0, h],
        [10.0, 10.0, h],
        [0.0, 10.0, h],
    ];
    let corners: Vec<[f64; 3]> = base_corners
        .iter()
        .map(|p| [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]])
        .collect();
    let cycles: [&[usize]; 8] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[7, 6, 9, 8],
        &[8, 9, 10, 11],
        &[0, 1, 5, 4],
        &[2, 3, 11, 10],
        &[1, 2, 10, 9, 6, 5],
        &[0, 4, 7, 8, 11, 3],
    ];
    let mut rec = polyhedron(&corners, &cycles, TOLS);
    // Replace one short vertical riser edge (between corner 6 and 9) with a weighted rational arc
    // bowed by 1e-4 mm (well under TOLS.edge = 1e-3) far from the origin.
    let v6 = rec
        .vertices
        .iter()
        .position(|v| v.point == corners[6])
        .unwrap() as u32;
    let v9 = rec
        .vertices
        .iter()
        .position(|v| v.point == corners[9])
        .unwrap() as u32;
    let short_ei = rec
        .edges
        .iter()
        .position(|e| {
            (e.vertices[0] == v6 && e.vertices[1] == v9)
                || (e.vertices[0] == v9 && e.vertices[1] == v6)
        })
        .unwrap();
    let p_a = rec.vertices[rec.edges[short_ei].vertices[0] as usize].point;
    let p_b = rec.vertices[rec.edges[short_ei].vertices[1] as usize].point;
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let mid = [
        0.5 * (p_a[0] + p_b[0]) + 1e-4,
        0.5 * (p_a[1] + p_b[1]) + 1e-4,
        0.5 * (p_a[2] + p_b[2]),
    ];
    rec.edges[short_ei].curve = Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![
            [p_a[0], p_a[1], p_a[2], 1.0],
            [mid[0] * w, mid[1] * w, mid[2] * w, w],
            [p_b[0], p_b[1], p_b[2], 1.0],
        ],
    };

    let (body, order) = Body::from_record(&rec, true).unwrap();
    assert!(!body.check(CheckLevel::All).unwrap().is_valid());
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    let healed = healed.expect("far rational short edge must squeeze");
    assert_eq!(report.squeezed_edges, 2, "{report:?}");
    assert_eq!(report.collapsed_faces, 1, "{report:?}");
    assert!(report.after.as_ref().unwrap().is_valid(), "{report:?}");
    assert!(healed.body.check(CheckLevel::All).unwrap().is_valid());
    no_tolerance_grew(&rec, &healed.record, report.largest_bound + 1e-12);
}

#[test]
fn planar_uv_domain_grows_when_rebuilt_trim_moves_past_tight_domain() {
    let step = 3e-4;
    let h = 10.0 + step;
    // Upper edge of the riser protrudes in +y by `step`, so squeezing it moves the surviving
    // vertex past the front-top face's original UV boundary by 1.5e-4 mm.
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0 + step, h],
        [10.0, 5.0 + step, h],
        [10.0, 10.0, h],
        [0.0, 10.0, h],
    ];
    let cycles: [&[usize]; 8] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[7, 6, 9, 8],
        &[8, 9, 10, 11],
        &[0, 1, 5, 4],
        &[2, 3, 11, 10],
        &[1, 2, 10, 9, 6, 5],
        &[0, 4, 7, 8, 11, 3],
    ];
    let mut rec = polyhedron(&corners, &cycles, TOLS);
    rec.faces[1].domain = [[0.0, 10.0], [0.0, 5.0]];
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    let healed = healed.expect("short step moving outside tight plane domain must heal");
    assert_eq!(report.squeezed_edges, 2, "{report:?}");
    assert_eq!(report.collapsed_faces, 1, "{report:?}");
    assert!(report.after.as_ref().unwrap().is_valid(), "{report:?}");
    no_tolerance_grew(&rec, &healed.record, report.largest_bound + 1e-12);
}

#[test]
fn planar_sliver_with_opposite_surface_sense_and_bow_collapses() {
    let mut rec = hair_step_box(3e-4, TOLS);
    // Bow the shared top edge of the riser slightly (5e-6 mm) as a degree-2 spline so the
    // collapsed two-edge loop carries a nonzero inverted UV area within edge tolerance.
    let v8 = rec
        .vertices
        .iter()
        .position(|v| v.point == [0.0, 5.0, 10.0 + 3e-4])
        .unwrap() as u32;
    let v9 = rec
        .vertices
        .iter()
        .position(|v| v.point == [10.0, 5.0, 10.0 + 3e-4])
        .unwrap() as u32;
    let top_ei = rec
        .edges
        .iter()
        .position(|e| {
            (e.vertices[0] == v8 && e.vertices[1] == v9)
                || (e.vertices[0] == v9 && e.vertices[1] == v8)
        })
        .unwrap();
    let pa = rec.vertices[rec.edges[top_ei].vertices[0] as usize].point;
    let pb = rec.vertices[rec.edges[top_ei].vertices[1] as usize].point;
    let mid = [
        0.5 * (pa[0] + pb[0]),
        0.5 * (pa[1] + pb[1]) + 5e-6,
        0.5 * (pa[2] + pb[2]),
    ];
    rec.edges[top_ei].curve = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![pa, mid, pb],
    };
    for u in &rec.edges[top_ei].uses {
        let face = &mut rec.faces[u.face as usize];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            unreachable!()
        };
        let uv_pts: Vec<[f64; 2]> = [pa, mid, pb]
            .iter()
            .map(|&p| [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)])
            .collect();
        let Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else {
            unreachable!()
        };
        edges[u.position as usize].pcurve = Curve2::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: uv_pts,
        }
        .into();
    }

    // Flip face 3's surface sense so adjacent faces of the sliver have opposite upward faceuses.
    if let Surface::Plane { u_axis, .. } = &mut rec.faces[3].surface {
        *u_axis = [-u_axis[0], -u_axis[1], -u_axis[2]];
        rec.faces[3].domain[0] = [-rec.faces[3].domain[0][1], -rec.faces[3].domain[0][0]];
    }
    let Loop::Edges { edges } = &mut rec.faces[3].loops[0] else {
        unreachable!()
    };
    for oe in edges.iter_mut() {
        let Curve2::Spline { points, .. } = &mut *oe.pcurve else {
            unreachable!()
        };
        for p in points.iter_mut() {
            p[0] = -p[0];
        }
    }
    edges.reverse();
    for oe in edges.iter_mut() {
        oe.forward = !oe.forward;
    }
    for (pos, oe) in edges.iter().enumerate() {
        for u in &mut rec.edges[oe.edge as usize].uses {
            if u.face == 3 {
                u.position = pos as u32;
                u.upper = !oe.forward;
            }
        }
    }
    if let Shell::Faces { faces, .. } = &mut rec.shells[0] {
        faces[3].forward = false;
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    let healed = healed.expect("bowed opposite-sense planar sliver must collapse");
    assert_eq!(report.collapsed_faces, 1, "{report:?}");
    assert!(report.after.as_ref().unwrap().is_valid(), "{report:?}");
    no_tolerance_grew(&rec, &healed.record, report.largest_bound + 1e-12);
}

#[test]
fn partially_coincident_hairpin_notch_folds_cleanly() {
    // Closed prism with a 2 mm-deep notched corner where a 2 mm edge folds nearly straight back
    // (1.5e-4 mm offset, under TOLS.edge = 1e-3) along a 10 mm side edge, triggering
    // SmFace::Test #34 and SmLoop::Test #2 with zero short edges.
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [10.0 - 1.5e-4, 8.0, 0.0],
        [0.0, 8.0, 0.0],
        [0.0, 0.0, 5.0],
        [10.0, 0.0, 5.0],
        [10.0, 10.0, 5.0],
        [10.0 - 1.5e-4, 8.0, 5.0],
        [0.0, 8.0, 5.0],
    ];
    let cycles: [&[usize]; 7] = [
        &[0, 4, 3, 2, 1],
        &[5, 6, 7, 8, 9],
        &[0, 1, 6, 5],
        &[1, 2, 7, 6],
        &[2, 3, 8, 7],
        &[3, 4, 9, 8],
        &[4, 0, 5, 9],
    ];
    let rec = polyhedron(&corners, &cycles, TOLS);
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        !before.is_valid(),
        "expected partially coincident edge check failure"
    );
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    let healed = healed.unwrap_or_else(|| {
        panic!("partially coincident hairpin notch must fold cleanly: {report:?}")
    });
    assert!(report.after.as_ref().unwrap().is_valid(), "{report:?}");
    assert!(healed.body.check(CheckLevel::All).unwrap().is_valid());
    let max_v_tol = rec.vertices.iter().map(|v| v.tolerance).fold(0.0, f64::max);
    let max_e_tol = rec.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
    assert!(healed
        .record
        .vertices
        .iter()
        .all(|v| v.tolerance <= max_v_tol));
    assert!(healed.record.edges.iter().all(|e| e.tolerance <= max_e_tol));
    assert!(healed.record.tolerance <= rec.tolerance);
}

#[test]
fn zero_length_uv_trim_on_valid_edge_rebuilds_cleanly() {
    let corners = box_corners(10.0, 10.0, 10.0);
    let mut rec = polyhedron(&corners, BOX_CYCLES, TOLS);
    let u0 = rec.edges[0].uses[0];
    if let Loop::Edges { edges } = &mut rec.faces[u0.face as usize].loops[u0.r#loop as usize] {
        let Curve2::Spline { points, .. } = &*edges[u0.position as usize].pcurve else {
            unreachable!()
        };
        let p = points[0];
        edges[u0.position as usize].pcurve = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![p, p],
        }
        .into();
    }
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        !before.is_valid(),
        "expected failure before heal, got {}",
        before.text
    );
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    let healed = healed.unwrap_or_else(|| panic!("zero-length UV trim must rebuild: {report:?}"));
    assert!(
        report.after.as_ref().unwrap().is_valid(),
        "before={}\nreport={report:?}",
        before.text
    );
    assert!(healed.body.check(CheckLevel::All).unwrap().is_valid());
    no_tolerance_grew(&rec, &healed.record, 1e-12);
}

#[test]
fn heal_tolerance_defects_squeezes_far_origin_arc_edges_on_cylinder_and_plane() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    use solidcore::topology::{brep::p1, brep::p5, edge, vertex};
    use solidcore_ops::heal::heal_tolerance_defects;

    // Far-from-origin cylinder cut with a 45-degree notch that leaves two tiny (~3.2e-4 mm)
    // circular-arc edges where the full-turn cylinder meets vertical and cap planes, while all
    // adjacent edges stay long (>= 3 mm) and diverge cleanly.
    let (mut rec, vol_before) = {
        let mut k = solidcore::Kernel::default();
        let cyl = create_cylinder(&mut k, Point3::new(120.0, 110.0, 125.0), 25.0, 7.0).unwrap();
        let half_cut =
            create_box(&mut k, Point3::new(120.0, 80.0, 124.0), 30.0, 60.0, 9.0).unwrap();
        let half = boolean_difference(&mut k, cyl, half_cut).unwrap();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let mut step_cut =
            create_box(&mut k, Point3::new(-5.0, 0.0, 0.0), 10.0, 10.0, 9.0).unwrap();
        let placement = Axis2Placement::new(
            Point3::new(120.0 - 3.2e-4, 135.0, 124.0),
            Vec3::new(s, s, 0.0),
            Vec3::new(-s, s, 0.0),
        );
        p5::transform(&mut k, &mut step_cut, &placement, None, false).unwrap();
        let cut = boolean_difference(&mut k, half, step_cut).unwrap();
        let body = Body::new(cut);
        let vol = body.mass_properties(1e-6).unwrap().volume;
        let (rec, _) = body.to_record().unwrap();
        (rec, vol)
    };

    // Inflate edge and vertex tolerances to 9e-4 mm so the 3.2e-4 mm circular arcs trigger
    // SmEdge::Test #7 and SmEdgeuse::Test #11, keeping `rec.tolerance` large enough to wrap them.
    let defect_tol = 9.0e-4;
    rec.tolerance = 2.0 * defect_tol;
    for e in &mut rec.edges {
        e.tolerance = e.tolerance.max(defect_tol);
    }
    for v in &mut rec.vertices {
        v.tolerance = v.tolerance.max(defect_tol);
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        before.text.contains("SmEdge::Test #7") && before.text.contains("SmEdgeuse::Test #11"),
        "expected #7 and #11 before heal:\n{}",
        before.text
    );

    let (healed, report) = heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "expected kept=true: {report:?}");
    assert!(
        report.squeezed_edges >= 2 && report.refused.is_empty(),
        "expected >= 2 squeezed edges and no refusals: {report:?}"
    );
    let healed = healed.expect("healed body");
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        after.is_valid(),
        "expected 0 SMLib failures after heal:\n{}",
        after.text
    );
    let closed = {
        let g = healed.body.lock();
        p1::edges(&g, None)
            .unwrap()
            .into_iter()
            .all(|e| edge::edgeuses(&g, e, None, None).unwrap().len() >= 2)
    };
    assert!(closed, "healed body should remain closed");
    let vol_after = healed.body.mass_properties(1e-6).unwrap().volume;
    assert!(
        (vol_after - vol_before).abs() < 1e-3,
        "volume drifted: before={vol_before}, after={vol_after}"
    );

    // Zero tolerance growth check via kernel entity tolerances.
    let (e_tols_before, v_tols_before) = {
        let g = body.lock();
        let es: Vec<f64> = p1::edges(&g, None)
            .unwrap()
            .into_iter()
            .map(|e| edge::tolerance(&g, e).unwrap())
            .collect();
        let vs: Vec<f64> = p1::vertices(&g, None)
            .unwrap()
            .into_iter()
            .map(|v| vertex::tolerance(&g, v).unwrap())
            .collect();
        (es, vs)
    };
    let max_e_before = e_tols_before.into_iter().fold(0.0_f64, f64::max);
    let max_v_before = v_tols_before.into_iter().fold(0.0_f64, f64::max);
    let g_after = healed.body.lock();
    for e in p1::edges(&g_after, None).unwrap() {
        assert!(edge::tolerance(&g_after, e).unwrap() <= max_e_before);
    }
    for v in p1::vertices(&g_after, None).unwrap() {
        assert!(vertex::tolerance(&g_after, v).unwrap() <= max_v_before);
    }
}

/// A 10 mm block whose front-top edge is split on the top face by two interior vertices at
/// `x = 3.5` and `x = 6.5` pushed `dy` into the top face (`y = dy, z = 10`). A 4-edge planar
/// wedge `(A, B, M2, M1)` fills the gap: every edge is at least 3 mm long (none degenerate), yet
/// `A->B` lies within `dy` of the three top-edge pieces (`#34` partially coincident edges).
fn partial_wedge_box(dy: f64, tols: Tols) -> Record {
    let corners = [
        [0.0, 0.0, 0.0],    // 0
        [10.0, 0.0, 0.0],   // 1
        [10.0, 10.0, 0.0],  // 2
        [0.0, 10.0, 0.0],   // 3
        [0.0, 0.0, 10.0],   // 4 (A)
        [3.5, dy, 10.0],    // 5 (M1)
        [6.5, dy, 10.0],    // 6 (M2)
        [10.0, 0.0, 10.0],  // 7 (B)
        [10.0, 10.0, 10.0], // 8
        [0.0, 10.0, 10.0],  // 9
    ];
    let cycles: [&[usize]; 7] = [
        &[0, 3, 2, 1],       // bottom
        &[4, 5, 6, 7, 8, 9], // top with wedge cutout
        &[4, 7, 6, 5],       // 4-edge planar wedge sliver (z = 10, +z normal)
        &[0, 1, 7, 4],       // front (y = 0, single A-B edge)
        &[1, 2, 8, 7],       // right
        &[2, 3, 9, 8],       // back
        &[3, 0, 4, 9],       // left
    ];
    polyhedron(&corners, &cycles, tols)
}

/// A 10 mm block with a 2-edge planar sliver lens on `z = 10` between a straight front-top edge
/// `A -> B` (`y = 0`) and a quadratically bowed top-face edge `B -> A` bowed `+bow` along `y`.
/// Both edges are 10 mm long (no short edges anywhere), creating a 2-edge `#33`/`#34` sliver.
fn two_edge_bowed_lens_box(bow: f64, tols: Tols) -> Record {
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let cycles: [&[usize]; 6] = [
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[0, 1, 5, 4],
        &[1, 2, 6, 5],
        &[2, 3, 7, 6],
        &[3, 0, 4, 7],
    ];
    let mut rec = polyhedron(&corners, &cycles, tols);
    // Split front/top shared edge `4 <-> 5` by giving the top face (face 1) a second bowed edge
    // and inserting a 2-edge sliver face `(4 -> 5 straight, 5 -> 4 bowed)` on `z = 10`.
    let e_straight = rec
        .edges
        .iter()
        .position(|e| {
            matches!(
                e.curve,
                Curve::Line { start, end }
                    if (start == corners[4] && end == corners[5])
                        || (start == corners[5] && end == corners[4])
            )
        })
        .unwrap();
    let [v_a, v_b] = rec.edges[e_straight].vertices;
    let p_a = rec.vertices[v_a as usize].point;
    let p_b = rec.vertices[v_b as usize].point;
    let mid = [0.5 * (p_a[0] + p_b[0]), bow * 2.0, 10.0];
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let cpts3 = vec![p_a, mid, p_b];
    let bow_pcurve = |surface: &Surface, forward: bool| -> Curve2 {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = *surface
        else {
            unreachable!()
        };
        let uv = |p: [f64; 3]| [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)];
        let _ = forward;
        Curve2::Spline {
            knots: knots.clone(),
            points: cpts3.iter().map(|&p| uv(p)).collect(),
        }
    };

    let sliver_face_idx = rec.faces.len() as u32;
    let e_bow = rec.edges.len() as u32;
    let top_use_pos = rec.edges[e_straight]
        .uses
        .iter()
        .find(|u| u.face == 1)
        .unwrap()
        .position;
    let top_forward = {
        let Loop::Edges { edges } = &rec.faces[1].loops[0] else {
            unreachable!()
        };
        edges[top_use_pos as usize].forward
    };
    let top_pc = bow_pcurve(&rec.faces[1].surface, top_forward);
    if let Loop::Edges { edges } = &mut rec.faces[1].loops[0] {
        edges[top_use_pos as usize] = OrientedEdge {
            edge: e_bow,
            forward: top_forward,
            pcurve: top_pc.into(),
        };
    }
    // Straight edge now used by front face (face 2) and sliver face instead of top face (face 1).
    let straight_sliver_forward = top_forward;
    if let Some(u) = rec.edges[e_straight].uses.iter_mut().find(|u| u.face == 1) {
        u.face = sliver_face_idx;
        u.r#loop = 0;
        u.position = 0;
        u.upper = !straight_sliver_forward;
    }
    rec.edges[e_straight]
        .uses
        .sort_by_key(|u| (u.face, u.r#loop, u.position));

    let sliver_surf = rec.faces[1].surface.clone();
    let sliver_bow_forward = !top_forward;
    let sliver_straight_pc = {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = sliver_surf
        else {
            unreachable!()
        };
        let uv = |p: [f64; 3]| [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)];
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![uv(p_a), uv(p_b)],
        }
    };
    let sliver_bow_pc = bow_pcurve(&sliver_surf, sliver_bow_forward);

    rec.edges.push(Edge {
        nurbs: None,
        curve: Curve::Spline {
            knots: knots.clone(),
            points: cpts3,
        },
        interval: [0.0, 1.0],
        vertices: [v_a, v_b],
        tolerance: tols.edge,
        uses: vec![
            EdgeUseRef {
                face: 1,
                r#loop: 0,
                position: top_use_pos,
                upper: !top_forward,
            },
            EdgeUseRef {
                face: sliver_face_idx,
                r#loop: 0,
                position: 1,
                upper: !sliver_bow_forward,
            },
        ],
    });
    rec.faces.push(Face {
        nurbs: None,
        surface: sliver_surf,
        domain: [[0.0, 10.0], [0.0, 2.0 * bow.abs()]],
        loops: vec![Loop::Edges {
            edges: vec![
                OrientedEdge {
                    edge: e_straight as u32,
                    forward: straight_sliver_forward,
                    pcurve: sliver_straight_pc.into(),
                },
                OrientedEdge {
                    edge: e_bow,
                    forward: sliver_bow_forward,
                    pcurve: sliver_bow_pc.into(),
                },
            ],
        }],
    });
    if let Shell::Faces { faces, .. } = &mut rec.shells[0] {
        faces.push(OrientedFace {
            face: sliver_face_idx,
            forward: true,
        });
    }
    // Canonicalize edge order (first appearance across faces -> loops -> uses) and rebuild uses.
    let mut edge_map = vec![usize::MAX; rec.edges.len()];
    let mut new_edges = Vec::with_capacity(rec.edges.len());
    for f in &mut rec.faces {
        for l in &mut f.loops {
            if let Loop::Edges { edges } = l {
                for oe in edges {
                    let old = oe.edge as usize;
                    if edge_map[old] == usize::MAX {
                        edge_map[old] = new_edges.len();
                        let mut e = rec.edges[old].clone();
                        e.uses.clear();
                        new_edges.push(e);
                    }
                    oe.edge = edge_map[old] as u32;
                }
            }
        }
    }
    for (fi, f) in rec.faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            if let Loop::Edges { edges } = l {
                for (pi, oe) in edges.iter().enumerate() {
                    new_edges[oe.edge as usize].uses.push(EdgeUseRef {
                        face: fi as u32,
                        r#loop: li as u32,
                        position: pi as u32,
                        upper: !oe.forward,
                    });
                }
            }
        }
    }
    rec.edges = new_edges;
    rec
}

#[test]
fn partially_coincident_multi_edge_wedge_heals_without_short_edges() {
    let rec = partial_wedge_box(1.5e-4, TOLS);
    let (body, _) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(before.contains(&34) && !before.contains(&7), "{before:?}");
    let report = heals(&rec, [6, 14, 10]);
    assert!(report.collapsed_faces >= 1, "{report:?}");
    assert!(report.refused.is_empty(), "{report:?}");
}

/// At this offset the split with the wedge's interior vertex left in place is refused, and the
/// heal folds the wedge by first moving that vertex onto the midpoint of its gap to the long
/// edge (the snap `partial_coincidence` adds before the certified split of `coincident_edges`).
#[test]
fn partially_coincident_wedge_heals_after_moving_its_vertex_to_the_gap_midpoint() {
    let rec = partial_wedge_box(3.0e-4, TOLS);
    let (body, _) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(before.contains(&34) && !before.contains(&7), "{before:?}");
    let report = heals(&rec, [6, 14, 10]);
    assert!(report.collapsed_faces >= 1, "{report:?}");
    assert!(report.refused.is_empty(), "{report:?}");
}

#[test]
fn two_edge_curved_sliver_lens_heals_to_valid_solid_without_tolerance_growth() {
    let rec = two_edge_bowed_lens_box(1.5e-4, TOLS);
    let (body, _) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(
        before.contains(&33) || before.contains(&34),
        "expected coincident/partial failure before heal, got {before:?}"
    );
    let report = heals(&rec, [6, 12, 8]);
    assert_eq!(report.collapsed_faces, 1, "{report:?}");
    assert!(report.refused.is_empty(), "{report:?}");
}

#[test]
fn partially_coincident_wedge_past_tolerance_is_refused() {
    let rec = partial_wedge_box(1.5e-3, TOLS);
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(healed.is_none() && !report.kept, "{report:?}");
}

#[test]
fn two_edge_coincident_sliver_with_wide_vertex_tolerance_heals() {
    let tols = Tols {
        body: 2.0e-3,
        edge: 2.0e-3,
        vertex: 4.5e-3,
    };
    let bow = 2.2e-3;
    let mut rec = two_edge_bowed_lens_box(bow, tols);
    // Use a cubic arc whose interior control points sit at `+bow` (2.2e-3, > edge_tol = 2.0e-3
    // and < xsect_tol = 4.0e-3) so `#33` flags the pair while keeping the straight edge
    // within `0.5 * edge_tol` of both adjacent faces.
    let bow_edge_idx = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Spline { .. }))
        .unwrap();
    let [va, vb] = rec.edges[bow_edge_idx].vertices;
    let pa = rec.vertices[va as usize].point;
    let pb = rec.vertices[vb as usize].point;
    let cpts3 = vec![
        pa,
        [pa[0] + (pb[0] - pa[0]) / 3.0, bow, 10.0],
        [pa[0] + 2.0 * (pb[0] - pa[0]) / 3.0, bow, 10.0],
        pb,
    ];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    rec.edges[bow_edge_idx].curve = Curve::Spline {
        knots: knots.clone(),
        points: cpts3.clone(),
    };
    let uv_on = |surface: &Surface, p: [f64; 3]| -> [f64; 2] {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = *surface
        else {
            unreachable!()
        };
        [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)]
    };
    for face in &mut rec.faces {
        if let Loop::Edges { edges } = &mut face.loops[0] {
            for oe in edges {
                if oe.edge as usize == bow_edge_idx {
                    oe.pcurve = Curve2::Spline {
                        knots: knots.clone(),
                        points: cpts3.iter().map(|&p| uv_on(&face.surface, p)).collect(),
                    }
                    .into();
                }
            }
        }
    }
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    let before = check.failed_tests();
    assert!(
        before.contains(&33),
        "expected #33 before heal, got {before:?}:\n{}",
        check.text
    );

    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    assert_eq!(report.collapsed_faces, 1, "{report:?}");
    assert_eq!(report.after.as_ref().map(|a| a.failures), Some(0));
    let healed = healed.unwrap().body;
    healed.check_solid().unwrap();
    let (rec_before, _) = body.to_record().unwrap();
    let (rec_after, _) = healed.to_record().unwrap();
    no_tolerance_grew(&rec_before, &rec_after, 4.5e-3);
}

#[test]
fn two_edge_orthogonal_bowed_sliver_resolved_by_blended_midline_heals() {
    let tols = Tols {
        body: 4.0e-3,
        edge: 4.0e-3,
        vertex: 4.0e-3,
    };
    let bow = 1.5e-3;
    let mut rec = two_edge_bowed_lens_box(bow, tols);
    // Give the two edges orthogonal cubic bows (`-bow` in z vs `+bow` in y) so pair distance is
    // 2.12e-3 (> zone tol 2.0e-3, < xsect_tol 4.0e-3), neither edge clears both adjacent faces
    // within 0.5*zone tol (1.0e-3), and the blended midline certifies on both.
    let front_edge_idx = rec
        .edges
        .iter()
        .position(|e| {
            matches!(
                e.curve,
                Curve::Line { start, end }
                    if (start == [0.0, 0.0, 10.0] && end == [10.0, 0.0, 10.0])
                        || (start == [10.0, 0.0, 10.0] && end == [0.0, 0.0, 10.0])
            )
        })
        .unwrap();
    let bow_edge_idx = rec
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Spline { .. }))
        .unwrap();
    let [va, vb] = rec.edges[front_edge_idx].vertices;
    let pa = rec.vertices[va as usize].point;
    let pb = rec.vertices[vb as usize].point;
    let dx1 = pa[0] + (pb[0] - pa[0]) / 3.0;
    let dx2 = pa[0] + 2.0 * (pb[0] - pa[0]) / 3.0;
    let front_pts = [pa, [dx1, 0.0, 10.0 - bow], [dx2, 0.0, 10.0 - bow], pb];
    let bow_pts = [pa, [dx1, bow, 10.0], [dx2, bow, 10.0], pb];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    rec.edges[front_edge_idx].curve = Curve::Spline {
        knots: knots.clone(),
        points: front_pts.to_vec(),
    };
    rec.edges[front_edge_idx].interval = [0.0, 1.0];
    rec.edges[bow_edge_idx].curve = Curve::Spline {
        knots: knots.clone(),
        points: bow_pts.to_vec(),
    };
    rec.edges[bow_edge_idx].interval = [0.0, 1.0];
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    rec.faces[6].surface = Surface::Plane {
        origin: [0.0, 0.0, 10.0],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, s2, s2],
    };
    rec.faces[6].domain = [[-0.02, 10.02], [-0.02, 0.02]];
    rec.faces[1].domain = [[-0.02, 10.02], [-0.02, 10.02]];
    rec.faces[2].domain = [[-0.02, 10.02], [-0.02, 10.02]];
    let uv_on = |surface: &Surface, p: [f64; 3]| -> [f64; 2] {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = *surface
        else {
            unreachable!()
        };
        [dot(sub(p, origin), u_axis), dot(sub(p, origin), v_axis)]
    };
    for face in &mut rec.faces {
        if let Loop::Edges { edges } = &mut face.loops[0] {
            for oe in edges {
                if oe.edge as usize == front_edge_idx {
                    oe.pcurve = Curve2::Spline {
                        knots: knots.clone(),
                        points: front_pts.iter().map(|&p| uv_on(&face.surface, p)).collect(),
                    }
                    .into();
                } else if oe.edge as usize == bow_edge_idx {
                    oe.pcurve = Curve2::Spline {
                        knots: knots.clone(),
                        points: bow_pts.iter().map(|&p| uv_on(&face.surface, p)).collect(),
                    }
                    .into();
                }
            }
        }
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    let before = check.failed_tests();
    assert!(
        before.contains(&33),
        "expected #33 before heal, got {before:?}:\n{}",
        check.text
    );

    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    assert_eq!(report.collapsed_faces, 1, "{report:?}");
    assert_eq!(report.after.as_ref().map(|a| a.failures), Some(0));
    let healed = healed.unwrap().body;
    healed.check_solid().unwrap();
    let (rec_before, _) = body.to_record().unwrap();
    let (rec_after, _) = healed.to_record().unwrap();
    no_tolerance_grew(&rec_before, &rec_after, 4.0e-3);
}

#[test]
fn degenerate_boundary_trim_pole_span_heals() {
    let tols = Tols {
        body: 1.0e-4,
        edge: 1.0e-4,
        vertex: 1.0e-4,
    };
    let mut rec = polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        tols,
    );
    // Give face 0's first edgeuse a quadratic 2D trim with a tiny 5e-8 leading Bézier span
    // whose control points collapse within 1e-6 (triggering SmBSplineCurve::Test #15).
    if let Loop::Edges { edges } = &mut rec.faces[0].loops[0] {
        let Curve2::Spline { points, .. } = &*edges[0].pcurve else {
            unreachable!()
        };
        let p0 = points[0];
        let p1 = points[1];
        let dir = [p1[0] - p0[0], p1[1] - p0[1]];
        let len = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        let u = [dir[0] / len, dir[1] / len];
        let eps = 5.0e-8;
        let q1 = [p0[0] + 0.5 * eps * u[0], p0[1] + 0.5 * eps * u[1]];
        let q2 = [p0[0] + eps * u[0], p0[1] + eps * u[1]];
        let q3 = [0.5 * (q2[0] + p1[0]), 0.5 * (q2[1] + p1[1])];
        edges[0].pcurve = Curve2::Spline {
            knots: vec![0.0, 0.0, 0.0, eps, eps, 1.0, 1.0, 1.0],
            points: vec![p0, q1, q2, q3, p1],
        }
        .into();
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = failed(&body);
    assert!(
        before.contains(&15),
        "expected #15 before heal, got {before:?}"
    );

    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    assert_eq!(report.after.as_ref().map(|a| a.failures), Some(0));
    let healed = healed.unwrap().body;
    healed.check_solid().unwrap();
    let (rec_before, _) = body.to_record().unwrap();
    let (rec_after, _) = healed.to_record().unwrap();
    no_tolerance_grew(&rec_before, &rec_after, 1.0e-4);
    assert!((healed.volume(1e-6).unwrap() - 1000.0).abs() < 1e-3);
}

#[test]
fn oversized_tolerances_on_stepped_body_tighten_for_partial_and_loop() {
    // 10 x 10 x 10 block with a 2 x 2 x 10 through-hole placed 0.01 mm from the front face
    // (`y in [0.01, 2.01]`), imported with oversized 0.03 mm uniform tolerances so `SmFace::Test #34`
    // flags the parallel outer/inner loop edges (`0.01 mm` apart) while all edges are >= 2.0 mm.
    let clean_tols = Tols {
        body: 1.0e-5,
        edge: 1.0e-5,
        vertex: 1.0e-5,
    };
    let outer_rec = polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let hole_rec = polyhedron(
        &[
            [4.0, 0.01, -1.0],
            [6.0, 0.01, -1.0],
            [6.0, 2.01, -1.0],
            [4.0, 2.01, -1.0],
            [4.0, 0.01, 11.0],
            [6.0, 0.01, 11.0],
            [6.0, 2.01, 11.0],
            [4.0, 2.01, 11.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let (outer, _) = Body::from_record(&outer_rec, true).unwrap();
    let (hole, _) = Body::from_record(&hole_rec, true).unwrap();
    let diff = solidcore_ops::boolean::boolean(outer, hole, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (mut rec, _) = diff.to_record().unwrap();
    rec.tolerance = 0.03;
    for v in &mut rec.vertices {
        v.tolerance = 0.03;
    }
    for e in &mut rec.edges {
        e.tolerance = 0.03;
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    let before = check.failed_tests();
    assert!(
        before.contains(&34),
        "expected #34 before heal, got {before:?}:\n{}",
        check.text
    );

    let v0 = body.volume(1e-6).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    assert_eq!(report.after.as_ref().map(|a| a.failures), Some(0));
    let healed = healed.unwrap().body;
    healed.check_solid().unwrap();
    let (rec_before, _) = body.to_record().unwrap();
    let (rec_after, _) = healed.to_record().unwrap();
    no_tolerance_grew(&rec_before, &rec_after, 0.03);
    assert!(rec_after.tolerance < rec_before.tolerance);
    assert!((healed.volume(1e-6).unwrap() - v0).abs() < 1e-6);
}

/// A 40 x 20 x 5 block with a slot `width` wide cut 4 deep into its `x = 0` face over `z`, whose
/// edges and corners alone are given the tolerance `loose`; the body's own stays `1e-5`.
fn block_with_a_loose_slot(width: f64, z: [f64; 2], loose: f64) -> Record {
    let tols = Tols {
        body: 1.0e-5,
        edge: 1.0e-5,
        vertex: 1.0e-5,
    };
    let block = |lo: [f64; 3], hi: [f64; 3]| {
        let corners = [
            [lo[0], lo[1], lo[2]],
            [hi[0], lo[1], lo[2]],
            [hi[0], hi[1], lo[2]],
            [lo[0], hi[1], lo[2]],
            [lo[0], lo[1], hi[2]],
            [hi[0], lo[1], hi[2]],
            [hi[0], hi[1], hi[2]],
            [lo[0], hi[1], hi[2]],
        ];
        let sides: [&[usize]; 6] = [
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ];
        Body::from_record(&polyhedron(&corners, &sides, tols), true)
            .unwrap()
            .0
    };
    let plate = block([0.0, 0.0, 0.0], [40.0, 20.0, 5.0]);
    let slot = block([-1.0, 10.0, z[0]], [4.0, 10.0 + width, z[1]]);
    let cut = solidcore_ops::boolean::boolean(plate, slot, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (mut rec, _) = cut.to_record().unwrap();
    let at_slot: Vec<bool> = rec
        .vertices
        .iter()
        .map(|v| v.point[0] < 5.0 && (v.point[1] - 10.0).abs() < 0.1)
        .collect();
    for e in &mut rec.edges {
        if e.vertices.iter().all(|&v| at_slot[v as usize]) {
            e.tolerance = loose;
        }
    }
    for (v, _) in rec.vertices.iter_mut().zip(&at_slot).filter(|(_, at)| **at) {
        v.tolerance = loose;
    }
    rec
}

/// Edges looser than the slot they bound read as coincident (`SmFace` #34) and their trims as
/// having no length (`SmEdgeuse` #11), though the body's own tolerance is fine: lowering them to
/// their proved widths clears both, and no point, curve or volume changes.
#[test]
fn a_few_edges_looser_than_the_slot_they_bound_tighten() {
    for (width, z) in [(1.0e-3, [1.0, 4.0]), (1.0e-3, [-1.0, 6.0])] {
        let rec = block_with_a_loose_slot(width, z, 2.0e-3);
        let (body, order) = Body::from_record(&rec, true).unwrap();
        let before = body.check(CheckLevel::All).unwrap().failed_tests();
        assert!(before.contains(&34) && before.contains(&11), "{before:?}");
        let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
        assert!(report.kept, "{report:?}");
        assert_eq!(report.after.as_ref().map(|a| a.failures), Some(0));
        let healed = healed.unwrap().body;
        healed.check_solid().unwrap();
        let (after, _) = healed.to_record().unwrap();
        no_tolerance_grew(&rec, &after, 0.0);
        assert_eq!(after.tolerance, rec.tolerance);
        assert_eq!(after.faces.len(), rec.faces.len());
        let deep = z[1].min(5.0) - z[0].max(0.0);
        let volume = 4000.0 - 4.0 * width * deep;
        assert!((healed.volume(1e-6).unwrap() - volume).abs() < 1e-6);
    }
}

#[test]
fn oversized_sub_centi_tolerances_tighten_for_partial_and_loop() {
    // Same geometry pattern as `oversized_tolerances_on_stepped_body_tighten_for_partial_and_loop`
    // scaled down below 1e-2 (spacing = 0.002 mm, oversized tol = 0.005 mm).
    let clean_tols = Tols {
        body: 1.0e-5,
        edge: 1.0e-5,
        vertex: 1.0e-5,
    };
    let outer_rec = polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let hole_rec = polyhedron(
        &[
            [4.0, 0.002, -1.0],
            [6.0, 0.002, -1.0],
            [6.0, 2.002, -1.0],
            [4.0, 2.002, -1.0],
            [4.0, 0.002, 11.0],
            [6.0, 0.002, 11.0],
            [6.0, 2.002, 11.0],
            [4.0, 2.002, 11.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let (outer, _) = Body::from_record(&outer_rec, true).unwrap();
    let (hole, _) = Body::from_record(&hole_rec, true).unwrap();
    let diff = solidcore_ops::boolean::boolean(outer, hole, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (mut rec, _) = diff.to_record().unwrap();
    rec.tolerance = 0.005;
    for v in &mut rec.vertices {
        v.tolerance = 0.005;
    }
    for e in &mut rec.edges {
        e.tolerance = 0.005;
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    assert!(
        check.failed_tests().contains(&34),
        "expected #34 before heal:\n{}",
        check.text
    );

    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    assert_eq!(report.after.as_ref().map(|a| a.failures), Some(0));
    let healed = healed.unwrap().body;
    healed.check_solid().unwrap();
    let (rec_after, _) = healed.to_record().unwrap();
    no_tolerance_grew(&rec, &rec_after, 1.0e-5);
    assert!(rec_after.tolerance < rec.tolerance);
    assert!(rec_after.edges.iter().any(|e| e.tolerance < 0.005));
    assert!(rec_after.vertices.iter().any(|v| v.tolerance < 0.005));
    let (rt_body, _) = Body::from_record(&rec_after, true).unwrap();
    assert!(
        rt_body.check(CheckLevel::All).unwrap().is_valid(),
        "round-tripped record must stay valid without tolerance re-inflation"
    );
}

#[test]
fn oversized_tolerances_tighten_past_tenth_to_clear_face34_without_edge_inflation() {
    // Wall spacing = 3.0e-4 mm while imported zone tolerance = 6.0e-3 mm (`0.012` record
    // intersection tolerance), twenty times the spacing: clearing `SmFace::Test #34` needs the
    // walls' edges at their proved widths, far under a tenth of the import's, without inflating
    // clean edges.
    let clean_tols = Tols {
        body: 1.0e-5,
        edge: 1.0e-5,
        vertex: 1.0e-5,
    };
    let outer_rec = polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let hole_rec = polyhedron(
        &[
            [4.0, 0.0003, -1.0],
            [6.0, 0.0003, -1.0],
            [6.0, 2.0003, -1.0],
            [4.0, 2.0003, -1.0],
            [4.0, 0.0003, 11.0],
            [6.0, 0.0003, 11.0],
            [6.0, 2.0003, 11.0],
            [4.0, 2.0003, 11.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let (outer, _) = Body::from_record(&outer_rec, true).unwrap();
    let (hole, _) = Body::from_record(&hole_rec, true).unwrap();
    let diff = solidcore_ops::boolean::boolean(outer, hole, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (mut rec, _) = diff.to_record().unwrap();
    rec.tolerance = 0.012;
    for v in &mut rec.vertices {
        v.tolerance = 0.012;
    }
    for e in &mut rec.edges {
        e.tolerance = 0.012;
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    assert!(
        check.failed_tests().contains(&34),
        "expected #34 before heal:\n{}",
        check.text
    );

    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    assert_eq!(
        report.after.as_ref().map(|a| a.failures),
        Some(0),
        "{report:?}"
    );
    let healed = healed.unwrap().body;
    healed.check_solid().unwrap();
    let (rec_after, _) = healed.to_record().unwrap();
    no_tolerance_grew(&rec, &rec_after, 1.0e-5);
    assert!(rec_after.tolerance < rec.tolerance);
    assert!(rec_after.edges.iter().any(|e| e.tolerance < 0.012));
    assert!(rec_after.vertices.iter().any(|v| v.tolerance < 0.012));
    let (rt_body, _) = Body::from_record(&rec_after, true).unwrap();
    assert!(
        rt_body.check(CheckLevel::All).unwrap().is_valid(),
        "round-tripped record must stay valid"
    );
}

#[test]
fn oversized_tolerances_preserve_cusp_edge_while_clearing_face34() {
    // Wall spacing = 3.0e-4 mm with imported zone tolerance = 6.0e-3 mm (`0.012` record tol),
    // while an unrelated back edge carries a small-radius spline hook failing Test #14/#13.
    // Tightening must clear #34 without crushing the cusp edge's tolerance below its hook deviation.
    let clean_tols = Tols {
        body: 1.0e-5,
        edge: 1.0e-5,
        vertex: 1.0e-5,
    };
    let outer_rec = polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let hole_rec = polyhedron(
        &[
            [4.0, 0.0003, -1.0],
            [6.0, 0.0003, -1.0],
            [6.0, 2.0003, -1.0],
            [4.0, 2.0003, -1.0],
            [4.0, 0.0003, 11.0],
            [6.0, 0.0003, 11.0],
            [6.0, 2.0003, 11.0],
            [4.0, 2.0003, 11.0],
        ],
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
        clean_tols,
    );
    let (outer, _) = Body::from_record(&outer_rec, true).unwrap();
    let (hole, _) = Body::from_record(&hole_rec, true).unwrap();
    let diff = solidcore_ops::boolean::boolean(outer, hole, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (mut rec, _) = diff.to_record().unwrap();

    // Inject a 3D spline hook onto the unrelated back-top edge (y=10, z=10, x in [0, 10])
    // keeping its endpoint tangent along (x=10, y=10, z=10).
    let ei = rec
        .edges
        .iter()
        .position(|e| match e.curve {
            Curve::Line { start, end } => {
                (start[1] - 10.0).abs() < 1e-9
                    && (end[1] - 10.0).abs() < 1e-9
                    && (start[2] - 10.0).abs() < 1e-9
                    && (end[2] - 10.0).abs() < 1e-9
            }
            _ => false,
        })
        .expect("back-top edge") as u32;
    let Curve::Line { start: a, end: b } = rec.edges[ei as usize].curve else {
        unreachable!()
    };
    let dir = sub(b, a);
    let pt_along = |s: f64, dz: f64| -> [f64; 3] {
        [a[0] + s * dir[0], a[1] + s * dir[1], a[2] + s * dir[2] + dz]
    };
    let knots = vec![
        -0.1, -0.1, -0.1, -0.1, -0.02, -0.02, -0.004, -0.004, -0.002, -0.002, 0.0, 0.0, 0.0, 0.0,
    ];
    let pts = vec![
        pt_along(0.0, 0.0),
        pt_along(0.28, 0.0),
        pt_along(0.62, 0.0),
        pt_along(0.995, 0.0),
        pt_along(0.9985, 0.0),
        pt_along(0.9998, 0.0005),
        pt_along(1.00035, 0.0009),
        pt_along(1.00025, 0.0006),
        pt_along(1.0001, 0.0002),
        pt_along(1.0, 0.0),
    ];
    rec.edges[ei as usize].interval = [-0.1, 0.0];
    rec.edges[ei as usize].curve = Curve::Spline {
        knots: knots.clone(),
        points: pts.clone(),
    };
    // Update the y=10 face pcurve too so the 2D UV trim stays within edge tolerance.
    for face in &mut rec.faces {
        if let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = &face.surface
        {
            let uv = |p: [f64; 3]| -> [f64; 2] {
                let d = sub(p, *origin);
                [dot(d, *u_axis), dot(d, *v_axis)]
            };
            let pts2: Vec<[f64; 2]> = pts.iter().map(|&p| uv(p)).collect();
            for l in &mut face.loops {
                if let Loop::Edges { edges } = l {
                    for oe in edges {
                        if oe.edge == ei {
                            oe.pcurve = Curve2::Spline {
                                knots: knots.clone(),
                                points: pts2.clone(),
                            }
                            .into();
                        }
                    }
                }
            }
        }
    }

    rec.tolerance = 0.012;
    for v in &mut rec.vertices {
        v.tolerance = 0.012;
    }
    for e in &mut rec.edges {
        e.tolerance = 0.012;
    }

    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(before.failed_tests().contains(&34), "{}", before.text);
    assert!(before.failed_tests().contains(&14), "{}", before.text);

    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(report.kept, "{report:?}");
    let after_tol = report.after.as_ref().unwrap();
    assert!(
        !after_tol.failed_tests().contains(&34),
        "{}",
        after_tol.text
    );

    let healed_body = healed.unwrap().body;
    let (cusp_rec, _) = healed_body.to_record().unwrap();
    no_tolerance_grew(&rec, &cusp_rec, 1.0e-5);
    // The cusp edge keeps the width its certificate proves, which covers the hook: the record
    // holds twice the zone tolerance, and the hook stands up to 9e-4 off the line.
    assert!(
        cusp_rec.edges[ei as usize].tolerance >= 2.0 * 9.0e-4,
        "cusp edge tolerance was crushed: {}",
        cusp_rec.edges[ei as usize].tolerance
    );
    assert!(
        cusp_rec.edges.iter().any(|e| e.tolerance < 0.012),
        "expected at least one non-cusp edge to tighten below 0.012"
    );
}

/// A caller that runs a heal's work beside it on a thread of its own ([`solidcore_ops::heal::Join`]).
struct OnAThread;

impl solidcore_ops::heal::Join for OnAThread {
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
        std::thread::scope(|s| {
            let beside = s.spawn(there);
            here();
            beside.join().unwrap();
        });
    }
}

/// A caller that never runs the work beside: the heal works it out itself.
struct NotBeside;

impl solidcore_ops::heal::Join for NotBeside {
    fn join(&self, here: &mut dyn FnMut(), _there: &mut (dyn FnMut() + Send)) {
        here();
    }
}

/// The tolerance heal and the cusp heal, given a caller that runs their check and the proof of
/// their result beside their edit (or one that does not run it), answer as without: the same
/// report, record and face sources, for a body they heal, one they heal nothing on (the work
/// beside is then dropped), and one that passes.
#[test]
fn a_heal_whose_check_is_worked_out_beside_it_answers_as_without() {
    let bodies = [
        hair_step_box(3e-4, TOLS),
        hair_step_box_with_cap(3e-4, TOLS),
        polyhedron(&box_corners(10.0, 10.0, 10.0), BOX_CYCLES, TOLS),
    ];
    for rec in bodies {
        let (body, order) = Body::from_record(&rec, true).unwrap();
        let alone = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
        // With no work beside anywhere (a stop that counts its polls declines the kernel's
        // workers too): the same answer.
        let counted = solidcore_ops::cancel::CancelToken::after_polls(u64::MAX);
        let serial = solidcore_ops::cancel::within(&counted, || {
            solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap()
        });
        assert_eq!(serial.1, alone.1);
        assert_eq!(
            serial.0.as_ref().map(|h| (&h.record, &h.face_source)),
            alone.0.as_ref().map(|h| (&h.record, &h.face_source))
        );
        for join in [&OnAThread as &dyn solidcore_ops::heal::Join, &NotBeside] {
            let beside =
                solidcore_ops::heal::heal_tolerance_defects_beside(&body, &order, Some(join))
                    .unwrap();
            assert_eq!(beside.1, alone.1);
            assert_eq!(
                beside.0.as_ref().map(|h| (&h.record, &h.face_source)),
                alone.0.as_ref().map(|h| (&h.record, &h.face_source))
            );
        }
        let alone = solidcore_ops::heal::heal_curve_cusps(&body, &order).unwrap();
        for join in [&OnAThread as &dyn solidcore_ops::heal::Join, &NotBeside] {
            let beside =
                solidcore_ops::heal::heal_curve_cusps_beside(&body, &order, Some(join)).unwrap();
            assert_eq!(beside.1, alone.1);
            assert_eq!(
                beside.0.as_ref().map(|h| (&h.record, &h.face_source)),
                alone.0.as_ref().map(|h| (&h.record, &h.face_source))
            );
        }
    }
}

/// [`OnAThread`], counting the times a heal asks for it.
#[derive(Default)]
struct Counted(std::sync::atomic::AtomicUsize);

impl solidcore_ops::heal::Join for Counted {
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        OnAThread.join(here, there);
    }
}

/// Work beside a heal would spend a fuel tank of its own, so under a fuel limit neither heal asks
/// its caller for any: each answers as without a caller that runs it, and runs out of fuel at the
/// same limit.
#[test]
fn a_heal_under_a_fuel_limit_asks_for_no_work_beside_it() {
    use solidcore_ops::fuel::{within, Fuel};
    use solidcore_ops::heal::{
        heal_curve_cusps_beside, heal_tolerance_defects_beside, HealedBody, Join,
    };
    use solidcore_ops::Error;

    type Told = Result<(bool, String), Error>;
    fn told<R: std::fmt::Debug>(made: Result<(Option<HealedBody>, R), Error>) -> Told {
        made.map(|(healed, report)| {
            let healed = healed.map(|h| (h.record, h.face_source));
            (healed.is_some(), format!("{healed:?} {report:?}"))
        })
    }
    let (wide, wide_order) = Body::from_record(&hair_step_box(3e-4, TOLS), true).unwrap();
    let (hooked, hooked_order) = Body::from_record(&cube_with_a_hooked_edge(), true).unwrap();
    let tolerances =
        |join: Option<&dyn Join>| told(heal_tolerance_defects_beside(&wide, &wide_order, join));
    let cusps =
        |join: Option<&dyn Join>| told(heal_curve_cusps_beside(&hooked, &hooked_order, join));

    for heal in [&tolerances as &dyn Fn(Option<&dyn Join>) -> Told, &cusps] {
        let beside = |fuel| {
            let join = Counted::default();
            let made = within(fuel, || heal(Some(&join)));
            (made, join.0.into_inner())
        };
        let alone = |limit| within(Fuel::Limit(limit), || heal(None));
        let runs_out = |limit| matches!(alone(limit), Err(Error::OutOfFuel { .. }));
        // the least limit the heal fits in
        let (mut short, mut fits) = (0, 1);
        while runs_out(fits) {
            (short, fits) = (fits, 2 * fits);
        }
        while fits - short > 1 {
            let mid = (short + fits) / 2;
            if runs_out(mid) {
                short = mid;
            } else {
                fits = mid;
            }
        }
        let whole = alone(fits);
        assert!(whole.as_ref().unwrap().0, "healed at the limit {fits}");
        for limit in [1, short / 2, short, fits, 2 * fits] {
            assert_eq!(
                beside(Fuel::Limit(limit)),
                (alone(limit), 0),
                "limit {limit}"
            );
        }
        assert_eq!(beside(Fuel::Unlimited), (whole, 1));
    }
}
