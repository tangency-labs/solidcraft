// Written for solidcorex. Apache-2.0.
//! Hand-made body records for the structure and build tests: planar faces on lines, a cylinder
//! with its seam, each numbered in canonical order. Pcurves are written for the planar faces
//! (the record's uv on a plane is `origin + u * u_axis + v * v_axis`), so the records are
//! complete as solidcore saves them.

#![allow(dead_code, clippy::unwrap_used, clippy::indexing_slicing)]

use solidcraft_solidcore_compat::record::{
    Brep, Curve, Curve2, Edge, EdgeUseRef, Face, Frame, Loop, OrientedEdge, OrientedFace, Region,
    Shell, Surface, Vertex,
};

pub const TOL: f64 = 1e-7;

/// A degree-1 pcurve from `a` to `b` over `[t0, t1]`.
pub fn segment2(a: [f64; 2], b: [f64; 2], t0: f64, t1: f64) -> Curve2 {
    Curve2::Spline {
        knots: vec![t0, t0, t1, t1],
        points: vec![a, b],
    }
}

/// Every edge's use list as the canonical walk meets it (faces all forward).
pub fn list_uses(b: &mut Brep) {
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

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The coordinates of `p` in the plane `o + u a + v b` (a, b square and of any length).
fn plane_uv(p: [f64; 3], o: [f64; 3], a: [f64; 3], b: [f64; 3]) -> [f64; 2] {
    let d = minus(p, o);
    let dot = |x: [f64; 3], y: [f64; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
    [dot(d, a) / dot(a, a), dot(d, b) / dot(b, b)]
}

/// Planar faces, one per vertex cycle, grouped into shells; edges and vertices numbered in
/// canonical order as the cycles first meet them. Each face is the plane through its cycle's
/// first three points (its natural normal is the cycle's), with true pcurves.
pub fn faceted(points: &[[f64; 3]], shells: &[&[&[usize]]], regions: Vec<Region>) -> Brep {
    let mut b = Brep {
        tolerance: TOL,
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
                tolerance: TOL,
            });
            b.vertices.len() as u32 - 1
        })
    };
    let mut by_pair = std::collections::HashMap::new();
    for cycles in shells {
        let mut uses = Vec::new();
        for cycle in *cycles {
            let [o, p, q] = [0, 1, 2].map(|k| points[cycle[k]]);
            let (ua, va) = (minus(p, o), minus(q, o));
            let mut loop_ = Vec::new();
            for k in 0..cycle.len() {
                let (a, z) = (cycle[k], cycle[(k + 1) % cycle.len()]);
                let (edge, forward) = if let Some(&e) = by_pair.get(&(z, a)) {
                    (e, false)
                } else {
                    let vs = [vertex(&mut b, a), vertex(&mut b, z)];
                    b.edges.push(Edge {
                        nurbs: None,
                        curve: Curve::Line {
                            start: points[a],
                            end: points[z],
                        },
                        interval: [0.0, 1.0],
                        vertices: vs,
                        tolerance: TOL,
                        uses: vec![],
                    });
                    let e = b.edges.len() as u32 - 1;
                    by_pair.insert((a, z), e);
                    (e, true)
                };
                let (pa, pz) = (
                    plane_uv(points[a], o, ua, va),
                    plane_uv(points[z], o, ua, va),
                );
                loop_.push(OrientedEdge {
                    edge,
                    forward,
                    pcurve: if forward {
                        segment2(pa, pz, 0.0, 1.0)
                    } else {
                        // The pcurve runs along the edge, min to max, whatever `forward` says.
                        segment2(pz, pa, 0.0, 1.0)
                    },
                });
            }
            uses.push(OrientedFace {
                face: b.faces.len() as u32,
                forward: true,
            });
            b.faces.push(Face {
                nurbs: None,
                surface: Surface::Plane {
                    origin: o,
                    u_axis: ua,
                    v_axis: va,
                },
                domain: [[-10.0, 10.0], [-10.0, 10.0]],
                loops: vec![Loop::Edges { edges: loop_ }],
            });
        }
        b.shells.push(Shell::Faces {
            faces: uses,
            wires: vec![],
        });
    }
    list_uses(&mut b);
    b
}

pub fn infinite(shells: Vec<u32>) -> Region {
    Region {
        shells,
        void: false,
    }
}

pub const SQUARE: [[f64; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]];

pub fn sheet() -> Brep {
    faceted(&SQUARE, &[&[&[0, 1, 2, 3]]], vec![infinite(vec![0])])
}

