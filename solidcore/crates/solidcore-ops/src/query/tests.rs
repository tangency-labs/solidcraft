//! The record queries' cases, on records built as producers make them (moved with the queries
//! from SolidCraft's `crates/feature-sheet-metal`).
#![allow(
    clippy::disallowed_methods, // closed-form oracles and the forms' set-up, not ops geometry
    clippy::float_arithmetic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::explicit_iter_loop, // the cases as written in SolidCraft
    clippy::single_match_else
)]

use std::f64::consts::{FRAC_PI_2, TAU};

use crate::pcurve;
use solidcore::eval::form;
use solidcore_record::brep::*;
use solidcore_record::Vec3;

use super::*;
use solidcore::math::det;

/// A record vector's length.
fn len(v: Vec3) -> f64 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}

fn segment(a: f64, b: f64) -> Curve2 {
    Curve2::Spline {
        knots: vec![a, a, b, b],
        points: vec![[a, 0.], [b, 1.]],
    }
}
fn a_frame() -> Frame {
    Frame {
        origin: [1., 2., 3.],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    }
}

/// Every edge's uses as the canonical walk meets them (faces are all forward here).
fn list_uses(b: &mut Brep) {
    for e in &mut b.edges {
        e.uses.clear();
    }
    for (fi, f) in b.faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            if let Loop::Edges { edges } = l {
                for (p, u) in edges.iter().enumerate() {
                    let at = EdgeUseRef {
                        face: fi as u32,
                        r#loop: li as u32,
                        position: p as u32,
                        upper: !u.forward,
                    };
                    b.edges[u.edge as usize].uses.push(at);
                }
            }
        }
    }
}

/// Every analytic face and conic edge on its NURBS form, as producers make them: a face's form
/// over its stated domain, a circle about a face's axis labelled on its frame (`form::edge`).
fn on_forms(b: &mut Brep) {
    let surface = |s: &Surface| solidcore_convert::surface(s).unwrap();
    let frames: Vec<solidcore::eval::Frame> = b
        .faces
        .iter()
        .filter(|f| f.nurbs.is_none())
        .filter_map(|f| form::frame_of(&surface(&f.surface)))
        .collect();
    for f in &mut b.faces {
        if f.nurbs.is_some() {
            continue;
        }
        if let Some((n, d)) = form::surface(&surface(&f.surface), f.domain) {
            (f.nurbs, f.domain) = (
                Some(solidcore_convert::record_surface(n).unwrap().into()),
                d,
            );
        }
    }
    for e in &mut b.edges {
        if e.nurbs.is_some() {
            continue;
        }
        if let Some((label, _, Some((n, iv)))) = form::edge(
            &solidcore_convert::curve(&e.curve).unwrap(),
            e.interval,
            &frames,
            b.tolerance,
        ) {
            (e.curve, e.nurbs, e.interval) = (
                solidcore_convert::record_curve(label).unwrap(),
                Some(solidcore_convert::record_curve(n).unwrap().into()),
                iv,
            );
        }
    }
}

/// Every oriented edge's pcurve from its face's surface and its edge (`pcurve::pcurves`).
fn fit_pcurves(b: &mut Brep) {
    for f in &mut b.faces {
        let loops: Vec<Vec<pcurve::EdgeUse<'_>>> = f
            .loops
            .iter()
            .map(|l| match l {
                Loop::Edges { edges } => edges
                    .iter()
                    .map(|u| {
                        let e = &b.edges[u.edge as usize];
                        pcurve::EdgeUse {
                            edge: u.edge,
                            curve: e.parameters(),
                            interval: e.interval,
                            forward: u.forward,
                            tolerance: e.tolerance,
                            given: None,
                        }
                    })
                    .collect(),
                Loop::Vertex { .. } => vec![],
            })
            .collect();
        let fitted = pcurve::pcurves_within(f.parameters(), &loops, 1e-7, Some(f.domain)).unwrap();
        for (l, pcs) in f.loops.iter_mut().zip(fitted) {
            if let Loop::Edges { edges } = l {
                for (u, pc) in edges.iter_mut().zip(pcs) {
                    u.pcurve = pc.into();
                }
            }
        }
    }
}

