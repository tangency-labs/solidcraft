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
                },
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
        };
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
    // tops, so a squeeze would have to grow one; it is refused, with why, and nothing is kept
    let low = hair_step_box(
        3e-4,
        Tols {
            body: 1e-5,
            edge: 1e-3,
            vertex: 1e-5,
        },
    );
    let (body, order) = Body::from_record(&low, true).unwrap();
    let (healed, report) = solidcore_ops::heal::heal_tolerance_defects(&body, &order).unwrap();
    assert!(healed.is_none() && !report.kept, "{report:?}");
    assert!(
        report
            .refused
            .iter()
            .any(|r| r.contains("off a face around it")),
        "{report:?}"
    );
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
        };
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
        edges[u.position as usize].pcurve = pcurve;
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
            let Curve2::Spline { points, knots } = &mut edges[u.position as usize].pcurve else {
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
        }) = &mut nurbs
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
                };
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
    assert!(healed
        .face_source
        .iter()
        .all(|&i| i < partial_rec.faces.len()));
    no_tolerance_grew(&partial_rec, &healed.record, 1e-6);

    // 2. Clean body untouched, cancellation, and invalid face order.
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

fn full_cylinder_nurbs(frame: &solidcore_record::brep::Frame, r: f64, h: f64) -> Surface {
    use std::f64::consts::FRAC_1_SQRT_2;
    let ring = [
        ([r, 0.0], 1.0),
        ([r, r], FRAC_1_SQRT_2),
        ([0.0, r], 1.0),
        ([-r, r], FRAC_1_SQRT_2),
        ([-r, 0.0], 1.0),
        ([-r, -r], FRAC_1_SQRT_2),
        ([0.0, -r], 1.0),
        ([r, -r], FRAC_1_SQRT_2),
        ([r, 0.0], 1.0),
    ];
    let o = frame.origin;
    let x = frame.x_axis;
    let y = frame.y_axis;
    let z = cross(x, y);
    let pt = |lx: f64, ly: f64, lz: f64, w: f64| -> [f64; 4] {
        [
            (o[0] + lx * x[0] + ly * y[0] + lz * z[0]) * w,
            (o[1] + lx * x[1] + ly * y[1] + lz * z[1]) * w,
            (o[2] + lx * x[2] + ly * y[2] + lz * z[2]) * w,
            w,
        ]
    };
    let homogeneous: Vec<Vec<[f64; 4]>> = ring
        .into_iter()
        .map(|([lx, ly], w)| vec![pt(lx, ly, 0.0, w), pt(lx, ly, h, w)])
        .collect();
    Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        v_knots: vec![0.0, 0.0, h, h],
        homogeneous,
    }
}

/// Rational Bezier parameter `u in [0, 4]` for angle `delta in [0, TAU]` on `full_cylinder_nurbs`.
fn quarter_u_for_angle(delta: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, SQRT_2, TAU};
    let wrapped = delta.rem_euclid(TAU);
    let q = (wrapped / FRAC_PI_2).floor().min(3.0);
    let phi = wrapped - q * FRAC_PI_2;
    if phi < 1e-12 {
        return q;
    }
    if (FRAC_PI_2 - phi) < 1e-12 {
        return q + 1.0;
    }
    let tan_phi = phi.tan();
    let b = SQRT_2 * (1.0 - tan_phi);
    let s = 0.5 * (-b + (b * b + 4.0 * tan_phi).sqrt());
    q + s / (1.0 + s)
}

fn circle_arc_nurbs(origin: [f64; 3], r: f64, span_angle: f64) -> Curve {
    // Valid for 0 < span_angle < PI (single quadratic rational Bezier segment on [0, span_angle]).
    let half = 0.5 * span_angle;
    let w1 = half.cos();
    let mid_r = r / w1;
    let mid_x = mid_r * half.cos();
    let mid_y = mid_r * half.sin();
    let p0 = [origin[0] + r, origin[1], origin[2], 1.0];
    let p1 = [
        (origin[0] + mid_x) * w1,
        (origin[1] + mid_y) * w1,
        origin[2] * w1,
        w1,
    ];
    let p2 = [
        origin[0] + r * span_angle.cos(),
        origin[1] + r * span_angle.sin(),
        origin[2],
        1.0,
    ];
    Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, span_angle, span_angle, span_angle],
        homogeneous: vec![p0, p1, p2],
    }
}