pub const TETRA: [[f64; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
pub const TETRA_FACES: [&[usize]; 4] = [&[0, 2, 1], &[0, 1, 3], &[1, 2, 3], &[0, 3, 2]];

/// A tetrahedron: normals out of the material.
pub fn tetra() -> Brep {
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

/// A tetrahedron with a tetrahedral void inside it (the void's faces wound the other way).
pub fn hollow() -> Brep {
    let mut points = TETRA.to_vec();
    points.extend(TETRA.map(|p| p.map(|x| 0.2 + 0.1 * x)));
    let inner: Vec<Vec<usize>> = TETRA_FACES
        .iter()
        .map(|c| c.iter().rev().map(|i| i + 4).collect())
        .collect();
    let inner: Vec<&[usize]> = inner.iter().map(Vec::as_slice).collect();
    faceted(
        &points,
        &[&TETRA_FACES, &inner],
        vec![
            infinite(vec![0]),
            Region {
                shells: vec![0, 1],
                void: false,
            },
            Region {
                shells: vec![1],
                void: true,
            },
        ],
    )
}

/// The sheet with a vertex loop inside it, a wire shell and a vertex shell beside it.
pub fn sheet_with_lower_forms() -> Brep {
    let mut b = sheet();
    let n = b.vertices.len() as u32;
    b.vertices.extend(
        [[2., 0., 0.], [3., 0., 0.], [0.5, 0.5, 0.], [5., 5., 5.]].map(|point| Vertex {
            point,
            tolerance: TOL,
        }),
    );
    b.edges.push(Edge {
        nurbs: None,
        curve: Curve::Line {
            start: [2., 0., 0.],
            end: [3., 0., 0.],
        },
        interval: [0.0, 1.0],
        vertices: [n, n + 1],
        tolerance: TOL,
        uses: vec![],
    });
    b.faces[0].loops.push(Loop::Vertex { vertex: n + 2 });
    b.shells.push(Shell::Wire { edges: vec![4] });
    b.shells.push(Shell::Vertex { vertex: n + 3 });
    b.regions[0].shells.extend([1, 2]);
    b
}

pub fn frame(origin: [f64; 3]) -> Frame {
    Frame {
        origin,
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    }
}

/// The whole circle of `radius` about the z axis at height `z` as one rational form of four
/// quarter arcs over `[0, 4]`, a unit of parameter per quarter.
pub fn circle_form(radius: f64, z: f64) -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let r = radius;
    // Nine homogeneous points of the standard four-arc circle, starting at angle 0.
    let pts = [
        [r, 0.0, 1.0],
        [r, r, w],
        [0.0, r, 1.0],
        [-r, r, w],
        [-r, 0.0, 1.0],
        [-r, -r, w],
        [0.0, -r, 1.0],
        [r, -r, w],
        [r, 0.0, 1.0],
    ];
    Curve::RationalSpline {
        knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        homogeneous: pts
            .iter()
            .map(|p| {
                let wt = p[2];
                // A corner point `[r, r]` is the control point; its homogeneous form scales by w.
                [p[0] * wt, p[1] * wt, z * wt, wt]
            })
            .collect(),
    }
}

/// The record of a solid cylinder of `radius` about the z axis from `z = 0` to `z = height`:
/// a cylinder wall with its seam, two plane caps, circles with their NURBS forms. Faces: 0 wall,
/// 1 bottom, 2 top. The wall's pcurves are lines in the NURBS form's (u, v); they are written
/// as the pin writes them (u the quarter-arc parameter over `[0, 4]`, v the height).
pub fn cylinder(radius: f64, height: f64) -> Brep {
    use solidcraft_solidcore_compat::record::Curve2 as C2;
    let r = radius;
    let h = height;
    let wall_form = {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let ring = |z: f64| -> Vec<[f64; 4]> {
            [
                [r, 0.0, 1.0],
                [r, r, w],
                [0.0, r, 1.0],
                [-r, r, w],
                [-r, 0.0, 1.0],
                [-r, -r, w],
                [0.0, -r, 1.0],
                [r, -r, w],
                [r, 0.0, 1.0],
            ]
            .iter()
            .map(|p| [p[0] * p[2], p[1] * p[2], z * p[2], p[2]])
            .collect()
        };
        // u runs round (nine points), v along the axis (two rows): rows are indexed along u.
        let bottom = ring(0.0);
        let top = ring(h);
        Surface::RationalSpline {
            u_knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
            v_knots: vec![0., 0., h, h],
            homogeneous: bottom
                .into_iter()
                .zip(top)
                .map(|(a, b)| vec![a, b])
                .collect(),
        }
    };
    // Vertices: 0 at (r, 0, 0), 1 at (r, 0, h). Edges: 0 the seam (a line), 1 the bottom circle,
    // 2 the top circle.
    let vertices = vec![
        Vertex {
            point: [r, 0., 0.],
            tolerance: TOL,
        },
        Vertex {
            point: [r, 0., h],
            tolerance: TOL,
        },
    ];
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let edges = vec![
        Edge {
            curve: line([r, 0., 0.], [r, 0., h]),
            nurbs: None,
            interval: [0., 1.],
            vertices: [0, 1],
            tolerance: TOL,
            uses: vec![],
        },
        Edge {
            curve: Curve::Circle {
                frame: frame([0., 0., 0.]),
                radius: r,
            },
            nurbs: Some(circle_form(r, 0.0)),
            interval: [0., 4.],
            vertices: [0, 0],
            tolerance: TOL,
            uses: vec![],
        },
        Edge {
            curve: Curve::Circle {
                frame: frame([0., 0., h]),
                radius: r,
            },
            nurbs: Some(circle_form(r, h)),
            interval: [0., 4.],
            vertices: [1, 1],
            tolerance: TOL,
            uses: vec![],
        },
    ];
    // Wall loop about its natural normal (out of the cylinder), counter-clockwise in (u, v):
    // bottom circle forward (u 0..4 at v 0), seam up (v 0..h at u 4), top circle backward (u 4..0
    // at v h), seam down (v h..0 at u 0).
    let wall = Face {
        surface: Surface::Cylinder {
            frame: frame([0., 0., 0.]),
            radius: r,
        },
        nurbs: Some(wall_form),
        domain: [[0., 4.], [0., h]],
        loops: vec![Loop::Edges {
            edges: vec![
                OrientedEdge {
                    edge: 1,
                    forward: true,
                    pcurve: C2::Spline {
                        knots: vec![0., 0., 4., 4.],
                        points: vec![[0., 0.], [4., 0.]],
                    },
                },
                OrientedEdge {
                    edge: 0,
                    forward: true,
                    pcurve: C2::Spline {
                        knots: vec![0., 0., 1., 1.],
                        points: vec![[4., 0.], [4., h]],
                    },
                },
                OrientedEdge {
                    edge: 2,
                    forward: false,
                    pcurve: C2::Spline {
                        knots: vec![0., 0., 4., 4.],
                        points: vec![[0., h], [4., h]],
                    },
                },
                OrientedEdge {
                    edge: 0,
                    forward: false,
                    pcurve: C2::Spline {
                        knots: vec![0., 0., 1., 1.],
                        points: vec![[0., 0.], [0., h]],
                    },
                },
            ],
        }],
    };
    // The caps: planes with u, v the world x, y. The top's normal is +z (out), the bottom's must
    // be -z, so its frame is turned: u_axis = +x, v_axis = -y gives u x v = -z.
    let disc = |z: f64, v_axis: [f64; 3], edge: u32, forward: bool, vy: f64| Face {
        surface: Surface::Plane {
            origin: [0., 0., z],
            u_axis: [1., 0., 0.],
            v_axis,
        },
        nurbs: None,
        domain: [[-r - 1., r + 1.], [-r - 1., r + 1.]],
        loops: vec![Loop::Edges {
            edges: vec![OrientedEdge {
                edge,
                forward,
                pcurve: C2::RationalSpline {
                    knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
                    homogeneous: {
                        let w = std::f64::consts::FRAC_1_SQRT_2;
                        // The circle in the plane's (u, v): v is vy times world y.
                        [
                            [r, 0.0, 1.0],
                            [r, vy * r, w],
                            [0.0, vy * r, 1.0],
                            [-r, vy * r, w],
                            [-r, 0.0, 1.0],
                            [-r, -vy * r, w],
                            [0.0, -vy * r, 1.0],
                            [r, -vy * r, w],
                            [r, 0.0, 1.0],
                        ]
                        .iter()
                        .map(|p| [p[0] * p[2], p[1] * p[2], p[2]])
                        .collect()
                    },
                },
            }],
        }],
    };
    // Bottom: normal -z. Its loop, seen from -z, runs counter-clockwise, which is the circle's
    // own direction seen from +z reversed: the circle backward.
    let bottom = disc(0., [0., -1., 0.], 1, false, -1.0);
    // Top: normal +z, the circle forward (counter-clockwise from +z).
    let top = disc(h, [0., 1., 0.], 2, true, 1.0);
    let mut b = Brep {
        tolerance: TOL,
        regions: vec![
            infinite(vec![0]),
            Region {
                shells: vec![0],
                void: false,
            },
        ],
        shells: vec![Shell::Faces {
            faces: vec![
                OrientedFace {
                    face: 0,
                    forward: true,
                },
                OrientedFace {
                    face: 1,
                    forward: true,
                },
                OrientedFace {
                    face: 2,
                    forward: true,
                },
            ],
            wires: vec![],
        }],
        faces: vec![wall, bottom, top],
        edges,
        vertices,
    };
    // The canonical order walks the wall's loop (bottom circle, seam, top circle), so edges are
    // met as 1, 0, 2: renumber to that order.
    b.edges.swap(0, 1);
    for f in &mut b.faces {
        for l in &mut f.loops {
            if let Loop::Edges { edges } = l {
                for u in edges {
                    u.edge = [1, 0, 2][u.edge as usize];
                }
            }
        }
    }
    // Vertices in the order the (renumbered) edges meet them: the bottom circle's vertex 0 first.
    list_uses(&mut b);
    b
}