/// Planar faces, one per vertex cycle, grouped into shells; edges and vertices numbered in
/// canonical order as the cycles first meet them.
fn faceted(points: &[[f64; 3]], shells: &[&[&[usize]]], regions: Vec<Region>) -> Brep {
    let mut b = Brep {
        version: VERSION,
        tolerance: 1e-7,
        regions,
        shells: Vec::new(),
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
    };
    let mut vertex_of = vec![None; points.len()];
    let mut vertex = |b: &mut Brep, p: usize| -> u32 {
        *vertex_of[p].get_or_insert_with(|| {
            b.vertices.push(Vertex {
                point: points[p],
                tolerance: 1e-7,
            });
            b.vertices.len() as u32 - 1
        })
    };
    let mut by_pair = std::collections::HashMap::new();
    for cycles in shells {
        let mut uses = Vec::new();
        for cycle in cycles.iter() {
            let mut loop_ = Vec::new();
            for k in 0..cycle.len() {
                let (a, z) = (cycle[k], cycle[(k + 1) % cycle.len()]);
                let (edge, forward) = match by_pair.get(&(z, a)) {
                    Some(&e) => (e, false),
                    None => {
                        let vs = [vertex(&mut b, a), vertex(&mut b, z)];
                        b.edges.push(Edge {
                            nurbs: None,
                            curve: Curve::Line {
                                start: points[a],
                                end: points[z],
                            },
                            interval: [0., 1.],
                            vertices: vs,
                            tolerance: 1e-7,
                            uses: vec![],
                        });
                        let e = b.edges.len() as u32 - 1;
                        by_pair.insert((a, z), e);
                        (e, true)
                    }
                };
                loop_.push(OrientedEdge {
                    edge,
                    forward,
                    pcurve: segment(0., 1.).into(),
                });
            }
            uses.push(OrientedFace {
                face: b.faces.len() as u32,
                forward: true,
            });
            // The plane through the cycle's first three points: its natural normal is the cycle's.
            let [o, p, q] = [0, 1, 2].map(|k| points[cycle[k]]);
            let axis = |a: [f64; 3]| [a[0] - o[0], a[1] - o[1], a[2] - o[2]];
            let surface = Surface::Plane {
                origin: o,
                u_axis: axis(p),
                v_axis: axis(q),
            };
            b.faces.push(Face {
                nurbs: None,
                surface,
                domain: [[-10., 10.], [-10., 10.]],
                loops: vec![Loop::Edges { edges: loop_ }],
            });
        }
        b.shells.push(Shell::Faces {
            faces: uses,
            wires: vec![],
        });
    }
    list_uses(&mut b);
    fit_pcurves(&mut b);
    b
}