fn near_miss_cylinder_sector_record(seam_angle: f64, span_angle: f64) -> Record {
    use solidcore_record::brep::Frame;
    let tol = 1e-4;
    let r = 4.0;
    let h = 5.0;
    let p_at = |a: f64, z: f64| [r * a.cos(), r * a.sin(), z];
    let p00 = p_at(0.0, 0.0);
    let p10 = p_at(span_angle, 0.0);
    let p01 = p_at(0.0, h);
    let p11 = p_at(span_angle, h);
    let (sa, ca) = seam_angle.sin_cos();
    let cyl_frame = Frame {
        origin: [0.0, 0.0, 0.0],
        x_axis: [ca, sa, 0.0],
        y_axis: [-sa, ca, 0.0],
    };
    let bot_circle = Curve::Circle {
        frame: Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: r,
    };
    let top_circle = Curve::Circle {
        frame: Frame {
            origin: [0.0, 0.0, h],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: r,
    };
    let n_pc = 16usize;
    let arc_pcurve = |z: f64| -> Curve2 {
        let mut knots = vec![0.0, 0.0];
        for i in 1..n_pc {
            knots.push(span_angle * (i as f64 / n_pc as f64));
        }
        knots.extend([span_angle, span_angle]);
        let points = (0..=n_pc)
            .map(|i| {
                let a = span_angle * (i as f64 / n_pc as f64);
                [quarter_u_for_angle(a - seam_angle), z]
            })
            .collect();
        Curve2::Spline { knots, points }
    };
    let u0 = quarter_u_for_angle(0.0 - seam_angle);
    let u1 = quarter_u_for_angle(span_angle - seam_angle);
    let line_pc = |p: [f64; 2], q: [f64; 2]| Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![p, q],
    };
    Record {
        version: solidcore_record::brep::VERSION,
        tolerance: tol,
        vertices: vec![
            Vertex {
                point: p00,
                tolerance: tol,
            },
            Vertex {
                point: p10,
                tolerance: tol,
            },
            Vertex {
                point: p11,
                tolerance: tol,
            },
            Vertex {
                point: p01,
                tolerance: tol,
            },
        ],
        edges: vec![
            Edge {
                vertices: [0, 1],
                interval: [0.0, span_angle],
                tolerance: tol,
                curve: bot_circle,
                nurbs: Some(circle_arc_nurbs([0.0, 0.0, 0.0], r, span_angle)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                }],
            },
            Edge {
                vertices: [1, 2],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p10,
                    end: p11,
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 1,
                    upper: false,
                }],
            },
            Edge {
                vertices: [3, 2],
                interval: [0.0, span_angle],
                tolerance: tol,
                curve: top_circle,
                nurbs: Some(circle_arc_nurbs([0.0, 0.0, h], r, span_angle)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 2,
                    upper: true,
                }],
            },
            Edge {
                vertices: [0, 3],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p00,
                    end: p01,
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 3,
                    upper: true,
                }],
            },
        ],
        faces: vec![Face {
            surface: Surface::Cylinder {
                frame: cyl_frame.clone(),
                radius: r,
            },
            nurbs: Some(full_cylinder_nurbs(&cyl_frame, r, h)),
            domain: [[0.0, 4.0], [0.0, h]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: arc_pcurve(0.0),
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: line_pc([u1, 0.0], [u1, h]),
                    },
                    OrientedEdge {
                        edge: 2,
                        forward: false,
                        pcurve: arc_pcurve(h),
                    },
                    OrientedEdge {
                        edge: 3,
                        forward: false,
                        pcurve: line_pc([u0, 0.0], [u0, h]),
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
    }
}

#[test]
fn heal_seam_defects_rotates_near_miss_partial_cylinder() {
    use std::f64::consts::FRAC_PI_2;

    // Seam 1e-5 rad (0.04 mm? wait: 4.0 * 1e-5 = 4e-5 mm < 1e-4 edge tol) past the vertical edge -> SmFace::Test #36.
    let near_miss = near_miss_cylinder_sector_record(-1e-5, FRAC_PI_2);
    let (body, order) = Body::from_record(&near_miss, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        before.failed_tests().contains(&36),
        "expected #36, got:\n{}",
        before.text
    );

    let (healed, report) = solidcore_ops::heal::heal_seam_defects(&body, &order).unwrap();
    assert!(
        report.kept,
        "expected seam heal kept: why={:?} refused={:?}",
        report.why_not, report.refused
    );
    assert_eq!(report.rotated_faces, 1);
    let healed = healed.unwrap();
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert_eq!(after.failures, 0, "after failures:\n{}", after.text);
    no_tolerance_grew(&near_miss, &healed.record, 0.0);
}

fn wound_helix_cylinder_record(n_quarters: usize) -> Record {
    use solidcore_record::brep::Frame;
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, SQRT_2};

    let tol = 1e-4;
    let r = 3.0;
    let rise = 0.25;
    let h = rise * n_quarters as f64 + 1.0;
    let mut u_knots = vec![0.0; 3];
    let mut ring = Vec::new();
    for k in 0..n_quarters {
        let a0 = k as f64 * FRAC_PI_2;
        let a1 = (k + 1) as f64 * FRAC_PI_2;
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();
        if k == 0 {
            ring.push(([r * c0, r * s0], 1.0));
        }
        ring.push(([r * (c0 + c1), r * (s0 + s1)], FRAC_1_SQRT_2));
        ring.push(([r * c1, r * s1], 1.0));
        u_knots.extend(if k + 1 < n_quarters {
            vec![(k + 1) as f64; 2]
        } else {
            vec![(k + 1) as f64; 3]
        });
    }
    let homogeneous: Vec<Vec<[f64; 4]>> = ring
        .into_iter()
        .map(|([x, y], w)| vec![[x * w, y * w, 0.0, w], [x * w, y * w, h * w, w]])
        .collect();
    let nurbs = Surface::RationalSpline {
        u_knots,
        v_knots: vec![0.0, 0.0, h, h],
        homogeneous,
    };
    let eval_xy = |u: f64| -> [f64; 2] {
        let q = (u.floor() as usize).min(n_quarters - 1);
        let t = (u - q as f64).clamp(0.0, 1.0);
        let a0 = q as f64 * FRAC_PI_2;
        let (s0, c0) = a0.sin_cos();
        let mt = 1.0 - t;
        let w0 = mt * mt;
        let w1 = SQRT_2 * t * mt;
        let w2 = t * t;
        let denom = w0 + w1 + w2;
        let lx = (w0 + w1) / denom;
        let ly = (w1 + w2) / denom;
        [r * (lx * c0 - ly * s0), r * (lx * s0 + ly * c0)]
    };
    let seg_samples = n_quarters * 64;
    let make_helix_edge = |z0: f64| -> (Curve, Curve2, [f64; 3], [f64; 3]) {
        let knots: Vec<f64> = {
            let mut ks = vec![0.0; 2];
            for i in 1..seg_samples {
                ks.push(i as f64 / seg_samples as f64);
            }
            ks.extend([1.0; 2]);
            ks
        };
        let pts: Vec<[f64; 3]> = (0..=seg_samples)
            .map(|i| {
                let u = n_quarters as f64 * (i as f64 / seg_samples as f64);
                let [x, y] = eval_xy(u);
                [x, y, z0 + rise * u]
            })
            .collect();
        let p0 = pts[0];
        let p1 = pts[seg_samples];
        (
            Curve::Spline { knots, points: pts },
            Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![
                    [0.0, z0],
                    [n_quarters as f64, z0 + rise * n_quarters as f64],
                ],
            },
            p0,
            p1,
        )
    };
    let (low_c, low_pc, ls, le) = make_helix_edge(0.0);
    let (high_c, high_pc, hs, he) = make_helix_edge(0.5);
    let end_u = n_quarters as f64;
    let end_z0 = rise * end_u;
    Record {
        version: solidcore_record::brep::VERSION,
        tolerance: 0.01,
        vertices: vec![
            Vertex {
                point: ls,
                tolerance: tol,
            },
            Vertex {
                point: le,
                tolerance: tol,
            },
            Vertex {
                point: he,
                tolerance: tol,
            },
            Vertex {
                point: hs,
                tolerance: tol,
            },
        ],
        edges: vec![
            Edge {
                vertices: [0, 1],
                interval: [0.0, 1.0],
                tolerance: 0.01,
                curve: low_c,
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                }],
            },
            Edge {
                vertices: [1, 2],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line { start: le, end: he },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 1,
                    upper: false,
                }],
            },
            Edge {
                vertices: [3, 2],
                interval: [0.0, 1.0],
                tolerance: 0.01,
                curve: high_c,
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 2,
                    upper: true,
                }],
            },
            Edge {
                vertices: [0, 3],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line { start: ls, end: hs },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 3,
                    upper: true,
                }],
            },
        ],
        faces: vec![Face {
            surface: Surface::Cylinder {
                frame: Frame {
                    origin: [0.0, 0.0, 0.0],
                    x_axis: [1.0, 0.0, 0.0],
                    y_axis: [0.0, 1.0, 0.0],
                },
                radius: r,
            },
            nurbs: Some(nurbs),
            domain: [[0.0, end_u], [0.0, h]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: low_pc,
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: Curve2::Spline {
                            knots: vec![0.0, 0.0, 1.0, 1.0],
                            points: vec![[end_u, end_z0], [end_u, end_z0 + 0.5]],
                        },
                    },
                    OrientedEdge {
                        edge: 2,
                        forward: false,
                        pcurve: high_pc,
                    },
                    OrientedEdge {
                        edge: 3,
                        forward: false,
                        pcurve: Curve2::Spline {
                            knots: vec![0.0, 0.0, 1.0, 1.0],
                            points: vec![[0.0, 0.0], [0.0, 0.5]],
                        },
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
    }
}

#[test]
fn heal_seam_defects_leaves_clean_cylinder_untouched() {
    use solidcore_ops::body::make_cylinder;
    let body = make_cylinder([0.0, 0.0, 0.0], 4.0, 8.0).unwrap();
    let (_, order) = body.to_record().unwrap();
    let (healed, report) = solidcore_ops::heal::heal_seam_defects(&body, &order).unwrap();
    assert!(!report.kept);
    assert!(healed.is_none());
    assert_eq!(report.rotated_faces, 0);
    assert_eq!(report.split_faces, 0);
    assert_eq!(report.extended_wound_faces, 0);
}

#[test]
fn heal_seam_defects_extends_integer_turn_wound_cylinder() {
    // 3-turn (12-quarter) cylindrical helix whose u=0 and u=12 boundaries coincide (#29/#31/#6).
    let rec = wound_helix_cylinder_record(12);
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    let failed_ids = before.failed_tests();
    assert!(
        failed_ids.contains(&29) || failed_ids.contains(&31),
        "expected #29/#31 on 12-quarter wound cylinder, got:\n{}",
        before.text
    );

    let (healed, report) = solidcore_ops::heal::heal_seam_defects(&body, &order).unwrap();
    assert!(
        report.kept,
        "expected seam heal kept: why={:?} refused={:?}",
        report.why_not, report.refused
    );
    assert_eq!(report.extended_wound_faces, 1);
    let healed = healed.unwrap();
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        after.failures < before.failures,
        "before={} after={}\n{}",
        before.failures,
        after.failures,
        after.text
    );
    assert!(
        !after.failed_tests().contains(&29) && !after.failed_tests().contains(&31),
        "{}",
        after.text
    );
    no_tolerance_grew(&rec, &healed.record, 0.0);
}

