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
    let r = round(&Kernel::default(), &rec, &[e], &[1.0], Curved::Refused)
        .expect("built in closed form");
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
    let r = round(&Kernel::default(), &rec, &edges, &[1.0], Curved::Refused)
        .expect("built in closed form");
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
    let r = round(&Kernel::default(), &rec, &edges, &[2.0], Curved::Refused)
        .expect("built in closed form");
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
    let r = round(&Kernel::default(), &rec, &edges, &[1.5], Curved::Refused)
        .expect("built in closed form");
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

/// A bar and a wall across it. Their intersection is 10*w*10, so their union has volume
/// 60*9*10 + 10*(w+5)*24 - 10*w*10 = 6600 + 140*w.
fn wall_bar(w: f64) -> crate::Body {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    crate::boolean::boolean(
        crate::make_box([0.0, 0.0, -4.0], [60.0, 9.0, 10.0]).unwrap(),
        crate::make_box([40.0, -5.0, -12.0], [10.0, w + 5.0, 24.0]).unwrap(),
        crate::BooleanOp::Union,
    )
    .unwrap()
    .unwrap()
}

fn drill_bar(body: crate::Body, x: f64, y: f64, radius: f64) -> crate::Body {
    crate::boolean::boolean(
        body,
        crate::make_cylinder([x, y, -15.0], radius, 30.0).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap()
}

/// Check both the closed-form eligibility (rather than a session rescuing a refusal) and
/// the public operation's usual finish checks, followed by independently derived volume.
fn check_wall_bar_round(body: crate::Body, radius: f64, exact: f64) {
    let (rec, order) = body.to_record().unwrap();
    let edge = edge_between(&rec, [0.0, 0.0, 6.0], [40.0, 0.0, 6.0]);
    let rounded = round(&Kernel::default(), &rec, &[edge], &[radius], Curved::Boxed)
        .expect("the remote circular boundary must allow the closed form");
    rounded.record.validate_built().unwrap();
    crate::blend::blend_ordered(
        &body,
        &order,
        crate::blend::Blend::Round,
        &[edge as usize],
        &[radius],
        &[],
        crate::blend::Corners::Filled,
        crate::blend::BlendOptions::default(),
    )
    .unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let measured = body.volume(1e-10).unwrap();
    assert!(
        (measured - exact).abs() < 1e-7 * exact,
        "volume {measured}, derived {exact}"
    );
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wall_ended_round_keeps_a_remote_round_hole() {
    let pi = std::f64::consts::PI;
    // The r=2 removal band stops at y=2, before the hole's y=2.5 rim. Drilling removes
    // pi*1.5^2*10; the 40-long round removes 40*(square - quarter disk), square area r^2.
    let exact = 6740.0 - 1.5_f64.powi(2) * pi * 10.0 - 40.0 * (1.0 - pi / 4.0) * 4.0;
    check_wall_bar_round(drill_bar(wall_bar(1.0), 10.0, 4.0, 1.5), 2.0, exact);
}

#[test]
fn a_wall_ended_round_keeps_a_one_mm_far_hole() {
    let pi = std::f64::consts::PI;
    // Hole y=6..7, beyond the r=2 band; its cylinder removes pi*(1/2)^2*10.
    let exact = 6740.0 - 0.25 * pi * 10.0 - 40.0 * (1.0 - pi / 4.0) * 4.0;
    check_wall_bar_round(drill_bar(wall_bar(1.0), 10.0, 6.5, 0.5), 2.0, exact);
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wall_ended_round_keeps_a_hole_past_the_wall() {
    let pi = std::f64::consts::PI;
    // The hole at x=56 lies beyond the round's x=40 end. No removed volumes overlap.
    let exact = 6740.0 - 1.5_f64.powi(2) * pi * 10.0 - 40.0 * (1.0 - pi / 4.0) * 4.0;
    check_wall_bar_round(drill_bar(wall_bar(1.0), 56.0, 4.0, 1.5), 2.0, exact);
}

#[test]
fn a_wall_ended_round_keeps_a_remote_round_boss() {
    let pi = std::f64::consts::PI;
    // The r=1 boss at (10,5) rises 4 above z=6: it adds pi*1^2*4, clear of the band.
    let body = crate::boolean::boolean(
        wall_bar(1.0),
        crate::make_cylinder([10.0, 5.0, 0.0], 1.0, 10.0).unwrap(),
        crate::BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let exact = 6740.0 + 4.0 * pi - 40.0 * (1.0 - pi / 4.0) * 4.0;
    check_wall_bar_round(body, 2.0, exact);
}

#[test]
fn a_wall_ended_round_keeps_a_remote_countersink() {
    let pi = std::f64::consts::PI;
    // A cone of radius 0.5 at z=4 and 2 at z=6 about (10,5.5), run on to z=8: its rim comes to
    // y=3.5, past the r=2 band, and it takes the frustum pi*2/3*(0.5^2+0.5*2+2^2) = 3.5*pi.
    let sink = crate::make_cone([10.0, 5.5, 4.0], 0.5, 3.5, 4.0).unwrap();
    let body = crate::boolean::boolean(wall_bar(1.0), sink, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let exact = 6740.0 - 3.5 * pi - 40.0 * (1.0 - pi / 4.0) * 4.0;
    check_wall_bar_round(body, 2.0, exact);
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wall_wider_than_the_round_keeps_building_with_a_hole() {
    let pi = std::f64::consts::PI;
    // w=3: union 6600+140*3. The r=2 band and through hole remain disjoint.
    let exact = 7020.0 - 1.5_f64.powi(2) * pi * 10.0 - 40.0 * (1.0 - pi / 4.0) * 4.0;
    check_wall_bar_round(drill_bar(wall_bar(3.0), 10.0, 4.0, 1.5), 2.0, exact);
}

#[test]
fn a_round_crossing_a_hole_stays_out_of_the_closed_form() {
    let body = drill_bar(wall_bar(1.0), 10.0, 4.0, 1.5);
    let (rec, _) = body.to_record().unwrap();
    let edge = edge_between(&rec, [0.0, 0.0, 6.0], [40.0, 0.0, 6.0]);
    // r=3 reaches beyond the y=2.5 rim. Building this needs an opening replay, not ignoring
    // the touching box. Its eventual volume is 6740 - pi*1.5^2*10 - 40*(1-pi/4)*9 plus
    // integral(y=2.5..3) 2*sqrt(1.5^2-(y-4)^2)*(3-sqrt(9-(y-3)^2)) dy:
    // the hole chord times the round's removed height, added back to avoid double removal.
    assert!(round(&Kernel::default(), &rec, &[edge], &[3.0], Curved::Boxed).is_none());
}

#[test]
fn a_round_wider_than_the_bar_has_no_room() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let body = crate::make_box([0.0, 0.0, -4.0], [60.0, 9.0, 10.0]).unwrap();
    let (rec, order) = body.to_record().unwrap();
    let edge = edge_between(&rec, [0.0, 0.0, 6.0], [60.0, 0.0, 6.0]);
    // A radius 10 contact would lie at y=10, past the bar's opposite wall y=9.
    assert!(round(&Kernel::default(), &rec, &[edge], &[10.0], Curved::Refused).is_none());
    let error = crate::blend::blend_ordered(
        &body,
        &order,
        crate::blend::Blend::Round,
        &[edge as usize],
        &[10.0],
        &[],
        crate::blend::Corners::Filled,
        crate::blend::BlendOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(error, crate::Error::TooLarge { .. } | crate::Error::NoRoom),
        "{error:?}"
    );
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_plain_plate_with_a_round_hole_keeps_building() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let body = drill_bar(
        crate::make_box([0.0, 0.0, -4.0], [60.0, 9.0, 10.0]).unwrap(),
        10.0,
        4.0,
        1.5,
    );
    let (rec, order) = body.to_record().unwrap();
    let edge = edge_between(&rec, [0.0, 0.0, 6.0], [60.0, 0.0, 6.0]);
    // the fillet sessions build this one, so the first try leaves it to them and its result
    // keeps its faces' order
    assert!(round(&Kernel::default(), &rec, &[edge], &[2.0], Curved::Refused).is_none());
    let rounded = round(&Kernel::default(), &rec, &[edge], &[2.0], Curved::Boxed).unwrap();
    // The maps used to carry history attributes must keep every original face and every
    // circular edge of the opening. The round makes one face and removes the picked line.
    assert_eq!(rounded.faces.iter().filter(|f| f.is_none()).count(), 1);
    for i in 0..rec.faces.len() {
        assert!(rounded.faces.contains(&Some(i as u32)));
    }
    let mut circles = 0;
    for (i, input) in rec.edges.iter().enumerate() {
        if matches!(input.curve, r::Curve::Circle { .. }) {
            circles += 1;
            let mapped = rounded
                .edges
                .iter()
                .position(|e| *e == Some(i as u32))
                .unwrap();
            assert_eq!(rounded.record.edges[mapped].curve, input.curve);
            assert_eq!(rounded.record.edges[mapped].interval, input.interval);
        }
    }
    assert!(circles > 0);
    crate::blend::blend_ordered(
        &body,
        &order,
        crate::blend::Blend::Round,
        &[edge as usize],
        &[2.0],
        &[],
        crate::blend::Corners::Filled,
        crate::blend::BlendOptions::default(),
    )
    .unwrap();
    // Plate 60*9*10, less the through hole pi*1.5^2*10 and the 60-long quarter-round's
    // square-minus-quarter-disk section of area (1-pi/4)*2^2. Their removals are disjoint.
    let pi = std::f64::consts::PI;
    let exact = 5400.0 - 1.5_f64.powi(2) * pi * 10.0 - 60.0 * (1.0 - pi / 4.0) * 4.0;
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let measured = body.volume(1e-10).unwrap();
    assert!(
        (measured - exact).abs() < 1e-7 * exact,
        "{measured}, derived {exact}"
    );
}

/// Intersection of one bore and the quarter-round removal, derived independently.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn crossing_bore_overlap() -> f64 {
    // At y in [2.5,3], multiply bore chord 2sqrt(1.5²-(y-4)²) by
    // removed height 3-sqrt(9-(y-3)²). Set y=2.5+t² to remove the endpoint
    // singularity. The radicands below are >=2.5 and >=8.75. Differentiating
    // t², sqrt(3-t²), and 3-sqrt(9-(t²-.5)²) through order four bounds
    // all their derivatives (including order zero) by 2, 5, and 20.
    // Product rule: |f''''| <=4*3^4*2*5*20=64800<1e5. Composite Simpson
    // error <= b*h^4*1e5/180 <1e-10 mm³ for N=4096, b=sqrt(.5).
    const N: usize = 4096;
    let b = 0.5_f64.sqrt();
    let h = b / N as f64;
    let f = |t: f64| {
        let t2 = t * t;
        4.0 * t2 * (3.0 - t2).sqrt() * (3.0 - (9.0 - (t2 - 0.5).powi(2)).sqrt())
    };
    let mut sum = f(0.0) + f(b);
    for i in 1..N {
        sum += if i % 2 == 0 { 2.0 } else { 4.0 } * f(i as f64 * h);
    }
    sum * h / 3.0
}

fn replay_round(body: &crate::Body) {
    let (rec, order) = body.to_record().unwrap();
    let edge = edge_between(&rec, [0.0, 0.0, 6.0], [40.0, 0.0, 6.0]);
    crate::blend::blend_ordered(
        body,
        &order,
        crate::blend::Blend::Round,
        &[edge as usize],
        &[3.0],
        &[],
        crate::blend::Corners::Filled,
        crate::blend::BlendOptions::default(),
    )
    .unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

fn replay_volume(body: &crate::Body, expected: f64) {
    let measured = body.volume(1e-10).unwrap();
    assert!(
        (measured - expected).abs() <= 1e-6 * expected,
        "volume {measured}, derived {expected}"
    );
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wall_ended_round_crosses_a_through_hole() {
    let body = drill_bar(wall_bar(1.0), 10.0, 4.0, 1.5);
    replay_round(&body);
    let pi = std::f64::consts::PI;
    // Union 6740, minus bore and 40-long square-minus-quarter-disk removal.
    // Add their intersection, which these subtractions counted twice.
    replay_volume(
        &body,
        6740.0 - pi * 1.5_f64.powi(2) * 10.0 - 40.0 * (1.0 - pi / 4.0) * 9.0
            + crossing_bore_overlap(),
    );
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wall_ended_round_crosses_two_through_holes() {
    let body = drill_bar(drill_bar(wall_bar(1.0), 10.0, 4.0, 1.5), 25.0, 4.0, 1.5);
    replay_round(&body);
    let pi = std::f64::consts::PI;
    // Bores are 15 mm apart, so their removals and round overlaps are disjoint.
    replay_volume(
        &body,
        6740.0 - 2.0 * pi * 1.5_f64.powi(2) * 10.0 - 40.0 * (1.0 - pi / 4.0) * 9.0
            + 2.0 * crossing_bore_overlap(),
    );
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wall_ended_round_crosses_a_hole_on_its_other_support() {
    let body = wall_bar(1.0);
    let tool = crate::make_cylinder([0.0; 3], 1.5, 30.0).unwrap();
    // Proper rotation about x: bore along y, centred at x=10,z=2.
    // Its rim is 2.5 mm from z=6 on support y=0.
    tool.transform(&[
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 0.0, 1.0, -15.0],
        [0.0, -1.0, 0.0, 2.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let body = crate::boolean::boolean(body, tool, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    replay_round(&body);
    let pi = std::f64::consts::PI;
    // Bore crosses 9 mm of bar. Interchanging distances from z=6 and y=0
    // preserves the quarter-round and its overlap integral.
    replay_volume(
        &body,
        6740.0 - pi * 1.5_f64.powi(2) * 9.0 - 40.0 * (1.0 - pi / 4.0) * 9.0
            + crossing_bore_overlap(),
    );
}

#[test]
fn a_wall_ended_round_without_a_hole_keeps_its_volume() {
    let body = wall_bar(1.0);
    replay_round(&body);
    // Union 60*9*10 + 10*6*24 - 10*1*10, less the 40-long round's
    // square of side 3 minus quarter disk of radius 3.
    replay_volume(
        &body,
        6740.0 - 40.0 * (1.0 - std::f64::consts::PI / 4.0) * 9.0,
    );
}

#[test]
fn a_wall_ended_round_does_not_replay_a_blind_hole() {
    let body = crate::boolean::boolean(
        wall_bar(1.0),
        crate::make_cylinder([10.0, 4.0, 2.0], 1.5, 10.0).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let (rec, order) = body.to_record().unwrap();
    let edge = edge_between(&rec, [0.0, 0.0, 6.0], [40.0, 0.0, 6.0]);
    crate::session::with_body("blind_hole_certificate", &body, |k, b| {
        let planned =
            solidcore::blend::through_opening::plan(k, b, &[order.edges[edge as usize]], 3.0)?;
        assert!(
            planned.is_none(),
            "a blind floor is an outer loop, not a through rim"
        );
        Ok(Ok::<_, crate::Error>(()))
    })
    .unwrap()
    .unwrap();
    assert_eq!(body.to_record().unwrap().0, rec);
    // The fallback itself must leave a blind hole unchanged.
    let replay = crate::blend::past_opening::round_through_openings(
        &body,
        Some(&order),
        &[edge as usize],
        &[3.0],
        crate::blend::BlendOptions::default(),
        crate::blend::SplitEnds::No,
    )
    .unwrap();
    assert!(replay.is_none());
    assert_eq!(body.to_record().unwrap().0, rec);
}

#[derive(Debug, Clone, PartialEq)]
struct BoreHistory(usize);

impl solidcore::geom::attribute::AttributeHandlers for BoreHistory {}

#[test]
fn a_wall_ended_round_keeps_the_bore_wall_history() {
    use solidcore::geom::attribute::{Attribute, Behavior, ids};
    const HISTORY: u64 = ids::USER_1 + 509;
    let body = drill_bar(wall_bar(1.0), 10.0, 4.0, 1.5);
    // A second, rectangular through hole supplies genuine side edges shared
    // between its planar walls; a full cylinder need not have a seam edge.
    let body = crate::boolean::boolean(
        body,
        crate::make_box([24.0, 2.5, -15.0], [3.0, 3.0, 30.0]).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let (rec, order) = body.to_record().unwrap();
    let side_edges: Vec<_> = rec
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            let [p, q] = e.vertices.map(|v| rec.vertices[v as usize].point);
            matches!(e.curve, r::Curve::Line { .. })
                && (p[0] - q[0]).abs() < 1e-9
                && (p[1] - q[1]).abs() < 1e-9
                && (p[2] - q[2]).abs() > 1.0
                && (24.0 - 1e-9..=27.0 + 1e-9).contains(&p[0])
                && (2.5 - 1e-9..=5.5 + 1e-9).contains(&p[1])
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(side_edges.len(), 4);
    let walls: Vec<_> = rec
        .faces
        .iter()
        .enumerate()
        .filter(|(i, f)| {
            matches!(f.surface, r::Surface::Cylinder { .. })
                || side_edges
                    .iter()
                    .any(|&e| rec.edges[e].uses.iter().any(|u| u.face as usize == *i))
        })
        .map(|(i, _)| i)
        .collect();
    assert!(!walls.is_empty());
    // The bottom rim at z=-4 is safely beyond the removal near z=6.
    let mut rims: Vec<_> = rec
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            matches!(e.curve, r::Curve::Circle { .. })
                && e.vertices
                    .iter()
                    .all(|v| (rec.vertices[*v as usize].point[2] + 4.0).abs() < 1e-9)
        })
        .map(|(i, _)| i)
        .collect();
    assert!(!rims.is_empty());
    rims.extend(side_edges);
    crate::session::with_body("tag_bore_history", &body, |_, b| {
        for &i in &walls {
            b.add_attribute(
                EntityRef::Face(order.faces[i]),
                Attribute::application(HISTORY, Behavior::Copy, BoreHistory(i)),
            )?;
        }
        for &i in &rims {
            b.add_attribute(
                EntityRef::Edge(order.edges[i]),
                Attribute::application(HISTORY, Behavior::Copy, BoreHistory(i)),
            )?;
        }
        Ok(Ok::<_, crate::Error>(()))
    })
    .unwrap()
    .unwrap();
    replay_round(&body);
    crate::session::with_body("check_bore_history", &body, |_, b| {
        for &i in &walls {
            assert!(
                b.face_list().iter().any(|&f| {
                    b.entity_attributes(EntityRef::Face(f))
                        .iter()
                        .any(|(_, a)| a.application_value::<BoreHistory>() == Some(&BoreHistory(i)))
                }),
                "lost wall history {i}"
            );
        }
        for &i in &rims {
            assert!(
                b.edge_list().iter().any(|&e| {
                    b.entity_attributes(EntityRef::Edge(e))
                        .iter()
                        .any(|(_, a)| a.application_value::<BoreHistory>() == Some(&BoreHistory(i)))
                }),
                "lost rim or side-edge history {i}"
            );
        }
        Ok(Ok::<_, crate::Error>(()))
    })
    .unwrap()
    .unwrap();
}

/// A blind hole elsewhere on the rounded face is left alone, and does not stop the through
/// hole the round crosses from being filled and cut again. The part stands 500 mm out, where
/// readings of one bore differ by more than they do at the origin.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wall_ended_round_crosses_a_through_hole_beside_a_blind_one() {
    let body = crate::boolean::boolean(
        drill_bar(wall_bar(1.0), 10.0, 4.0, 1.5),
        crate::make_cylinder([25.0, 5.0, 2.0], 1.0, 10.0).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let out = [500.0, -300.0, 700.0];
    body.transform(&[
        [1.0, 0.0, 0.0, out[0]],
        [0.0, 1.0, 0.0, out[1]],
        [0.0, 0.0, 1.0, out[2]],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let (rec, order) = body.to_record().unwrap();
    let at = |p: [f64; 3]| [p[0] + out[0], p[1] + out[1], p[2] + out[2]];
    let edge = edge_between(&rec, at([0.0, 0.0, 6.0]), at([40.0, 0.0, 6.0]));
    crate::blend::blend_ordered(
        &body,
        &order,
        crate::blend::Blend::Round,
        &[edge as usize],
        &[3.0],
        &[],
        crate::blend::Corners::Filled,
        crate::blend::BlendOptions::default(),
    )
    .unwrap();
    // As the lone bore, less the blind hole: radius 1, from z = 2 to 6, its rim at y = 4 past
    // the round's contact at y = 3.
    let pi = std::f64::consts::PI;
    replay_volume(
        &body,
        6740.0 - pi * 1.5_f64.powi(2) * 10.0 - 4.0 * pi - 40.0 * (1.0 - pi / 4.0) * 9.0
            + crossing_bore_overlap(),
    );
}