fn infinite(shells: Vec<u32>) -> Region {
    Region {
        shells,
        void: false,
    }
}
const TETRA: [[f64; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
const TETRA_FACES: [&[usize]; 4] = [&[0, 2, 1], &[0, 1, 3], &[1, 2, 3], &[0, 3, 2]];
fn tetra() -> Brep {
    faceted(
        &TETRA,
        &[&TETRA_FACES],
        vec![
            infinite(vec![0]),
            Region {
                shells: vec![0],
                void: false,
            },
        ],
    )
}
/// The side of a cylinder: one face bounded by two circles and a seam edge used twice.
fn tube() -> Brep {
    let f = a_frame();
    let circle = |z: f64| Curve::Circle {
        frame: Frame {
            origin: [1., 2., 3. + z],
            ..f.clone()
        },
        radius: 2.,
    };
    let edge = |curve, interval, vertices| Edge {
        nurbs: None,
        curve,
        interval,
        vertices,
        tolerance: 1e-7,
        uses: vec![],
    };
    let mut b = Brep {
        version: VERSION,
        tolerance: 1e-7,
        regions: vec![infinite(vec![0])],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: vec![],
        }],
        faces: vec![Face {
            nurbs: None,
            surface: Surface::Cylinder {
                frame: f.clone(),
                radius: 2.,
            },
            domain: [[0., TAU], [0., 5.]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge {
                        edge: 0,
                        forward: true,
                        pcurve: segment(0., TAU).into(),
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: true,
                        pcurve: segment(0., 1.).into(),
                    },
                    OrientedEdge {
                        edge: 2,
                        forward: false,
                        pcurve: segment(0., TAU).into(),
                    },
                    OrientedEdge {
                        edge: 1,
                        forward: false,
                        pcurve: segment(0., 1.).into(),
                    },
                ],
            }],
        }],
        edges: vec![
            edge(circle(0.), [0., TAU], [0, 0]),
            edge(
                Curve::Line {
                    start: [3., 2., 3.],
                    end: [3., 2., 8.],
                },
                [0., 1.],
                [0, 1],
            ),
            edge(circle(5.), [0., TAU], [1, 1]),
        ],
        vertices: vec![
            Vertex {
                point: [3., 2., 3.],
                tolerance: 1e-7,
            },
            Vertex {
                point: [3., 2., 8.],
                tolerance: 1e-7,
            },
        ],
    };
    list_uses(&mut b);
    on_forms(&mut b);
    fit_pcurves(&mut b);
    b
}
/// One face on `surface` bounded by one loop of `uses` (edge index, forward), each edge's
/// pcurves fitted, as an open sheet.
fn one_face(
    surface: Surface,
    domain: [[f64; 2]; 2],
    edges: Vec<(Curve, [f64; 2], [u32; 2])>,
    vertices: &[[f64; 3]],
    uses: &[(u32, bool)],
) -> Brep {
    let mut b = Brep {
        version: VERSION,
        tolerance: 1e-7,
        regions: vec![infinite(vec![0])],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: vec![],
        }],
        faces: vec![Face {
            nurbs: None,
            surface,
            domain,
            loops: vec![Loop::Edges {
                edges: uses
                    .iter()
                    .map(|&(edge, forward)| OrientedEdge {
                        edge,
                        forward,
                        pcurve: segment(0., 1.).into(),
                    })
                    .collect(),
            }],
        }],
        edges: edges
            .into_iter()
            .map(|(curve, interval, vertices)| Edge {
                nurbs: None,
                curve,
                interval,
                vertices,
                tolerance: 1e-7,
                uses: vec![],
            })
            .collect(),
        vertices: vertices
            .iter()
            .map(|&point| Vertex {
                point,
                tolerance: 1e-7,
            })
            .collect(),
    };
    list_uses(&mut b);
    on_forms(&mut b);
    fit_pcurves(&mut b);
    b
}
/// A ring of a torus on its NURBS form, closed in u (first and last control rows the same), as
/// SMLib holds the fillet round a hole's rim: bounded by its two circles and the tube's quarter
/// at u = 0, a seam used twice, each on its form.
fn closed_band() -> Brep {
    let (big, small) = (5., 1.);
    let torus = Surface::Torus {
        frame: Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        major_radius: big,
        minor_radius: small,
        tube_start: 0.0,
    };
    let about = |z: f64| Frame {
        origin: [0., 0., z],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    let quarter = Curve::Circle {
        frame: Frame {
            origin: [big, 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 0., 1.],
        },
        radius: small,
    };
    one_face(
        torus,
        [[0., TAU], [0., FRAC_PI_2]],
        vec![
            (
                Curve::Circle {
                    frame: about(0.),
                    radius: big + small,
                },
                [0., TAU],
                [0, 0],
            ),
            (quarter, [0., FRAC_PI_2], [0, 1]),
            (
                Curve::Circle {
                    frame: about(small),
                    radius: big,
                },
                [0., TAU],
                [1, 1],
            ),
        ],
        &[[big + small, 0., 0.], [big, 0., small]],
        &[(0, true), (1, true), (2, false), (1, false)],
    )
}

/// Exact queries on a record: a tetrahedron's faces, one point on each, its outward normals, and
/// rays from inside it meeting the faces they should at the distances they should.
#[test]
fn queries_find_a_tetrahedrons_faces_from_its_record() {
    let b = tetra();
    let q = Query::new(&b);
    let third = 1.0 / 3.0;
    let middles = [
        [third, third, 0.],
        [third, 0., third],
        [third, third, third],
        [0., third, third],
    ];
    for (f, m) in middles.iter().enumerate() {
        let p = Vec3::new(m[0], m[1], m[2]);
        assert!(q.face_contains(f, p, 1e-9), "face {f} at {p:?}");
        assert_eq!(q.faces_at(p, 1e-9).first().map(|x| x.1), Some(f));
    }
    // Off a face's outline, in its plane: not on it.
    assert!(!q.face_contains(0, Vec3::new(0.9, 0.9, 0.), 1e-9));
    // The floor's normal points down, out of the solid.
    let uv = q
        .face_uv(0, Vec3::new(0.2, 0.2, 0.), 1e-9)
        .unwrap_or_default();
    let n = q.face_normal(0, uv).unwrap_or_default();
    assert!(len(Vec3::new(n.x, n.y, n.z + 1.)) < 1e-12, "{n:?}");
    // From inside: down to the floor 0.1 away, and along x to the slanted face x + y + z = 1.
    let o = Vec3::new(0.1, 0.1, 0.1);
    let down = q
        .ray(o, Vec3::new(0., 0., -1.), 1e-9, f64::INFINITY)
        .unwrap();
    assert!(
        down.first()
            .is_some_and(|h| h.1 == 0 && (h.0 - 0.1).abs() < 1e-12),
        "{down:?}"
    );
    let along = q.ray(o, Vec3::X, 1e-9, f64::INFINITY).unwrap();
    assert!(
        along
            .first()
            .is_some_and(|h| h.1 == 2 && (h.0 - 0.7).abs() < 1e-12),
        "{along:?}"
    );
}

/// Which of a tetrahedron's faces face against a curve along its edge from the origin along x,
/// with +z as the normal: run along +x the curve means its faces to face -y, as the wall y = 0
/// does (the floor, facing -z, is square to it and says nothing); run back, the wall faces
/// against it. A point on no face judges none.
#[test]
fn faces_facing_against_a_curve_along_an_edge() {
    let b = tetra();
    let q = Query::new(&b);
    let p = Vec3::new(0.5, 0., 0.);
    let wall = q.faces_at(p, 1e-9);
    assert_eq!(wall.len(), 2, "{wall:?}");
    assert_eq!(
        q.faces_against(Vec3::Z, &[(p, Vec3::X)], 1e-9),
        Vec::<usize>::new()
    );
    assert_eq!(
        q.faces_against(Vec3::Z, &[(p, Vec3::X * -1.0)], 1e-9),
        vec![1]
    );
    let off = Vec3::new(5., 5., 5.);
    assert_eq!(
        q.faces_against(Vec3::Z, &[(off, Vec3::X * -1.0)], 1e-9),
        Vec::<usize>::new()
    );
    // along the normal: no side meant
    assert_eq!(
        q.faces_against(Vec3::Z, &[(p, Vec3::Z)], 1e-9),
        Vec::<usize>::new()
    );
}

/// A tube's side on its NURBS form, as SMLib holds it: its circles drawn within the sag asked
/// for, a line drawn as its ends, the distance from the axis to its seam, points on it and off
/// its ends, and a ray from the axis meeting it at its radius.
#[test]
fn queries_read_a_tube_side_on_its_form() {
    let b = tube();
    let q = Query::new(&b);
    let axis = Vec3::new(1., 2., 0.);
    let off_axis = |p: Vec3| len(Vec3::new(p.x - axis.x, p.y - axis.y, 0.));
    let circle = q.edge_points(0, 1e-4).unwrap_or_default();
    assert!(
        circle.len() > 20
            && circle
                .iter()
                .all(|(_, p)| (off_axis(*p) - 2.0).abs() < 1e-9),
        "{}",
        circle.len()
    );
    assert_eq!(q.edge_points(1, 1e-4).map(|v| v.len()), Some(2));
    let d = q
        .edge_distance(1, Vec3::new(1., 2., 5.5), 1e-4)
        .unwrap_or(f64::NAN);
    assert!((d - 2.0).abs() < 1e-12, "{d}");
    assert!(q.face_contains(0, Vec3::new(1., 4., 5.5), 1e-9));
    assert!(
        q.face_contains(0, Vec3::new(3., 2., 5.5), 1e-9),
        "on the seam"
    );
    assert!(
        !q.face_contains(0, Vec3::new(1., 4., 9.), 1e-9),
        "past the top circle"
    );
    let hit = q
        .ray(Vec3::new(1., 2., 5.5), Vec3::Y, 1e-9, f64::INFINITY)
        .unwrap();
    assert!(
        hit.first()
            .is_some_and(|h| h.1 == 0 && (h.0 - 2.0).abs() < 1e-12),
        "{hit:?}"
    );
}

/// A face's trims are read on their pcurves, not on polygons drawn through them. A disc of radius
/// 100 on the plane z = 0 is bounded by one circle: every point 10⁻⁶ inside it, all the way round,
/// is on the face, and every point 10⁻⁶ outside it is not at an acceptance of 10⁻⁹, but is at
/// 10⁻⁵, which reaches the circle. A 64-gon drawn through the circle lies up to
/// 100 (1 − cos(π/64)) = 0.1205 inside it between its corners, so it put nearly all of the
/// points inside off the face.
#[test]
fn a_point_a_hair_inside_a_round_trim_is_on_its_face() {
    let frame = Frame {
        origin: [0.; 3],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    let b = one_face(
        Surface::Plane {
            origin: [0.; 3],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        },
        [[-200., 200.], [-200., 200.]],
        vec![(
            Curve::Circle {
                frame,
                radius: 100.,
            },
            [0., TAU],
            [0, 0],
        )],
        &[[100., 0., 0.]],
        &[(0, true)],
    );
    let q = Query::new(&b);
    assert!(q.face_contains(0, Vec3::ZERO, 1e-9), "the center");
    for k in 0..360 {
        let (s, c) = det::sin_cos(f64::from(k).to_radians());
        let at = |r: f64| Vec3::new(r * c, r * s, 0.);
        assert!(
            q.face_contains(0, at(100. - 1e-6), 1e-9),
            "{k}°: a hair inside"
        );
        assert!(
            !q.face_contains(0, at(100. + 1e-6), 1e-9),
            "{k}°: a hair outside"
        );
        assert!(
            q.face_contains(0, at(100. + 1e-6), 1e-5),
            "{k}°: outside within the acceptance"
        );
    }
}

/// A face's boundary is measured in space, not in its parameters. The plane whose u axis is 1000
/// mm long and v axis 1 mm, bounded by the square 0..1 of both, is a 1000 × 1 mm strip. A point
/// 0.5 mm past its far end is 0.0005 past it in u: off the face at an acceptance of 0.001 mm,
/// where the parameters read through the slower axis (1 mm a unit) put it within reach. Points
/// 0.0005 mm past the far end or past a long edge are on it at 0.001 and off it at 0.0001.
#[test]
fn a_faces_boundary_is_measured_in_space() {
    let corners = [[0., 0., 0.], [1000., 0., 0.], [1000., 1., 0.], [0., 1., 0.]];
    let side = |i: usize| {
        (
            Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            },
            [0., 1.],
            [i as u32, ((i + 1) % 4) as u32],
        )
    };
    let b = one_face(
        Surface::Plane {
            origin: [0.; 3],
            u_axis: [1000., 0., 0.],
            v_axis: [0., 1., 0.],
        },
        [[-1., 2.], [-1., 2.]],
        (0..4).map(side).collect(),
        &corners,
        &[(0, true), (1, true), (2, true), (3, true)],
    );
    let q = Query::new(&b);
    assert!(
        q.face_contains(0, Vec3::new(500., 0.5, 0.), 1e-9),
        "the middle"
    );
    assert!(
        !q.face_contains(0, Vec3::new(1000.5, 0.5, 0.), 1e-3),
        "0.5 mm past the far end"
    );
    assert!(
        q.face_contains(0, Vec3::new(1000.0005, 0.5, 0.), 1e-3),
        "0.0005 mm past the far end"
    );
    assert!(
        !q.face_contains(0, Vec3::new(1000.0005, 0.5, 0.), 1e-4),
        "0.0005 mm past the far end"
    );
    assert!(
        q.face_contains(0, Vec3::new(500., 1.0005, 0.), 1e-3),
        "0.0005 mm past a long edge"
    );
    assert!(
        !q.face_contains(0, Vec3::new(500., 1.0005, 0.), 1e-4),
        "0.0005 mm past a long edge"
    );
}

/// A ray is not met with a torus face exactly yet, so one that may reach it names the face instead
/// of an answer that would leave the face out; one passing clear of the torus's sphere (radius
/// 5 + 1 about the origin) cannot meet it, and is answered.
#[test]
fn a_ray_names_a_face_it_cannot_meet_exactly() {
    let b = closed_band();
    let q = Query::new(&b);
    assert_eq!(
        q.ray(Vec3::new(0., 0., 0.5), Vec3::X, 1e-9, f64::INFINITY),
        Err(0)
    );
    assert_eq!(
        q.ray(Vec3::new(-20., 0., 10.), Vec3::X, 1e-9, f64::INFINITY),
        Ok(Vec::new())
    );
    assert_eq!(
        q.ray(Vec3::new(-20., 0., 5.5), Vec3::X, 1e-9, f64::INFINITY),
        Err(0)
    );
    // Toward it, but stopping short of its sphere (which starts 14 along): answered.
    assert_eq!(
        q.ray(Vec3::new(-20., 0., 0.5), Vec3::X, 1e-9, 10.),
        Ok(Vec::new())
    );
    // From inside its sphere, the first ray's start, with nothing past `accept` and within
    // `reach` (or a bound that is no number): no meeting can count, so none is answered.
    for (accept, reach) in [(1e-3, 0.), (1e-3, 1e-3), (1e-3, f64::NAN), (f64::NAN, 1.)] {
        assert_eq!(
            q.ray(Vec3::new(0., 0., 0.5), Vec3::X, accept, reach),
            Ok(Vec::new()),
            "{accept} {reach}"
        );
    }
}

/// A tetrahedron seen from above: its slanted face faces the viewer, its floor faces away and its
/// two upright faces are edge-on, so its outline is the slanted face's three edges, each whole.
#[test]
fn a_tetrahedrons_outline_from_above_is_its_slanted_faces_edges() {
    let b = tetra();
    let q = Query::new(&b);
    let out = q.outline_stretches(Vec3::new(0., 0., 1.), 1.0).unwrap();
    // Face 2 (corners 1, 2, 3) is the slanted one: its edges join those corners.
    let corner = |p: Vec3| {
        TETRA
            .iter()
            .position(|c| len(Vec3::new(p.x - c[0], p.y - c[1], p.z - c[2])) < 1e-12)
    };
    let mut ends: Vec<[usize; 2]> = out
        .iter()
        .map(|s| {
            assert!(s.whole, "{s:?}");
            // The edge it names joins the corners it ends at, over its whole interval.
            let edge = &b.edges[s.edge];
            let point = |v: u32| {
                let p = b.vertices[v as usize].point;
                Vec3::new(p[0], p[1], p[2])
            };
            let mut named = [
                corner(point(edge.vertices[0])).unwrap(),
                corner(point(edge.vertices[1])).unwrap(),
            ];
            named.sort_unstable();
            assert_eq!(s.range, edge.interval, "{s:?}");
            let mut e = [corner(s.ends[0]).unwrap(), corner(s.ends[1]).unwrap()];
            e.sort_unstable();
            assert_eq!(e, named, "{s:?}");
            e
        })
        .collect();
    ends.sort_unstable();
    assert_eq!(ends, vec![[1, 2], [1, 3], [2, 3]], "{out:?}");
    // A view that is no unit vector, or not finite, is refused, not taken for one that sees
    // nothing.
    assert!(q.outline_stretches(Vec3::new(0., 0., 2.), 1.0).is_err());
    assert!(q
        .outline_stretches(Vec3::new(f64::NAN, 0., 1.), 1.0)
        .is_err());
    assert!(q.outline_stretches(Vec3::new(0., 0., 1.), 0.0).is_err());
}

/// A tube's side seen across its axis is an open sheet: its border faces the viewer on the half of
/// each circle nearer the viewer, and that half is its outline. The half crosses each circle's
/// start, so it is two stretches, and the stretches stop where the side turns edge-on, square to
/// the view on the axis. The seam is never outline.
#[test]
fn a_tubes_outline_across_its_axis_is_its_rims_near_halves() {
    let b = tube();
    let q = Query::new(&b);
    let out = q.outline_stretches(Vec3::X, 10.0).unwrap();
    assert!(out.iter().all(|s| s.edge != 1), "the seam: {out:?}");
    for rim in [0usize, 2] {
        let mine: Vec<_> = out.iter().filter(|s| s.edge == rim).collect();
        let [t0, t1] = q.edge_interval(rim).unwrap();
        // In the circle's order: from its start, round to the first edge-on point; from the
        // second edge-on point round to its end.
        let [first, second] = mine.as_slice() else {
            panic!("rim {rim}: {out:?}")
        };
        assert!(!first.whole && !second.whole);
        assert_eq!(first.range[0], t0, "{first:?}");
        assert_eq!(second.range[1], t1, "{second:?}");
        assert!(first.range[1] < second.range[0], "{first:?} {second:?}");
        for (s, end) in [(first, 1usize), (second, 0)] {
            let p = s.ends[end];
            // Edge-on: on the plane x = 1 through the axis, 2 from it. A face faces the viewer
            // from a lean of 1e-9 (`outline::FACING`), which a radius of 2 puts 2e-9 off that
            // plane.
            assert!(
                (p.x - 1.).abs() < 1e-8 && ((p.y - 2.).abs() - 2.).abs() < 1e-8,
                "{p:?}"
            );
            // The circle's start and end, on the side facing the viewer.
            assert!((s.ends[1 - end].x - 3.).abs() < 1e-9, "{s:?}");
        }
        // The two edge-on points are the circle's two sides.
        assert!(
            (first.ends[1].y - second.ends[0].y).abs() > 3.9,
            "{first:?} {second:?}"
        );
    }
}

/// A distance measured from an edge's points taken once is the one measured from scratch, bit for
/// bit, at each sag the points are taken at: the tube's circles and seam, from points around
/// them, on them, past their ends, far off and not a number; an edge the record lacks has none
/// either way.
#[test]
fn a_distance_from_an_edges_points_taken_once_is_the_same() {
    let b = tube();
    let q = Query::new(&b);
    let mut seed = 28_830u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 11) as f64 / (1u64 << 53) as f64 * 16.0 - 4.0
    };
    let mut points: Vec<Vec3> = (0..200)
        .map(|_| Vec3::new(next(), next(), next()))
        .collect();
    points.extend([
        Vec3::new(3., 2., 3.),
        Vec3::new(1., 2., 5.5),
        Vec3::new(3., 2., 9.),
        Vec3::new(1e300, -1e300, 0.),
        Vec3::new(f64::NAN, 2., 3.),
        Vec3::new(f64::INFINITY, 2., 3.),
    ]);
    for sag in [1e-6, 1e-4, 1e-2, 0.5] {
        for e in 0..3 {
            let sampled = q.edge_points(e, sag).unwrap();
            for &p in &points {
                let from = q.edge_distance_from(e, &sampled, p).map(f64::to_bits);
                assert_eq!(
                    from,
                    q.edge_distance(e, p, sag).map(f64::to_bits),
                    "edge {e} at {p:?}, sag {sag}"
                );
            }
        }
        assert_eq!(q.edge_distance(7, Vec3::new(1., 2., 3.), sag), None);
    }
    assert_eq!(q.edge_distance_from(7, &[], Vec3::new(1., 2., 3.)), None);
}