#[test]
fn heal_seam_defects_rotates_periodic_bspline_surface() {
    use std::f64::consts::FRAC_PI_2;

    let mut rec = near_miss_cylinder_sector_record(-1e-5, FRAC_PI_2);
    for f in &mut rec.faces {
        f.surface = f.nurbs.take().expect("periodic nurbs form");
    }
    let (body, order) = Body::from_record(&rec, true).unwrap();
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        before.failed_tests().contains(&36),
        "expected #36 on periodic BSpline face, got:\n{}",
        before.text
    );

    let (healed, report) = solidcore_ops::heal::heal_seam_defects(&body, &order).unwrap();
    assert!(
        report.kept,
        "expected seam heal kept: why={:?} refused={:?}",
        report.why_not, report.refused
    );
    assert!(report.refused.is_empty(), "refused={:?}", report.refused);
    assert_eq!(report.rotated_faces, 1);
    let healed = healed.unwrap();
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert_eq!(after.failures, 0, "after failures:\n{}", after.text);
    no_tolerance_grew(&rec, &healed.record, 0.0);
}

#[test]
fn heal_seam_defects_splits_blocked_near_miss_cylinder() {
    use solidcore_record::brep::Frame;
    use std::f64::consts::TAU;

    let tol = 0.04;
    let r = 20.0;
    let h = 10.0;
    let seam_angle = -0.0004_f64;
    let span_angle = TAU - 0.0005;
    let p_at = |a: f64, z: f64| [r * a.cos(), r * a.sin(), z];
    let (sa, ca) = seam_angle.sin_cos();
    let cyl_frame = Frame {
        origin: [0.0, 0.0, 0.0],
        x_axis: [ca, sa, 0.0],
        y_axis: [-sa, ca, 0.0],
    };
    let quarter_u_for_angle = |a: f64| -> f64 {
        let mut ang = a.rem_euclid(TAU);
        if (a - TAU).abs() < 1e-12 {
            ang = TAU;
        }
        let q = (ang / std::f64::consts::FRAC_PI_2).floor().min(3.0);
        let local = ang - q * std::f64::consts::FRAC_PI_2;
        q + ((local / 2.0).tan()) / (1.0 + (local / 2.0).tan())
    };
    let rot_frame = |z: f64, a0: f64| Frame {
        origin: [0.0, 0.0, z],
        x_axis: [a0.cos(), a0.sin(), 0.0],
        y_axis: [-a0.sin(), a0.cos(), 0.0],
    };
    let rot_arc_nurbs = |z: f64, a0: f64, span: f64| {
        let mut crv = circle_arc_nurbs([0.0, 0.0, z], r, span);
        let (s0, c0) = a0.sin_cos();
        if let Curve::RationalSpline { homogeneous, .. } = &mut crv {
            for pt in homogeneous {
                let (x, y) = (pt[0], pt[1]);
                pt[0] = x * c0 - y * s0;
                pt[1] = x * s0 + y * c0;
            }
        }
        crv
    };
    let arc_pcurve = |a0: f64, span: f64, z: f64| -> Curve2 {
        let n_pc = 16usize;
        let mut knots = vec![0.0, 0.0];
        for i in 1..n_pc {
            knots.push(span * (i as f64 / n_pc as f64));
        }
        knots.extend([span, span]);
        let points = (0..=n_pc)
            .map(|i| {
                let a = a0 + span * (i as f64 / n_pc as f64);
                [quarter_u_for_angle(a - seam_angle), z]
            })
            .collect();
        Curve2::Spline { knots, points }
    };
    let line_pc = |p: [f64; 2], q: [f64; 2]| Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![p, q],
    };

    let a_step = TAU / 3.0;
    let a1 = a_step;
    let a2 = 2.0 * a_step;
    let a3 = span_angle;
    let u0 = quarter_u_for_angle(0.0 - seam_angle);
    let u3 = quarter_u_for_angle(a3 - seam_angle);
    let rec = Record {
        version: solidcore_record::brep::VERSION,
        tolerance: tol,
        vertices: vec![
            Vertex {
                point: p_at(0.0, 0.0),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a1, 0.0),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a2, 0.0),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a3, 0.0),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a3, h),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a2, h),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a1, h),
                tolerance: tol,
            },
            Vertex {
                point: p_at(0.0, h),
                tolerance: tol,
            },
        ],
        edges: vec![
            Edge {
                vertices: [0, 1],
                interval: [0.0, a_step],
                tolerance: tol,
                curve: Curve::Circle {
                    frame: rot_frame(0.0, 0.0),
                    radius: r,
                },
                nurbs: Some(rot_arc_nurbs(0.0, 0.0, a_step)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                }],
            },
            Edge {
                vertices: [1, 2],
                interval: [0.0, a_step],
                tolerance: tol,
                curve: Curve::Circle {
                    frame: rot_frame(0.0, a1),
                    radius: r,
                },
                nurbs: Some(rot_arc_nurbs(0.0, a1, a_step)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 1,
                    upper: false,
                }],
            },
            Edge {
                vertices: [2, 3],
                interval: [0.0, a3 - a2],
                tolerance: tol,
                curve: Curve::Circle {
                    frame: rot_frame(0.0, a2),
                    radius: r,
                },
                nurbs: Some(rot_arc_nurbs(0.0, a2, a3 - a2)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 2,
                    upper: false,
                }],
            },
            Edge {
                vertices: [3, 4],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p_at(a3, 0.0),
                    end: p_at(a3, h),
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 3,
                    upper: false,
                }],
            },
            Edge {
                vertices: [5, 4],
                interval: [0.0, a3 - a2],
                tolerance: tol,
                curve: Curve::Circle {
                    frame: rot_frame(h, a2),
                    radius: r,
                },
                nurbs: Some(rot_arc_nurbs(h, a2, a3 - a2)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 4,
                    upper: true,
                }],
            },
            Edge {
                vertices: [6, 5],
                interval: [0.0, a_step],
                tolerance: tol,
                curve: Curve::Circle {
                    frame: rot_frame(h, a1),
                    radius: r,
                },
                nurbs: Some(rot_arc_nurbs(h, a1, a_step)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 5,
                    upper: true,
                }],
            },
            Edge {
                vertices: [7, 6],
                interval: [0.0, a_step],
                tolerance: tol,
                curve: Curve::Circle {
                    frame: rot_frame(h, 0.0),
                    radius: r,
                },
                nurbs: Some(rot_arc_nurbs(h, 0.0, a_step)),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 6,
                    upper: true,
                }],
            },
            Edge {
                vertices: [0, 7],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p_at(0.0, 0.0),
                    end: p_at(0.0, h),
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 7,
                    upper: true,
                }],
            },
        ],
        faces: vec![Face {
            surface: Surface::Cylinder {
                frame: cyl_frame.clone(),
                radius: r,
            },
            nurbs: Some(full_cylinder_nurbs(&cyl_frame, r, h)),
            domain: [[0.0, 4.0], [0.0, h]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: arc_pcurve(0.0, a_step, 0.0),
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: arc_pcurve(a1, a_step, 0.0),
                    },
                    OrientedEdge {
                        edge: 2,
                        forward: true,
                        pcurve: arc_pcurve(a2, a3 - a2, 0.0),
                    },
                    OrientedEdge {
                        edge: 3,
                        forward: true,
                        pcurve: line_pc([u3, 0.0], [u3, h]),
                    },
                    OrientedEdge {
                        edge: 4,
                        forward: false,
                        pcurve: arc_pcurve(a2, a3 - a2, h),
                    },
                    OrientedEdge {
                        edge: 5,
                        forward: false,
                        pcurve: arc_pcurve(a1, a_step, h),
                    },
                    OrientedEdge {
                        edge: 6,
                        forward: false,
                        pcurve: arc_pcurve(0.0, a_step, h),
                    },
                    OrientedEdge {
                        edge: 7,
                        forward: false,
                        pcurve: line_pc([u0, 0.0], [u0, h]),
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
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        before.failed_tests().contains(&36),
        "expected near-miss seam #36 on blocked cylinder, got:\n{}",
        before.text
    );

    let (healed, report) = solidcore_ops::heal::heal_seam_defects(&body, &order).unwrap();
    assert!(
        report.kept,
        "expected seam heal kept: why={:?} refused={:?}",
        report.why_not, report.refused
    );
    assert!(report.refused.is_empty(), "refused={:?}", report.refused);
    assert!(report.split_faces >= 1);
    let healed = healed.unwrap();
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        !after.failed_tests().contains(&36)
            && !after.failed_tests().contains(&29)
            && !after.failed_tests().contains(&31),
        "after failures:\n{}",
        after.text
    );
    assert!(after.failures < before.failures);
    let max_v_tol = rec
        .vertices
        .iter()
        .map(|v| v.tolerance)
        .fold(0.0_f64, f64::max);
    let max_e_tol = rec
        .edges
        .iter()
        .map(|e| e.tolerance)
        .fold(0.0_f64, f64::max);
    assert!(healed.record.tolerance <= rec.tolerance);
    for v in &healed.record.vertices {
        assert!(
            v.tolerance <= max_v_tol,
            "vertex tol grew: {} > {max_v_tol}",
            v.tolerance
        );
    }
    for e in &healed.record.edges {
        assert!(
            e.tolerance <= max_e_tol,
            "edge tol grew: {} > {max_e_tol}",
            e.tolerance
        );
    }
}