/// On an unfilleted T-junction (2 mm plate + 2 mm rib), the shrinking ball from `(0, 0, 0)` on
/// the bottom face settles at exact radius `r = 1.25 mm` (diameter `2.50 mm`), touching the two
/// concave root edges `(±1, 0, 2)`.
#[test]
fn t_junction_shrinking_ball_reaches_exact_2_50mm() {
    let plate = crate::make_box([-15.0, -10.0, 0.0], [30.0, 20.0, 2.0]).unwrap();
    let rib = crate::make_box([-1.0, -10.0, 2.0], [2.0, 20.0, 8.0]).unwrap();
    let body = crate::boolean::boolean(plate, rib, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let rec = body.to_record().unwrap().0;
    let q = Query::new(&rec);
    for (f, face) in rec.faces.iter().enumerate() {
        let ok = matches!(
            face.surface,
            Surface::Plane { .. } | Surface::PlaneThrough { .. }
        );
        assert!(ok, "face {f} surface is not Plane: {:?}", face.surface);
    }
    let p = Vec3::new(0.0, 0.0, 0.0);
    let n = Vec3::new(0.0, 0.0, 1.0);
    let accept = 1e-6;
    let (hits, untested) = q.ray_known(p, n, accept, f64::INFINITY);
    assert!(untested.is_none(), "hits={hits:?} untested={untested:?}");
    let ray_t = hits[0].0;
    assert!((ray_t - 10.0).abs() < 1e-6, "ray_t={ray_t}, hits={hits:?}");
    // Also test a point on x = -15 (left end) and y = -10 (T-shaped front face).
    for (pt, dir) in [
        (Vec3::new(-15.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0)),
        (Vec3::new(0.0, -10.0, 1.0), Vec3::new(0.0, 1.0, 0.0)),
        (Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
    ] {
        let (h, u) = q.ray_known(pt, dir, accept, f64::INFINITY);
        assert!(
            u.is_none(),
            "ray from {pt:?} along {dir:?}: hits={h:?} untested={u:?}"
        );
        let r0 = 0.5 * h[0].0;
        let c0 = Vec3::new(pt.x + dir.x * r0, pt.y + dir.y * r0, pt.z + dir.z * r0);
        let (b0, bu) = q.closest_in_ball_known(c0, r0, accept);
        assert!(
            bu.is_empty(),
            "ball from {pt:?} r={r0}: best={b0:?} untested={bu:?}"
        );
    }
    let shrink = |q_pt: Vec3, r: f64| -> Option<f64> {
        let (dx, dy, dz) = (q_pt.x - p.x, q_pt.y - p.y, q_pt.z - p.z);
        let d2 = dx * dx + dy * dy + dz * dz;
        let proj = n.x * dx + n.y * dy + n.z * dz;
        if !(d2 > accept * accept && proj > accept) {
            return None;
        }
        let next = d2 / (2.0 * proj);
        (next.is_finite() && next > 0.0 && next < r).then_some(next)
    };
    let mut r = 0.5 * ray_t;
    for _ in 0..32 {
        let tol = (1e-4 * r).max(1e-5);
        let c = Vec3::new(p.x + n.x * r, p.y + n.y * r, p.z + n.z * r);
        let (best, u) = q.closest_in_ball_known(c, r, accept);
        assert!(u.is_empty(), "r={r} best={best:?} untested={u:?}");
        let Some((d, _, pt)) = best else { break };
        if d >= r - tol {
            break;
        }
        let Some(r_next) = shrink(pt, r) else {
            break;
        };
        r = r_next;
    }
    assert!((2.0 * r - 2.5).abs() < 1e-3, "diameter = {}", 2.0 * r);
}

/// On the tube's cylinder face (frame origin at z = 3, rims at z = 3 and z = 8, standard
/// angle-in-u NURBS), `cylinder_angle_in_v` is `Some(false)` and `cylinder_axial_extent` reports
/// `[0.0, 5.0]` from the frame origin within tolerance.
#[test]
fn cylinder_axial_extent_and_angle_in_v_read_a_tube_face() {
    let b = tube();
    let q = Query::new(&b);
    assert_eq!(q.cylinder_angle_in_v(0), Some(false));
    let ext = q.cylinder_axial_extent(0, 1e-5).unwrap();
    assert!(ext.within_tolerance, "{ext:?}");
    assert!(
        ext.range[0].abs() < 1e-9 && (ext.range[1] - 5.0).abs() < 1e-9,
        "{ext:?}"
    );
}

/// `sharp_edge_side` distinguishes outward, inward, and unreadable/unclassifiable edges instead of
/// collapsing failures and smooth edges into inward.
#[test]
fn sharp_edge_side_classifies_outward_inward_and_unreadable() {
    let b = tetra();
    let q = Query::new(&b);
    for e in 0..b.edges.len() {
        assert_eq!(q.sharp_edge_side(e, 0.05, 1e-6), Some(true), "edge {e}");
    }
    assert_eq!(q.sharp_edge_side(b.edges.len(), 0.05, 1e-6), None);
    for angle in [0.0, f64::NAN, std::f64::consts::PI, 2.5] {
        assert_eq!(q.sharp_edge_side(0, angle, 1e-6), None, "angle {angle}");
    }

    let mut inverted = tetra();
    for shell in &mut inverted.shells {
        if let Shell::Faces { faces, .. } = shell {
            for f in faces {
                f.forward = !f.forward;
            }
        }
    }
    let qi = Query::new(&inverted);
    for e in 0..inverted.edges.len() {
        assert_eq!(qi.sharp_edge_side(e, 0.05, 1e-6), Some(false), "edge {e}");
    }

    let mut bad_interval = tetra();
    bad_interval.edges[0].interval = [f64::NAN, 1.0];
    assert_eq!(
        Query::new(&bad_interval).sharp_edge_side(0, 0.05, 1e-6),
        None
    );

    let mut moved_face = tetra();
    let f = moved_face.edges[0].uses[0].face as usize;
    moved_face.faces[f].surface = Surface::Plane {
        origin: [0., 0., 100.],
        u_axis: [1., 0., 0.],
        v_axis: [0., 1., 0.],
    };
    assert_eq!(Query::new(&moved_face).sharp_edge_side(0, 0.05, 1e-6), None);

    let t = tube();
    let qt = Query::new(&t);
    for e in 0..t.edges.len() {
        assert_eq!(qt.sharp_edge_side(e, 0.05, 1e-6), None, "tube edge {e}");
    }
}

/// Which face a tetrahedron's edge along +y from the origin carries on past: the floor (z = 0)
/// runs on past it along -x and the wall x = 0 along -z, so each of those leaves by its own face,
/// whole. Straight up leaves by the floor, square to it and held by none of it.
#[test]
fn an_edge_leaves_by_the_face_it_carries_on_past() {
    let b = tetra();
    let q = Query::new(&b);
    let e = 0;
    assert_eq!(
        b.edges[e].curve,
        Curve::Line {
            start: [0., 0., 0.],
            end: [0., 1., 0.]
        }
    );
    let (floor, wall) = (0, 3);
    let past = |leave: Vec3| q.face_past_edge(e, 0.5, leave, 1e-9).unwrap();
    let out = past(Vec3::new(-1., 0., 0.));
    assert_eq!((out.face, out.forward), (floor, true), "{out:?}");
    assert!((out.held - 1.).abs() < 1e-12, "{out:?}");
    let down = past(Vec3::new(0., 0., -1.));
    assert_eq!((down.face, down.forward), (wall, false), "{down:?}");
    assert!((down.held - 1.).abs() < 1e-12, "{down:?}");
    let up = past(Vec3::new(0., 0., 1.));
    assert_eq!(up.face, floor, "{up:?}");
    assert!(up.held < 1e-12, "{up:?}");
    assert_eq!(q.face_past_edge(b.edges.len(), 0.5, Vec3::X, 1e-9), None);
}

#[test]
fn an_edge_names_the_face_holding_most_of_a_direction() {
    // Straight up from the floor's edge the floor carries on past it across, holding none of the
    // way; the wall holds all of it.
    let b = tetra();
    let q = Query::new(&b);
    let (e, floor, wall) = (0, 0, 3);
    let up = Vec3::new(0., 0., 1.);
    assert_eq!(
        q.face_past_edge(e, 0.5, up, 1e-9).map(|p| p.face),
        Some(floor)
    );
    let held = q.face_holding(e, 0.5, up, 1e-9).unwrap();
    assert_eq!(held.face, wall, "{held:?}");
    assert!((held.held - 1.).abs() < 1e-12, "{held:?}");
    let out = q
        .face_holding(e, 0.5, Vec3::new(-1., 0., 0.), 1e-9)
        .unwrap();
    assert_eq!(out.face, floor, "{out:?}");
    assert!((out.held - 1.).abs() < 1e-12, "{out:?}");
    assert_eq!(q.face_holding(b.edges.len(), 0.5, up, 1e-9), None);
}