#[test]
fn heal_seam_defects_extends_non_periodic_near_closed_bspline_patch() {
    let mut grid = Vec::with_capacity(4);
    for iu in 0..4 {
        let u = f64::from(iu) / 3.0;
        let angle = u * std::f64::consts::FRAC_PI_2;
        let mut row = Vec::with_capacity(4);
        for iv in 0..4 {
            let v = f64::from(iv) / 3.0;
            let r = 0.004 * v;
            row.push([r * angle.cos(), r * angle.sin(), 0.08 * v]);
        }
        grid.push(row);
    }
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let p_pole = [0.0, 0.0, 0.0];
    let p_u0 = [0.004, 0.0, 0.08];
    let p_u1 = [0.0, 0.004, 0.08];
    let p_top = [0.002, 0.002, 0.08];
    let tol = 0.02;
    let rec = Record {
        version: solidcore_record::brep::VERSION,
        tolerance: tol,
        vertices: vec![
            Vertex {
                point: p_top,
                tolerance: tol,
            },
            Vertex {
                point: p_pole,
                tolerance: tol,
            },
        ],
        edges: vec![
            Edge {
                vertices: [0, 1],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p_u0,
                    end: p_pole,
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                }],
            },
            Edge {
                vertices: [1, 0],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p_pole,
                    end: p_u1,
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 1,
                    upper: false,
                }],
            },
        ],
        faces: vec![Face {
            surface: Surface::Spline {
                u_knots: knots.clone(),
                v_knots: knots,
                points: grid,
            },
            nurbs: None,
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: Curve2::Spline {
                            knots: vec![0.0, 0.0, 1.0, 1.0],
                            points: vec![[0.0, 1.0], [0.2, 0.0]],
                        },
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: Curve2::Spline {
                            knots: vec![0.0, 0.0, 1.0, 1.0],
                            points: vec![[0.2, 0.0], [1.0, 1.0]],
                        },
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
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        before.failed_tests().contains(&5),
        "expected missing seam vertex #5 before heal, got:\n{}",
        before.text
    );

    let (healed, report) = solidcore_ops::heal::heal_seam_defects(&body, &order).unwrap();
    assert!(
        report.kept,
        "expected seam heal kept: why={:?} refused={:?}",
        report.why_not, report.refused
    );
    assert!(report.refused.is_empty(), "refused={:?}", report.refused);
    assert_eq!(report.extended_wound_faces, 1);
    let healed = healed.unwrap();
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        !after.failed_tests().contains(&5),
        "expected vertexuse #5 cleared, got:\n{}",
        after.text
    );
    assert!(after.failures < before.failures);
    let max_v_tol = rec
        .vertices
        .iter()
        .map(|v| v.tolerance)
        .fold(0.0_f64, f64::max);
    let max_e_tol = rec
        .edges
        .iter()
        .map(|e| e.tolerance)
        .fold(0.0_f64, f64::max);
    assert!(healed.record.tolerance <= rec.tolerance);
    for v in &healed.record.vertices {
        assert!(
            v.tolerance <= max_v_tol,
            "vertex tol grew: {} > {max_v_tol}",
            v.tolerance
        );
    }
    for e in &healed.record.edges {
        assert!(
            e.tolerance <= max_e_tol,
            "edge tol grew: {} > {max_e_tol}",
            e.tolerance
        );
    }
}

#[test]
fn heal_seam_defects_widens_partial_cylinder_with_boundary_overhang() {
    use solidcore_record::brep::Frame;
    use std::f64::consts::FRAC_1_SQRT_2;

    let tol = 0.044;
    let r = 2.0;
    let h = 5.0;
    let a0 = -0.004_f64; // slightly before u = 0 deg, well within zone_tol (0.008 < 0.011)
    let a1 = 0.008_f64; // 3D arc length 0.024 mm > zone_tol (0.022), clamped span 0.016 mm < zone_tol
    let p_at = |a: f64, z: f64| [r * a.cos(), r * a.sin(), z];

    let arc_curve = |z: f64| -> (Curve, Curve) {
        let mid = 0.5 * (a0 + a1);
        let half = 0.5 * (a1 - a0);
        let w = half.cos();
        let rw = r / w;
        let span = a1 - a0;
        let nurbs = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, span, span, span],
            homogeneous: vec![
                [r * a0.cos(), r * a0.sin(), z, 1.0],
                [w * rw * mid.cos(), w * rw * mid.sin(), w * z, w],
                [r * a1.cos(), r * a1.sin(), z, 1.0],
            ],
        };
        let frame = Frame {
            origin: [0.0, 0.0, z],
            x_axis: [a0.cos(), a0.sin(), 0.0],
            y_axis: [-a0.sin(), a0.cos(), 0.0],
        };
        (nurbs, Curve::Circle { frame, radius: r })
    };
    let (nurbs_bot, circ_bot) = arc_curve(0.0);
    let (nurbs_top, circ_top) = arc_curve(h);
    let angle_to_u = |a: f64| {
        let t = (a / 2.0).tan();
        1.0 + t / (1.0 + t)
    };
    let u_bot = angle_to_u(a0.max(0.0));
    let u_top = angle_to_u(a1);
    let line_pc = |k0: f64, k1: f64, p: [f64; 2], q: [f64; 2]| Curve2::Spline {
        knots: vec![k0, k0, k1, k1],
        points: vec![p, q],
    };
    let partial_cyl_nurbs = Surface::RationalSpline {
        u_knots: vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        v_knots: vec![0.0, 0.0, h, h],
        homogeneous: vec![
            vec![[r, 0.0, 0.0, 1.0], [r, 0.0, h, 1.0]],
            vec![
                [r * FRAC_1_SQRT_2, r * FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2],
                [
                    r * FRAC_1_SQRT_2,
                    r * FRAC_1_SQRT_2,
                    h * FRAC_1_SQRT_2,
                    FRAC_1_SQRT_2,
                ],
            ],
            vec![[0.0, r, 0.0, 1.0], [0.0, r, h, 1.0]],
        ],
    };
    let frame = Frame {
        origin: [0.0, 0.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };

    let rec = Record {
        version: solidcore_record::brep::VERSION,
        tolerance: tol,
        vertices: vec![
            Vertex {
                point: p_at(a0, 0.0),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a1, 0.0),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a1, h),
                tolerance: tol,
            },
            Vertex {
                point: p_at(a0, h),
                tolerance: tol,
            },
        ],
        edges: vec![
            Edge {
                vertices: [0, 1],
                interval: [0.0, a1 - a0],
                tolerance: tol,
                curve: circ_bot,
                nurbs: Some(nurbs_bot),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                }],
            },
            Edge {
                vertices: [1, 2],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p_at(a1, 0.0),
                    end: p_at(a1, h),
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 1,
                    upper: false,
                }],
            },
            Edge {
                vertices: [3, 2],
                interval: [0.0, a1 - a0],
                tolerance: tol,
                curve: circ_top,
                nurbs: Some(nurbs_top),
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 2,
                    upper: true,
                }],
            },
            Edge {
                vertices: [0, 3],
                interval: [0.0, 1.0],
                tolerance: tol,
                curve: Curve::Line {
                    start: p_at(a0, 0.0),
                    end: p_at(a0, h),
                },
                nurbs: None,
                uses: vec![EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 3,
                    upper: true,
                }],
            },
        ],
        faces: vec![Face {
            surface: Surface::Cylinder { frame, radius: r },
            nurbs: Some(partial_cyl_nurbs),
            domain: [[1.0, 2.0], [0.0, h]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: line_pc(0.0, a1 - a0, [u_bot, 0.0], [u_top, 0.0]),
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: line_pc(0.0, 1.0, [u_top, 0.0], [u_top, h]),
                    },
                    OrientedEdge {
                        edge: 2,
                        forward: false,
                        pcurve: line_pc(0.0, a1 - a0, [u_bot, h], [u_top, h]),
                    },
                    OrientedEdge {
                        edge: 3,
                        forward: false,
                        pcurve: line_pc(0.0, 1.0, [u_bot, 0.0], [u_bot, h]),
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
    let before = body.check(CheckLevel::All).unwrap();
    assert!(
        before.failed_tests().contains(&2),
        "expected SmLoop::Test #2 before seam heal, got:\n{}",
        before.text
    );

    let (healed, report) = solidcore_ops::heal::heal_seam_defects(&body, &order).unwrap();
    assert!(
        report.kept,
        "expected bounded partial cylinder heal kept: why={:?} refused={:?}",
        report.why_not, report.refused
    );
    assert!(report.rotated_faces >= 1, "{report:?}");
    let healed = healed.unwrap();
    let after = healed.body.check(CheckLevel::All).unwrap();
    assert!(
        after.is_valid(),
        "expected valid after seam heal:\n{}",
        after.text
    );
    no_tolerance_grew(&rec, &healed.record, 0.0);
}
