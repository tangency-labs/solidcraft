//! The record's B-rep and the kernel's, both ways ([`solidcore_convert::brep`]). These are the
//! tests of the conversion that SolidCraft's flat-array hop had (crates/smlib `import/tests.rs`,
//! `export/tests.rs`, `core/convert_tests.rs`), on the direct conversion.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::type_complexity,
    clippy::single_match_else,
    clippy::redundant_closure_for_method_calls,
    clippy::redundant_closure,
    clippy::panic
)] // a test's fixtures
use solidcore::eval::Frame;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::{Kernel, KernelOptions, UpstreamFixes};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::Point2;
use solidcore::offset::offset_executive::p1::OffsetExecutive;
use solidcore::offset::offset_executive::p2::{offset_brep_simple, OffsetOptions};
use solidcore::primitive::api_primitives as primitives;
use solidcore::prism::extrude::extrude_region;
use solidcore::prism::profile::{Loop2, Region2, Seg2};
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::edge::NotificationStores;
use solidcore::topology::integrity;
use solidcore::{Brep, Vec3};
use solidcore_convert::brep::{to_kernel, to_kernel_body, to_record, Order, Unsupported};
use solidcore_record::brep::{
    Brep as Record, Curve, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace,
    Region, Shell, Surface, Vertex, VERSION,
};

fn kernel() -> Kernel {
    let mut k = Kernel::new(&KernelOptions::default());
    k.fixes = UpstreamFixes::all();
    k
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-9, &attrs).unwrap()
}

fn valid(k: &mut Kernel, b: &mut Brep) {
    let c = check_brep(k, b, CheckLevel::Level2).unwrap();
    assert_eq!(
        c.pointers,
        solidcore::topology::brep::validation::PointerCheck::Passed,
        "pointers"
    );
    assert_eq!(
        c.assert_valid,
        Some(true),
        "{:?}",
        c.reports
            .reports()
            .iter()
            .filter(|r| !r.ok)
            .map(|r| r.format_log_message())
            .collect::<Vec<_>>()
    );
}

/// The cube `[0, s]^3`, written as the record says a body is (canonical order, every face a plane
/// on unit axes, loops counter-clockwise seen from the plane's natural normal, which points out).
fn cube(s: f64) -> Record {
    let c = [
        [0., 0., 0.],
        [s, 0., 0.],
        [s, s, 0.],
        [0., s, 0.],
        [0., 0., s],
        [s, 0., s],
        [s, s, s],
        [0., s, s],
    ];
    // Each face: its corner cycle (counter-clockwise from outside), its plane's origin and axes.
    let x = [1.0, 0.0, 0.0];
    let y = [0.0, 1.0, 0.0];
    let z = [0.0, 0.0, 1.0];
    let neg = |a: [f64; 3]| [-a[0], -a[1], -a[2]];
    let faces: [([usize; 4], [f64; 3], [f64; 3], [f64; 3]); 6] = [
        ([0, 3, 2, 1], c[0], y, x),      // bottom, normal -z
        ([4, 5, 6, 7], c[4], x, y),      // top, +z
        ([0, 1, 5, 4], c[0], x, z),      // front, -y
        ([1, 2, 6, 5], c[1], y, z),      // right, +x
        ([2, 3, 7, 6], c[2], neg(x), z), // back, +y
        ([3, 0, 4, 7], c[3], neg(y), z), // left, -x
    ];
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<EdgeUseRef>> = Vec::new();
    let mut out = Vec::new();
    for (fi, (cycle, o, u, v)) in faces.iter().enumerate() {
        let uv = |p: [f64; 3]| {
            let d = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
            [
                d[0] * u[0] + d[1] * u[1] + d[2] * u[2],
                d[0] * v[0] + d[1] * v[1] + d[2] * v[2],
            ]
        };
        let mut edges = Vec::new();
        for k in 0..4 {
            let (a, b) = (cycle[k], cycle[(k + 1) % 4]);
            let (e, forward) = match ends.iter().position(|&(s, t)| (s, t) == (b, a)) {
                Some(e) => (e, false),
                None => {
                    ends.push((a, b));
                    uses.push(Vec::new());
                    (ends.len() - 1, true)
                }
            };
            uses[e].push(EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: k as u32,
                upper: !forward,
            });
            let (s0, t0) = ends[e];
            edges.push(OrientedEdge {
                edge: e as u32,
                forward,
                pcurve: Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![uv(c[s0]), uv(c[t0])],
                }
                .into(),
            });
        }
        out.push(Face {
            nurbs: None,
            surface: Surface::Plane {
                origin: *o,
                u_axis: *u,
                v_axis: *v,
            },
            domain: [[0.0, s], [0.0, s]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    let mut vertex_of: Vec<Option<u32>> = vec![None; 8];
    let mut vertices = Vec::new();
    let mut number = |i: usize, vertices: &mut Vec<Vertex>| {
        *vertex_of[i].get_or_insert_with(|| {
            vertices.push(Vertex {
                point: c[i],
                tolerance: 1e-6,
            });
            vertices.len() as u32 - 1
        })
    };
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(s0, t0), uses)| {
            let vs = [number(s0, &mut vertices), number(t0, &mut vertices)];
            Edge {
                nurbs: None,
                curve: Curve::Line {
                    start: c[s0],
                    end: c[t0],
                },
                interval: [0.0, 1.0],
                vertices: vs,
                tolerance: 1e-6,
                uses,
            }
        })
        .collect();
    Record {
        version: VERSION,
        tolerance: 1e-6,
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
            faces: (0..6)
                .map(|face| OrientedFace {
                    face,
                    forward: true,
                })
                .collect(),
            wires: vec![],
        }],
        faces: out,
        edges,
        vertices,
    }
}

/// Every record index names a kernel entity, and each kernel face and vertex once.
fn order_is_total(o: &Order, r: &Record, b: &Brep) {
    assert_eq!(o.faces.len(), r.faces.len());
    assert_eq!(o.edges.len(), r.edges.len());
    assert_eq!(o.vertices.len(), r.vertices.len());
    let mut faces = o.faces.clone();
    faces.sort_unstable_by_key(|f| f.index());
    faces.dedup();
    assert_eq!(faces.len(), b.face_list().len());
    for e in &o.edges {
        assert!(b.edge_list().contains(e));
    }
}

#[test]
fn a_cube_record_builds_the_kernels_cube() {
    let mut k = kernel();
    let r = cube(10.0);
    r.validate().unwrap();
    let (mut b, order) = to_kernel(&mut k, &r, true).unwrap();
    assert_eq!(
        [
            b.face_list().len(),
            b.edge_list().len(),
            b.vertex_list().len()
        ],
        [6, 12, 8]
    );
    assert!(is_manifold_solid(&b).unwrap());
    assert!((volume(&k, &mut b) - 1000.0).abs() < 1e-6);
    valid(&mut k, &mut b);
    order_is_total(&order, &r, &b);
    // Record vertex i is the kernel vertex at its point.
    for (i, v) in order.vertices.iter().enumerate() {
        let p = b.vertex(*v).unwrap().point;
        assert_eq!([p.x, p.y, p.z], r.vertices[i].point, "vertex {i}");
    }
}

#[test]
fn a_pcurve_support_may_extend_past_its_edge_interval() {
    let mut record = cube(1.0);
    let Curve::Line { start, end } = &record.edges[0].curve else {
        panic!("cube line")
    };
    let (start, end) = (*start, *end);
    record.edges[0].curve = Curve::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![start, end],
    };
    record.edges[0].interval = [0.0, f64::from_bits(1.0_f64.to_bits() - 2)];
    record.validate().unwrap();
    let original = record.faces.clone();
    let mut k = kernel();
    let (mut body, _) = to_kernel(&mut k, &record, true).unwrap();
    let (saved, _) = to_record(&mut k, &mut body).unwrap();
    assert_eq!(
        saved.faces.iter().map(|f| &f.loops).collect::<Vec<_>>(),
        original.iter().map(|f| &f.loops).collect::<Vec<_>>()
    );
}

/// A pcurve whose last span is shorter than the kernel's zero for its knots
/// (`EFF_ZERO (1 + |t|)`, the scaled zero of its end knots) goes round: the kernel takes knots
/// that close as one, so the span is empty and its control point bears on no parameter of the
/// curve's domain. It is dropped, so no knot of the record repeats more than degree + 1 times.
/// What is left ends at knot 1, short of its edge's end `1 + d`, so its end knots are moved to the
/// edge's end: a pcurve that does not cover its edge cannot be read over the edge's interval.
/// The span is the one a STEP import cut onto the parameter it computed for a vertex at a knot
/// of a circle's form (NIST `nist_ftc_09_asme1_rd.stp` #5384: edge end `2 + 1.2785e-12` on the
/// form's knot 2; solidcore#3387).
#[test]
fn a_pcurve_span_shorter_than_the_kernels_knot_zero_goes_round() {
    let d = 2.000_000_000_001_278_5 - 2.0;
    let mut record = square(1.0);
    record.edges[0].interval = [0.0, 1.0 + d];
    record.faces[0].loops = match &record.faces[0].loops[..] {
        [Loop::Edges { edges }] => {
            let mut edges = edges.clone();
            edges[0].pcurve = Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0 + d, 1.0 + d],
                points: vec![[0.0, 0.0], [1.0, 0.0], [1.0 + d, 0.0]],
            }
            .into();
            vec![Loop::Edges { edges }]
        }
        _ => panic!("square loop"),
    };
    record.validate().unwrap();
    let mut k = kernel();
    let (mut body, _) = to_kernel(&mut k, &record, true).unwrap();
    let (saved, _) = to_record(&mut k, &mut body).unwrap();
    assert_eq!(
        [saved.faces.len(), saved.edges.len(), saved.vertices.len()],
        [1, 4, 4]
    );
    let [Loop::Edges { edges }] = &saved.faces[0].loops[..] else {
        panic!("saved loop")
    };
    let pcurve = &edges.iter().find(|u| u.edge == 0).unwrap().pcurve;
    assert_eq!(
        *pcurve,
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0 + d, 1.0 + d],
            points: vec![[0.0, 0.0], [1.0, 0.0]],
        }
        .into()
    );
    let (mut back, _) = to_kernel(&mut k, &saved, true).unwrap();
    valid(&mut k, &mut back);
    let (again, _) = to_record(&mut k, &mut back).unwrap();
    assert_eq!(again, saved);
}

#[test]
fn records_the_conversion_cannot_carry_are_refused() {
    let mut k = kernel();
    let mut r = cube(1.0);
    r.version = 3;
    assert!(matches!(
        to_kernel(&mut k, &r, true),
        Err(Unsupported::Invalid(_))
    ));
    let mut r = cube(1.0);
    r.shells = vec![Shell::Vertex { vertex: 0 }];
    assert!(to_kernel(&mut k, &r, true).is_err());
    let mut r = cube(1.0);
    r.edges[0].tolerance = 2.0;
    assert!(matches!(
        to_kernel(&mut k, &r, true),
        Err(Unsupported::NotYet(_))
    ));
}

/// Each primitive goes to the record with its analytic kinds, validates, and comes back to the
/// same body: the same counts and volume, valid, and the same record again.
#[test]
fn every_primitive_goes_round_unchanged() {
    let o = Vec3::new(1.0, 2.0, 3.0);
    let makers: [(&str, fn(&mut Kernel, Vec3) -> Brep, &[&str]); 5] = [
        (
            "box",
            |k, o| primitives::create_box(k, o, 2.0, 3.0, 4.0).unwrap(),
            &["plane"],
        ),
        (
            "cylinder",
            |k, o| primitives::create_cylinder(k, o, 15.0, 50.0).unwrap(),
            &["plane", "cylinder"],
        ),
        (
            "sphere",
            |k, o| primitives::create_sphere(k, o, 12.0).unwrap(),
            &["sphere"],
        ),
        (
            "frustum",
            |k, o| primitives::create_cone(k, o, 10.0, 4.0, 20.0).unwrap(),
            &["plane", "cone"],
        ),
        (
            "torus",
            |k, o| primitives::create_torus(k, o, 22.0, 4.0).unwrap(),
            &["torus"],
        ),
    ];
    for (name, make, kinds) in makers {
        let mut k = kernel();
        let mut b = make(&mut k, o);
        let v0 = volume(&k, &mut b);
        let (r, order) = to_record(&mut k, &mut b).unwrap();
        r.validate_built().unwrap_or_else(|e| panic!("{name}: {e}"));
        order_is_total(&order, &r, &b);
        for f in &r.faces {
            let kind = match f.surface {
                Surface::Plane { .. } => "plane",
                Surface::Cylinder { .. } => "cylinder",
                Surface::Cone { .. } => "cone",
                Surface::Sphere { .. } => "sphere",
                Surface::Torus { .. } => "torus",
                _ => "other",
            };
            assert!(kinds.contains(&kind), "{name}: a {kind} face");
        }
        let (mut back, _) = to_kernel(&mut k, &r, true).unwrap();
        assert_eq!(back.face_list().len(), b.face_list().len(), "{name}");
        assert_eq!(back.edge_list().len(), b.edge_list().len(), "{name}");
        let v1 = volume(&k, &mut back);
        assert!((v1 - v0).abs() <= 1e-9 * v0, "{name}: {v0} -> {v1}");
        valid(&mut k, &mut back);
        let (again, _) = to_record(&mut k, &mut back).unwrap();
        assert_eq!(again, r, "{name}: the record changed on a round trip");
    }
}

/// A revolution of a line parallel to its axis is that cylinder exactly, and goes as one. A
/// spline profile a hair off a line (solidcore#2540's sliver) is no cylinder: it goes as the
/// revolution's NURBS, never as a cylinder the check then refuses.
#[test]
fn only_a_revolution_proved_on_its_cylinder_goes_as_one() {
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let line = Curve::Line {
        start: [5.0, 0.0, 0.0],
        end: [5.0, 0.0, 4.0],
    };
    let exact = Surface::PlacedRevolution {
        profile: Box::new(line),
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        matrix: identity,
        forward: true,
    };
    let bent = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![
            [5.0, 0.0, 0.0],
            [5.0 + 7e-7, 0.0, 4.0 / 3.0],
            [5.0 + 4e-7, 0.0, 8.0 / 3.0],
            [5.0, 0.0, 4.0],
        ],
    };
    let sliver = Surface::PlacedRevolution {
        profile: Box::new(bent),
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        matrix: identity,
        forward: true,
    };
    let mut k = kernel();
    let found = solidcore_convert::brep::recognised(
        &mut k,
        &exact,
        [[0.0, 1.0], [0.0, std::f64::consts::PI]],
    )
    .unwrap();
    assert_eq!(found, Some("cylinder"));
    let found = solidcore_convert::brep::recognised(
        &mut k,
        &sliver,
        [[0.0, 1.0], [0.0, std::f64::consts::PI]],
    )
    .unwrap();
    assert!(found.is_none(), "{found:?}");
}

/// The square `[0, s]^2` at z = 0 as a sheet: one plane face in an open shell of the infinite
/// region, its loop counter-clockwise seen from +z.
fn square(s: f64) -> Record {
    let c = [[0., 0., 0.], [s, 0., 0.], [s, s, 0.], [0., s, 0.]];
    let uv = |p: [f64; 3]| [p[0], p[1]];
    let edges: Vec<Edge> = (0..4)
        .map(|i| Edge {
            nurbs: None,
            curve: Curve::Line {
                start: c[i],
                end: c[(i + 1) % 4],
            },
            interval: [0.0, 1.0],
            vertices: [i as u32, ((i + 1) % 4) as u32],
            tolerance: 1e-6,
            uses: vec![EdgeUseRef {
                face: 0,
                r#loop: 0,
                position: i as u32,
                upper: false,
            }],
        })
        .collect();
    let loop_edges = (0..4)
        .map(|i| OrientedEdge {
            edge: i as u32,
            forward: true,
            pcurve: Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![uv(c[i]), uv(c[(i + 1) % 4])],
            }
            .into(),
        })
        .collect();
    Record {
        version: VERSION,
        tolerance: 1e-6,
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: vec![],
        }],
        faces: vec![Face {
            nurbs: None,
            surface: Surface::Plane {
                origin: [0.0; 3],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            domain: [[0.0, s], [0.0, s]],
            loops: vec![Loop::Edges { edges: loop_edges }],
        }],
        edges,
        vertices: c
            .iter()
            .map(|&point| Vertex {
                point,
                tolerance: 1e-6,
            })
            .collect(),
    }
}

/// A sheet's open shell holds both sides of its face, in the infinite region.
#[test]
fn a_square_record_builds_a_sheet_holding_both_sides() {
    let mut k = kernel();
    let r = square(3.0);
    r.validate().unwrap();
    let (mut b, order) = to_kernel(&mut k, &r, true).unwrap();
    order_is_total(&order, &r, &b);
    assert_eq!(
        [
            b.face_list().len(),
            b.edge_list().len(),
            b.vertex_list().len()
        ],
        [1, 4, 4]
    );
    assert!(!is_manifold_solid(&b).unwrap());
    let infinite = b.infinite_region().unwrap();
    let shells = b.region(infinite).unwrap().shells.clone();
    assert_eq!(shells.len(), 1);
    assert_eq!(b.shell(shells[0]).unwrap().get_faceuses().unwrap().len(), 2);
    valid(&mut k, &mut b);
}

/// Adds to `r`'s infinite region a wire shell, two line edges meeting at a corner, and a vertex
/// shell, after `r`'s own edges and vertices (as the canonical order puts them).
fn add_wire_and_point(r: &mut Record) {
    let (e0, v0) = (r.edges.len() as u32, r.vertices.len() as u32);
    let p = [[5., 0., 0.], [6., 0., 0.], [6., 2., 0.], [7., 7., 7.]];
    for i in 0..2 {
        r.edges.push(Edge {
            nurbs: None,
            curve: Curve::Line {
                start: p[i],
                end: p[i + 1],
            },
            interval: [0.0, 1.0],
            vertices: [v0 + i as u32, v0 + i as u32 + 1],
            tolerance: 1e-6,
            uses: vec![],
        });
    }
    r.vertices.extend(p.iter().map(|&point| Vertex {
        point,
        tolerance: 1e-6,
    }));
    let s = r.shells.len() as u32;
    r.shells.push(Shell::Wire {
        edges: vec![e0, e0 + 1],
    });
    r.shells.push(Shell::Vertex { vertex: v0 + 3 });
    r.regions[0].shells.extend([s, s + 1]);
}

/// Wire and vertex shells (curves and points as bodies, #30918) go round alone and beside a
/// solid, healed or not: the kernel builds a wire shell and a vertex shell, and the record comes
/// back the same.
#[test]
fn wire_and_vertex_shells_go_round() {
    let mut k = kernel();
    let alone = Record {
        version: VERSION,
        tolerance: 1e-6,
        regions: vec![Region {
            shells: vec![],
            void: false,
        }],
        shells: vec![],
        faces: vec![],
        edges: vec![],
        vertices: vec![],
    };
    for (name, mut r, faces, trusted) in [
        ("alone", alone.clone(), 0, true),
        ("alone, healed", alone, 0, false),
        ("beside a cube", cube(1.0), 6, true),
        ("beside a cube, healed", cube(1.0), 6, false),
    ] {
        let counts = [faces, r.edges.len() + 2, r.vertices.len() + 4];
        add_wire_and_point(&mut r);
        r.validate().unwrap();
        let (mut b, order) =
            to_kernel(&mut k, &r, trusted).unwrap_or_else(|e| panic!("{name}: {e}"));
        order_is_total(&order, &r, &b);
        assert_eq!(
            [
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len()
            ],
            counts,
            "{name}"
        );
        let infinite = b.infinite_region().unwrap();
        let shells = b.region(infinite).unwrap().shells.clone();
        let wire = shells
            .iter()
            .filter(|&&s| b.shell(s).unwrap().is_wire_shell());
        let point = shells
            .iter()
            .filter(|&&s| b.shell(s).unwrap().is_vertex_shell());
        assert_eq!((wire.count(), point.count()), (1, 1), "{name}");
        valid(&mut k, &mut b);
        let (back, _) = to_record(&mut k, &mut b).unwrap_or_else(|e| panic!("{name}: {e}"));
        if !trusted {
            // the healer resets every tolerance from the model size: twice the zone 1e-5 of
            // sizes 0.5 to 500 (`size_estimate_to_zone_tol_3d`)
            r.tolerance = 2e-5;
            r.edges.iter_mut().for_each(|e| e.tolerance = 2e-5);
            r.vertices.iter_mut().for_each(|v| v.tolerance = 2e-5);
        }
        assert_eq!(back, r, "{name}");
    }
}

/// A record not marked trusted is healed as it is built, and the healed cube is the cube.
#[test]
fn an_untrusted_record_is_healed_into_the_same_body() {
    let mut k = kernel();
    let r = cube(2.0);
    let (mut b, order) = to_kernel(&mut k, &r, false).unwrap();
    order_is_total(&order, &r, &b);
    assert!(is_manifold_solid(&b).unwrap());
    assert!((volume(&k, &mut b) - 8.0).abs() < 1e-9);
    valid(&mut k, &mut b);
}

/// A body built from a record has its cached topology current (each face's shell, each loop's
/// edges), so the integrity check passes with no refresh by the caller, from either entry point
/// and whether or not the record is healed (solidcore#3257: every STEP import failed it).
#[test]
fn a_built_body_passes_the_integrity_check_as_it_comes() {
    for trusted in [true, false] {
        let mut k = kernel();
        let b = to_kernel_body(&mut k, &cube(10.0), trusted).unwrap();
        integrity::check(&b).unwrap_or_else(|e| panic!("to_kernel_body, trusted {trusted}: {e:?}"));
        let (b, _) = to_kernel(&mut k, &cube(10.0), trusted).unwrap();
        integrity::check(&b).unwrap_or_else(|e| panic!("to_kernel, trusted {trusted}: {e:?}"));
    }
}

/// A closed polyhedron record whose faces lie on axis planes: each a cycle of `corners`
/// counter-clockwise from outside, its plane's axes along its first side and towards its last
/// corner; straight edges and pcurves; every edge and vertex at `tol`, the body at `body_tol`.
fn polyhedron(corners: &[[f64; 3]], cycles: &[&[usize]], tol: f64, body_tol: f64) -> Record {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    // an axis vector's length is its largest component (no square root in this crate)
    let unit = |a: [f64; 3]| {
        let l = a[0].abs().max(a[1].abs()).max(a[2].abs());
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<EdgeUseRef>> = Vec::new();
    let mut faces = Vec::new();
    for (fi, cycle) in cycles.iter().enumerate() {
        let o = corners[cycle[0]];
        let u = unit(sub(corners[cycle[1]], o));
        let v = cross(unit(cross(u, sub(corners[cycle[cycle.len() - 1]], o))), u);
        let uv = |p: [f64; 3]| [dot(sub(p, o), u), dot(sub(p, o), v)];
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut edges = Vec::new();
        for (k, &a) in cycle.iter().enumerate() {
            let b = cycle[(k + 1) % cycle.len()];
            let (e, forward) = match ends.iter().position(|&(s, t)| (s, t) == (b, a)) {
                Some(e) => (e, false),
                None => {
                    ends.push((a, b));
                    uses.push(Vec::new());
                    (ends.len() - 1, true)
                }
            };
            uses[e].push(EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: k as u32,
                upper: !forward,
            });
            let (s, t) = ends[e];
            for p in [uv(corners[s]), uv(corners[t])] {
                for i in 0..2 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
            edges.push(OrientedEdge {
                edge: e as u32,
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
                u_axis: u,
                v_axis: v,
            },
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    let mut vertex_of: Vec<Option<u32>> = vec![None; corners.len()];
    let mut vertices = Vec::new();
    let mut number = |i: usize, vertices: &mut Vec<Vertex>| {
        *vertex_of[i].get_or_insert_with(|| {
            vertices.push(Vertex {
                point: corners[i],
                tolerance: tol,
            });
            vertices.len() as u32 - 1
        })
    };
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(s, t), uses)| Edge {
            nurbs: None,
            curve: Curve::Line {
                start: corners[s],
                end: corners[t],
            },
            interval: [0.0, 1.0],
            vertices: [number(s, &mut vertices), number(t, &mut vertices)],
            tolerance: tol,
            uses,
        })
        .collect();
    Record {
        version: VERSION,
        tolerance: body_tol,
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

/// The healer leaves a vertex a tolerance that covers its gaps (#17739). The body is a 10 mm box
/// whose top steps up 3e-4 along y = 5, every edge and vertex at 1e-3 and the body at 1e-5, with
/// the corner (10, 0, 0) moved 2e-4 up off its three edges and the bottom. The healer resets the
/// tolerances from the model size and the gaps; it shrank the corner's under twice its gap, and
/// the check (a vertex's gaps within half its tolerance) then failed the gap it had covered. With
/// the corner stated at 3e-4, under what its gap needs, the healer raises it to that need.
#[test]
fn the_healer_keeps_a_vertex_tolerance_that_covers_its_gaps() {
    let (gap, h) = (2e-4, 10.0 + 3e-4);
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
    // the corner's stated tolerance, and whether it covers its gap before the heal
    for (corner_tol, covered) in [(1e-3, true), (3e-4, false)] {
        let mut r = polyhedron(&corners, &cycles, 1e-3, 1e-5);
        let corner = r
            .vertices
            .iter()
            .position(|v| v.point == [10.0, 0.0, 0.0])
            .unwrap();
        r.vertices[corner].point = [10.0, 0.0, gap];
        r.vertices[corner].tolerance = corner_tol;
        let mut k = kernel();
        let (b, order) = to_kernel(&mut k, &r, true).unwrap();
        let stated = solidcore::topology::vertex::tolerance(&b, order.vertices[corner]).unwrap();
        assert_eq!(stated >= 2.0 * gap, covered, "{stated}");
        let (mut b, order) = to_kernel(&mut k, &r, false).unwrap();
        order_is_total(&order, &r, &b);
        assert_eq!(
            [
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len()
            ],
            [8, 18, 12]
        );
        // the floor, the gap gain times twice the gap, whatever the stated tolerance
        let healed = solidcore::topology::vertex::tolerance(&b, order.vertices[corner]).unwrap();
        let floor = 2.0 * solidcore::geom::tol::gap_gain(&k) * gap;
        assert!(
            (healed - floor).abs() <= 4.0 * f64::EPSILON * floor,
            "stated {stated}: {healed} against {floor}"
        );
        valid(&mut k, &mut b);
    }
}

/// The healer covers a vertex's gaps past Test #82's ratio limit only where the check accepts
/// the cover. The body is a 10 mm square plate of thickness `t`, every edge and vertex at 1e-3
/// and the body at 1e-5 (Test #82's limit 1000 x 1e-5 = 1e-2), with the corner (10, 0, 0) moved
/// 5e-3 up off its three edges and the bottom. Covering twice that gap with the gap gain takes
/// the corner to 1.1 x 2 x 5e-3 = 1.1e-2, past the limit, where Test #82 keeps a vertex only if
/// its ball reaches no face or edge it does not bound. In a plate 1 thick the ball is clear and
/// the corner takes the cover. In a plate 1.2e-2 thick the top is 1.2e-2 - 5e-3 = 7e-3 from the
/// corner, inside the ball: the cover would fail Test #82 (pointers invalid), so the corner keeps
/// the formula's 1.1 x 5e-3 - 1e-5 = 5.49e-3, under the limit and clear of the top, and the body
/// is a valid solid (its gap is left to the level 2 gap tests, as before the cover).
#[test]
fn the_healer_covers_a_vertex_gap_past_the_limit_only_where_its_ball_is_clear() {
    let gap = 5e-3;
    for (t, clear) in [(1.0, true), (1.2e-2, false)] {
        let corners = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, t],
            [10.0, 0.0, t],
            [10.0, 10.0, t],
            [0.0, 10.0, t],
        ];
        let cycles: [&[usize]; 6] = [
            &[0, 3, 2, 1], // bottom
            &[4, 5, 6, 7], // top
            &[0, 1, 5, 4], // front
            &[2, 3, 7, 6], // back
            &[1, 2, 6, 5], // right
            &[0, 4, 7, 3], // left
        ];
        let mut r = polyhedron(&corners, &cycles, 1e-3, 1e-5);
        let corner = r
            .vertices
            .iter()
            .position(|v| v.point == [10.0, 0.0, 0.0])
            .unwrap();
        r.vertices[corner].point = [10.0, 0.0, gap];
        let mut k = kernel();
        let (mut b, order) = to_kernel(&mut k, &r, false).unwrap();
        order_is_total(&order, &r, &b);
        // as `check_solid`: no pointer report fails, `AssertValid` passes, the body faces out
        let c = check_brep(&mut k, &mut b, CheckLevel::Level0).unwrap();
        let refused: Vec<_> = c
            .pointer_reports
            .reports()
            .iter()
            .filter(|r| !r.ok)
            .map(|r| r.format_log_message())
            .collect();
        assert!(refused.is_empty(), "thickness {t}: {refused:?}");
        assert!(
            solidcore::topology::brep::outward_solid_failure(&mut k, &mut b)
                .unwrap()
                .is_none(),
            "thickness {t}"
        );
        let healed = solidcore::topology::vertex::tolerance(&b, order.vertices[corner]).unwrap();
        let cover = 2.0 * solidcore::geom::tol::gap_gain(&k) * gap;
        let limit = 1000.0 * b.tolerance();
        assert!(
            cover > limit && cover < 2.0 * limit,
            "{cover} against {limit}"
        );
        if clear {
            assert!(
                (healed - cover).abs() <= 4.0 * f64::EPSILON * cover,
                "thickness {t}: {healed} against {cover}"
            );
        } else {
            // the formula's `gain * gap - def` term (def the body's 1e-5): 1.1 x 5e-3 - 1e-5
            let formula = solidcore::geom::tol::gap_gain(&k) * gap - b.tolerance();
            assert!(
                (healed - formula).abs() <= 4.0 * f64::EPSILON * formula,
                "thickness {t}: {healed} against {formula}"
            );
            assert!(
                healed < limit && healed < t - gap,
                "thickness {t}: {healed}"
            );
        }
    }
}

/// A body goes to the record, validates, comes back to the kernel as the same body (counts,
/// volume, valid) and gives the same record again. Returns the record and the body back.
fn round_trip(k: &mut Kernel, name: &str, b: &mut Brep) -> (Record, Brep) {
    let v0 = volume(k, b);
    let (r, order) = to_record(k, b).unwrap_or_else(|e| panic!("{name}: {e}"));
    r.validate_built().unwrap_or_else(|e| panic!("{name}: {e}"));
    order_is_total(&order, &r, b);
    let (mut back, back_order) = to_kernel(k, &r, true).unwrap_or_else(|e| panic!("{name}: {e}"));
    order_is_total(&back_order, &r, &back);
    let v1 = volume(k, &mut back);
    assert!((v1 - v0).abs() <= 1e-9 * v0.abs(), "{name}: {v0} -> {v1}");
    valid(k, &mut back);
    let (again, _) = to_record(k, &mut back).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(again, r, "{name}: the record changed on a round trip");
    (r, back)
}

fn boxed(k: &mut Kernel, o: [f64; 3], s: f64) -> Brep {
    primitives::create_box(k, Vec3::new(o[0], o[1], o[2]), s, s, s).unwrap()
}

/// A box with a cubic void: the void is a bounded region of its own, its shell listed by the
/// material round it as an inner shell, and the enclosing shell goes first again however the
/// kernel's list is turned.
#[test]
fn a_void_goes_round_as_its_own_region_and_shell() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::topology::brep::enclosing::put_enclosing_shells_first;
    let mut k = kernel();
    let outer = boxed(&mut k, [0.0; 3], 10.0);
    let inner = boxed(&mut k, [3.0; 3], 4.0);
    let mut b = boolean_difference(&mut k, outer, inner).unwrap();
    assert!((volume(&k, &mut b) - 936.0).abs() < 1e-9);
    let (r, mut back) = round_trip(&mut k, "void", &mut b);
    assert_eq!(r.regions.len(), 3);
    assert_eq!(r.shells.len(), 2);
    let material: Vec<_> = r.regions.iter().filter(|g| g.shells.len() == 2).collect();
    assert_eq!(material.len(), 1, "{:?}", r.regions);
    assert!(!material[0].void);
    let void = r.regions.iter().find(|g| g.void).expect("a void region");
    assert_eq!(void.shells, vec![material[0].shells[1]]);
    // The kernel's list turned round: the enclosing shell is put first again.
    let region = b_region_with_two_shells(&back);
    let before = back.region(region).unwrap().shells.clone();
    back.region_mut(region).unwrap().shells = before.iter().rev().copied().collect();
    put_enclosing_shells_first(&mut k, &mut back).unwrap();
    assert_eq!(back.region(region).unwrap().shells, before);
}

#[test]
fn to_kernel_enclosing_first_matches_to_kernel_on_a_void_record() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::topology::brep::enclosing::containment_tests;
    let mut k = kernel();
    let outer = boxed(&mut k, [0.0; 3], 10.0);
    let inner = boxed(&mut k, [3.0; 3], 4.0);
    let mut b = boolean_difference(&mut k, outer, inner).unwrap();
    let (record, _) = to_record(&mut k, &mut b).unwrap();

    let before_ref = containment_tests();
    let (ref_body, _) = to_kernel(&mut k, &record, true).unwrap();
    assert!(
        containment_tests() > before_ref,
        "ordinary to_kernel should run containment tests on a voided solid"
    );

    let before_skip = containment_tests();
    let (mut back, order) =
        solidcore_convert::brep::to_kernel_enclosing_first(&mut k, &record, true).unwrap();
    assert_eq!(
        containment_tests() - before_skip,
        0,
        "to_kernel_enclosing_first must skip containment tests"
    );
    order_is_total(&order, &record, &back);
    valid(&mut k, &mut back);

    let ref_region = b_region_with_two_shells(&ref_body);
    let back_region = b_region_with_two_shells(&back);
    assert_eq!(
        back.region(back_region).unwrap().shells.len(),
        ref_body.region(ref_region).unwrap().shells.len()
    );
    let (again, _) = to_record(&mut k, &mut back).unwrap();
    assert_eq!(again.regions, record.regions);
    assert_eq!(again.shells.len(), record.shells.len());
    assert!((volume(&k, &mut back) - 936.0).abs() < 1e-9);
}

/// The cup and lid on the default kernel: a 100-cube hollowed to an open cup (walls and floor
/// 10) joined with a lid over its top 10 seals an 80-cube cavity, 1000000 − 512000. The union
/// leaves the cavity's shell first in the solid region's list; the record still lists the
/// solid's outer shell first (the one facing the infinite region), so it validates and goes
/// round. The record is the same whichever way round the kernel lists the solid's shells.
#[test]
fn a_void_the_kernel_lists_first_goes_round_with_the_outer_shell_first() {
    use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
    for lid_first in [false, true] {
        let mut k = Kernel::new(&KernelOptions::default());
        let cube = boxed(&mut k, [3.0, 4.0, 5.0], 100.0);
        let pocket =
            primitives::create_box(&mut k, Vec3::new(13.0, 14.0, 15.0), 80.0, 80.0, 100.0).unwrap();
        let lid =
            primitives::create_box(&mut k, Vec3::new(3.0, 4.0, 95.0), 100.0, 100.0, 10.0).unwrap();
        let cup = boolean_difference(&mut k, cube, pocket).unwrap();
        let (a, c) = if lid_first { (lid, cup) } else { (cup, lid) };
        let mut b = boolean_union(&mut k, a, c).unwrap();
        let name = format!("cup and lid (lid first: {lid_first})");
        assert!(
            (volume(&k, &mut b) - 488_000.0).abs() <= 1e-9 * 488_000.0,
            "{name}"
        );
        let region = b_region_with_two_shells(&b);
        let listed = b.region(region).unwrap().shells.clone();
        let (r, _) = round_trip(&mut k, &name, &mut b);
        assert_eq!(r.regions.len(), 3, "{name}");
        let material: Vec<_> = r.regions.iter().filter(|g| g.shells.len() == 2).collect();
        assert_eq!(material.len(), 1, "{name}: {:?}", r.regions);
        let void = r.regions.iter().find(|g| g.void).expect("a void region");
        assert_eq!(void.shells, vec![material[0].shells[1]], "{name}");
        // the kernel's list turned round: the same record
        b.region_mut(region).unwrap().shells = listed.iter().rev().copied().collect();
        let (turned, _) = to_record(&mut k, &mut b).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            turned, r,
            "{name}: the record follows the kernel's list order"
        );
    }
}

fn b_region_with_two_shells(b: &Brep) -> solidcore::topology::RegionId {
    solidcore::topology::brep::p1::regions(b, None)
        .unwrap()
        .into_iter()
        .find(|&g| Some(g) != b.infinite_region() && b.region(g).unwrap().shells.len() == 2)
        .unwrap()
}

/// Two boxes apart are two bounded regions and two shells; two boxes touching along an edge
/// are split there, each solid with its own copy of the shared edge and vertices, every copy
/// naming the one kernel edge.
#[test]
fn lumps_and_solids_touching_along_an_edge_go_round() {
    use solidcore::boolean::api_brep::boolean_union;
    let mut k = kernel();
    let a = boxed(&mut k, [0.0; 3], 1.0);
    let c = boxed(&mut k, [3.0, 0.0, 0.0], 1.0);
    let mut apart = boolean_union(&mut k, a, c).unwrap();
    let (r, _) = round_trip(&mut k, "apart", &mut apart);
    assert_eq!((r.regions.len(), r.shells.len(), r.faces.len()), (3, 2, 12));

    let a = boxed(&mut k, [0.0; 3], 1.0);
    let c = boxed(&mut k, [1.0, 1.0, 0.0], 1.0);
    let mut touching = boolean_union(&mut k, a, c).unwrap();
    let kernel_edges = touching.edge_list().len();
    let (r, order) = to_record(&mut k, &mut touching).unwrap();
    r.validate_built().unwrap();
    assert_eq!(r.shells.len(), 2);
    assert_eq!(
        r.edges.len(),
        kernel_edges + 1,
        "the shared edge is copied once"
    );
    let mut named = order.edges.clone();
    named.sort_unstable_by_key(|e| e.index());
    named.dedup();
    assert_eq!(named.len(), kernel_edges, "every kernel edge is named");
    round_trip(&mut k, "touching", &mut touching);
}

/// Two closed cavities in a block that share an edge, part of one, or only a corner: the
/// material keeps one boundary round both where they share an edge, and the record gives each
/// cavity its own shell and void, with its own copy of what they share. The block is
/// 30 x 25 x 20 and each cavity 5 x 10 x 6: 15000 - 2 * 300 = 14400.
#[test]
fn cavities_touching_go_round() {
    use solidcore::boolean::api_brep::boolean_difference;
    let cut = |k: &mut Kernel, b: Brep, o: [f64; 3]| {
        let tool = primitives::create_box(k, Vec3::new(o[0], o[1], o[2]), 5.0, 10.0, 6.0).unwrap();
        boolean_difference(k, b, tool).unwrap()
    };
    // the whole edge, its far half shifted along it, and a corner alone
    for (name, first_y, second_y) in [
        ("edge", 5.0, 5.0),
        ("part", 5.0, 11.0),
        ("corner", 2.0, 12.0),
    ] {
        let mut k = kernel();
        let block =
            primitives::create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 30.0, 25.0, 20.0).unwrap();
        let one = cut(&mut k, block, [5.0, first_y, 2.0]);
        let mut two = cut(&mut k, one, [10.0, second_y, 8.0]);
        assert!((volume(&k, &mut two) - 14_400.0).abs() < 1e-8, "{name}");
        let (r, _) = round_trip(&mut k, name, &mut two);
        assert_eq!(
            (r.regions.len(), r.shells.len(), r.faces.len()),
            (4, 3, 18),
            "{name}"
        );
        assert_eq!(r.regions.iter().filter(|g| g.void).count(), 2, "{name}");
    }
}

/// An analytic body's record: its curved faces are labels on their NURBS forms, its circles
/// labels on theirs, its lines as the kernel holds them (its point and unit vector, over the
/// height); each pcurve on its edge's interval.
#[test]
fn analytic_records_carry_labels_on_their_forms() {
    let mut k = kernel();
    let mut b = primitives::create_cylinder(&mut k, Vec3::new(0.0, 0.0, 0.0), 2.0, 5.0).unwrap();
    let (r, _) = round_trip(&mut k, "cylinder", &mut b);
    for f in &r.faces {
        match f.surface {
            Surface::Cylinder { radius, .. } => {
                assert_eq!(radius, 2.0);
                assert!(f.nurbs.is_some());
            }
            Surface::Plane { .. } => assert!(f.nurbs.is_none()),
            ref other => panic!("a {other:?} face"),
        }
    }
    for e in &r.edges {
        match &e.curve {
            Curve::Line { start, end } => {
                // as the kernel holds the seam: its point and unit vector, over its height
                assert_eq!(e.interval, [0.0, 5.0]);
                assert_eq!((start[2], end[2]), (0.0, 1.0));
                assert!(e.nurbs.is_none());
            }
            Curve::Circle { radius, .. } => {
                assert_eq!(*radius, 2.0);
                assert!(e.nurbs.is_some());
            }
            other => panic!("a {other:?} edge"),
        }
    }
}

/// A circle or ellipse edge whose label is off its NURBS form is read as that form, and the body
/// is still read (#23062): the rims of the cylinder above, labelled as circles and as ellipses
/// of equal radii, read back as those labels; with each label made 1e-9 larger than its form,
/// each rim reads as its form with no label, and the record is otherwise the same.
#[test]
fn a_conic_edge_off_its_form_reads_as_its_nurbs() {
    let mut k = kernel();
    let mut b = primitives::create_cylinder(&mut k, Vec3::new(0.0, 0.0, 0.0), 2.0, 5.0).unwrap();
    // the cylinder of radius 2 and height 5
    let solid = 20.0 * core::f64::consts::PI;
    let v = volume(&k, &mut b);
    assert!((v - solid).abs() <= 1e-9 * solid, "{v}");
    let (circles, _) = to_record(&mut k, &mut b).unwrap();
    let rims: Vec<usize> = (0..circles.edges.len())
        .filter(|&i| {
            matches!(circles.edges[i].curve, Curve::Circle { .. })
                && circles.edges[i].nurbs.is_some()
        })
        .collect();
    assert_eq!(rims.len(), 2);
    let mut ellipses = circles.clone();
    for &i in &rims {
        if let Curve::Circle { frame, radius } = &circles.edges[i].curve {
            ellipses.edges[i].curve = Curve::Ellipse {
                frame: frame.clone(),
                radii: [*radius; 2],
            };
        }
    }
    // the rims as their forms, under no label
    let mut forms = circles.clone();
    for &i in &rims {
        let e = &mut forms.edges[i];
        e.curve = e.nurbs.take().unwrap().into_inner();
    }
    let read = |k: &mut Kernel, name: &str, r: &Record| {
        r.validate_built().unwrap_or_else(|e| panic!("{name}: {e}"));
        let (mut back, order) = to_kernel(k, r, true).unwrap_or_else(|e| panic!("{name}: {e}"));
        order_is_total(&order, r, &back);
        valid(k, &mut back);
        let v = volume(k, &mut back);
        assert!((v - solid).abs() <= 1e-9 * solid, "{name}: {solid} -> {v}");
        to_record(k, &mut back)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .0
    };
    for (name, r) in [("circles", &circles), ("ellipses", &ellipses)] {
        assert_eq!(read(&mut k, name, r), *r, "{name}: on their forms");
        let mut off = r.clone();
        for &i in &rims {
            match &mut off.edges[i].curve {
                Curve::Circle { radius, .. } => *radius += 1e-9,
                Curve::Ellipse { radii, .. } => {
                    for x in radii {
                        *x += 1e-9;
                    }
                }
                _ => unreachable!(),
            }
        }
        assert_eq!(read(&mut k, name, &off), forms, "{name}: off their forms");
    }
}

/// Uses that go to the kernel bare (without their record pcurves) come back with the kernel's
/// own trims: on the square sheet, the very lines its record had.
#[test]
fn bare_uses_come_back_with_the_kernels_trims() {
    use solidcore_convert::brep::to_kernel_with_bare_uses;
    let mut k = kernel();
    let r = square(3.0);
    let mut placeholder = r.clone();
    let Loop::Edges { edges } = &mut placeholder.faces[0].loops[0] else {
        unreachable!()
    };
    for u in edges.iter_mut() {
        u.pcurve = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0; 2]; 2],
        }
        .into();
    }
    let bare: Vec<(u32, u32, u32)> = (0..4).map(|p| (0, 0, p)).collect();
    let (mut b, _) = to_kernel_with_bare_uses(&mut k, &placeholder, true, &bare).unwrap();
    let (back, _) = to_record(&mut k, &mut b).unwrap();
    assert_eq!(back.faces[0].loops, r.faces[0].loops);
    let mut unsorted = bare.clone();
    unsorted.reverse();
    assert!(matches!(
        to_kernel_with_bare_uses(&mut k, &placeholder, true, &unsorted),
        Err(Unsupported::Invalid(_))
    ));
}

/// Every face the conversion builds owns its surface (`SmFace::SetSurface`: its `GetFace()` is
/// the face, under the body's owner identity), the surface reads the face's tolerance through
/// it, and every use on a face whose record pcurves are its parameters keeps its record trim
/// (solidcore#2550: an unowned surface fails any blend whose rail merges onto it with 1006,
/// and dropped trims are re-dropped outside the blend's net scope).
#[test]
fn every_face_owns_its_surface_and_keeps_its_trims() {
    use solidcore::topology::edgeuse::p1::{faceuse, mate, uv_trim_curve_pointer};
    let mut k = kernel();
    let mut made = primitives::create_cylinder(&mut k, Vec3::new(1.0, 2.0, 3.0), 4.0, 5.0).unwrap();
    let (r, _) = to_record(&mut k, &mut made).unwrap();
    let (b, _) = to_kernel(&mut k, &r, true).unwrap();
    for &f in b.face_list() {
        let face = b.face(f).unwrap();
        let s = face.surface.as_ref().unwrap();
        assert_eq!(
            s.owner(),
            Some(b.owner_identity(solidcore::EntityRef::Face(f))),
            "face {f:?} owns its surface"
        );
        assert_eq!(
            s.owner_zone_tol_3d(),
            Some(face.tolerance),
            "face {f:?}'s tolerance"
        );
    }
    // the kernel keeps a mated pair's trim on one of the two
    for eu in solidcore::topology::brep::p2::edgeuses(&b, None).unwrap() {
        if faceuse(&b, eu).unwrap().is_some() {
            let held = |u| uv_trim_curve_pointer(&b, u).unwrap().is_some();
            assert!(
                held(eu) || mate(&b, eu).unwrap().is_some_and(held),
                "a use without its record trim"
            );
        }
    }
}

/// The unit cube with a square fin sheet on its bottom edge at x = 1 (from (1, 1, 0) to
/// (1, 0, 0)), in the plane z = 0 out to x = 2: a non-manifold body, the edge used by the
/// bottom, the fin and the right face in that radial order about its direction (-y).
fn cube_with_fin() -> Record {
    let mut r = cube(1.0);
    let vertex =
        |r: &Record, p: [f64; 3]| r.vertices.iter().position(|v| v.point == p).unwrap() as u32;
    let (c1, c2) = (vertex(&r, [1., 0., 0.]), vertex(&r, [1., 1., 0.]));
    let shared = r.edges.iter().position(|e| e.vertices == [c2, c1]).unwrap();
    let (v8, v9) = (r.vertices.len() as u32, r.vertices.len() as u32 + 1);
    for point in [[2., 0., 0.], [2., 1., 0.]] {
        r.vertices.push(Vertex {
            point,
            tolerance: 1e-6,
        });
    }
    let fin = r.faces.len() as u32;
    let corners = [[1., 0., 0.], [2., 0., 0.], [2., 1., 0.], [1., 1., 0.]];
    let ids = [c1, v8, v9, c2];
    let uv = |p: [f64; 3]| [p[0] - 1.0, p[1]];
    let mut loop_edges = Vec::new();
    for i in 0..4 {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        let edge = if i == 3 {
            r.edges[shared].uses.insert(
                1,
                EdgeUseRef {
                    face: fin,
                    r#loop: 0,
                    position: 3,
                    upper: false,
                },
            );
            shared as u32
        } else {
            r.edges.push(Edge {
                nurbs: None,
                curve: Curve::Line { start: a, end: b },
                interval: [0.0, 1.0],
                vertices: [ids[i], ids[(i + 1) % 4]],
                tolerance: 1e-6,
                uses: vec![EdgeUseRef {
                    face: fin,
                    r#loop: 0,
                    position: i as u32,
                    upper: false,
                }],
            });
            r.edges.len() as u32 - 1
        };
        loop_edges.push(OrientedEdge {
            edge,
            forward: true,
            pcurve: Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![uv(a), uv(b)],
            }
            .into(),
        });
    }
    r.faces.push(Face {
        nurbs: None,
        surface: Surface::Plane {
            origin: [1.0, 0.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[0.0, 1.0], [0.0, 1.0]],
        loops: vec![Loop::Edges { edges: loop_edges }],
    });
    r.shells.push(Shell::Faces {
        faces: vec![OrientedFace {
            face: fin,
            forward: true,
        }],
        wires: vec![],
    });
    r.regions[0].shells.push(1);
    r
}

/// B3: a sheet attached to a solid along an edge is refused going out (`NotYet`), not
/// written as a sheet beside the solid on its own copy of the edge, which would detach it.
#[test]
fn a_sheet_on_a_solids_edge_is_refused_not_detached() {
    let mut k = kernel();
    let r = cube_with_fin();
    r.validate_built().unwrap();
    let (mut b, order) = to_kernel(&mut k, &r, true).unwrap();
    order_is_total(&order, &r, &b);
    assert_eq!(b.face_list().len(), 7);
    match to_record(&mut k, &mut b) {
        Err(Unsupported::NotYet(w)) => assert!(w.contains("sheet"), "{w}"),
        other => panic!("not refused: {:?}", other.map(|(r, _)| r.edges.len())),
    }
}

/// `r`'s edge `e` split at `at` (a point on it) into two edges, the second from `at` to the
/// old end, every use of `e` followed (or, reversed, preceded) by one of the new edge in its
/// loop; every use's position renumbered from the loops.
fn split_edge(r: &mut Record, e: usize, at: [f64; 3]) {
    let m = r.vertices.len() as u32;
    r.vertices.push(Vertex {
        point: at,
        tolerance: 1e-6,
    });
    let Curve::Line { start, end } = r.edges[e].curve.clone() else {
        panic!("a line")
    };
    let second = r.edges.len() as u32;
    let mut tail = r.edges[e].clone();
    tail.curve = Curve::Line { start: at, end };
    tail.vertices = [m, r.edges[e].vertices[1]];
    r.edges[e].curve = Curve::Line { start, end: at };
    r.edges[e].vertices[1] = m;
    r.edges.push(tail);
    for face in &mut r.faces {
        for l in &mut face.loops {
            let Loop::Edges { edges } = l else { continue };
            let Some(i) = edges.iter().position(|u| u.edge == e as u32) else {
                continue;
            };
            let u = edges[i].clone();
            let Curve2::Spline { points, .. } = &*u.pcurve else {
                panic!("a line pcurve")
            };
            let (p0, p1) = (points[0], points[1]);
            // the pcurve's point at `at`, by the fraction along the edge (along its longest
            // coordinate: a cube's edge runs along one axis)
            let axis = (0..3)
                .max_by(|&a, &b| {
                    (end[a] - start[a])
                        .abs()
                        .total_cmp(&(end[b] - start[b]).abs())
                })
                .unwrap();
            let f = (at[axis] - start[axis]) / (end[axis] - start[axis]);
            let f = if u.forward { f } else { 1.0 - f };
            let pm = [p0[0] + f * (p1[0] - p0[0]), p0[1] + f * (p1[1] - p0[1])];
            let line = |a: [f64; 2], b: [f64; 2]| Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![a, b],
            };
            let (first, last) = (line(p0, pm), line(pm, p1));
            if u.forward {
                edges[i].pcurve = first.into();
                edges.insert(
                    i + 1,
                    OrientedEdge {
                        edge: second,
                        forward: true,
                        pcurve: last.into(),
                    },
                );
            } else {
                edges[i].pcurve = last.into();
                edges.insert(
                    i,
                    OrientedEdge {
                        edge: second,
                        forward: false,
                        pcurve: first.into(),
                    },
                );
            }
        }
    }
    // canonical order: edges by first appearance through the faces' loops, vertices through
    // the edges
    let mut edge_new: Vec<Option<u32>> = vec![None; r.edges.len()];
    let mut next = 0u32;
    for face in &r.faces {
        for l in &face.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                if edge_new[u.edge as usize].is_none() {
                    edge_new[u.edge as usize] = Some(next);
                    next += 1;
                }
            }
        }
    }
    let mut old_edges: Vec<Option<Edge>> = r.edges.drain(..).map(Some).collect();
    let mut by_new: Vec<(u32, usize)> = edge_new
        .iter()
        .enumerate()
        .map(|(o, n)| (n.unwrap(), o))
        .collect();
    by_new.sort_unstable();
    r.edges = by_new
        .iter()
        .map(|&(_, o)| old_edges[o].take().unwrap())
        .collect();
    for face in &mut r.faces {
        for l in &mut face.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                u.edge = edge_new[u.edge as usize].unwrap();
            }
        }
    }
    let mut vertex_new: Vec<Option<u32>> = vec![None; r.vertices.len()];
    let mut next = 0u32;
    for edge in &r.edges {
        for v in edge.vertices {
            if vertex_new[v as usize].is_none() {
                vertex_new[v as usize] = Some(next);
                next += 1;
            }
        }
    }
    let mut old_vertices: Vec<Option<Vertex>> = r.vertices.drain(..).map(Some).collect();
    let mut by_new: Vec<(u32, usize)> = vertex_new
        .iter()
        .enumerate()
        .map(|(o, n)| (n.unwrap(), o))
        .collect();
    by_new.sort_unstable();
    r.vertices = by_new
        .iter()
        .map(|&(_, o)| old_vertices[o].take().unwrap())
        .collect();
    for edge in &mut r.edges {
        for v in &mut edge.vertices {
            *v = vertex_new[*v as usize].unwrap();
        }
    }
    let mut at_of = std::collections::HashMap::new();
    for (fi, face) in r.faces.iter().enumerate() {
        for (li, l) in face.loops.iter().enumerate() {
            let Loop::Edges { edges } = l else { continue };
            for (pi, u) in edges.iter().enumerate() {
                at_of.insert((u.edge, fi as u32), (li as u32, pi as u32));
            }
        }
    }
    for (ei, edge) in r.edges.iter_mut().enumerate() {
        for u in &mut edge.uses {
            let (l, p) = at_of[&(ei as u32, u.face)];
            u.r#loop = l;
            u.position = p;
        }
    }
}

/// B2: the order of an untrusted record whose topology the healer changes is not known: the
/// cube with one edge split 1e-8 from its end (an edge shorter than its tolerance, which the
/// healer removes) is refused with `NotYet` where an order is asked for, and built as its
/// healed body where it is not. Trusted, the same record keeps its order (no healer).
#[test]
fn a_healed_record_whose_topology_the_healer_changed_has_no_order() {
    use solidcore_convert::brep::to_kernel_body;
    let mut k = kernel();
    let mut r = cube(2.0);
    let e = r
        .edges
        .iter()
        .position(|e| matches!(e.curve, Curve::Line { start: [0., 0., 0.], end } if end == [2., 0., 0.] || end == [0., 2., 0.] || end == [0., 0., 2.]))
        .unwrap();
    let Curve::Line { end, .. } = r.edges[e].curve.clone() else {
        unreachable!()
    };
    let at = end.map(|x| if x == 2.0 { 2.0 - 1e-8 } else { x });
    split_edge(&mut r, e, at);
    r.validate_built().unwrap();
    let (b, order) = to_kernel(&mut k, &r, true).unwrap();
    order_is_total(&order, &r, &b);
    match to_kernel(&mut k, &r, false) {
        Err(Unsupported::NotYet(w)) => assert!(w.contains("healer"), "{w}"),
        Err(e) => panic!("refused: {e}"),
        Ok((b, _)) => panic!(
            "an order after healing: {} edges for the record's {}",
            b.edge_list().len(),
            r.edges.len()
        ),
    }
    let healed = to_kernel_body(&mut k, &r, false).unwrap();
    assert_eq!(
        healed.edge_list().len(),
        12,
        "the healer removed the short edge"
    );
}

// ---- #2357: a ball patch face keeps its sphere only once its net and loop are certified on it ----

/// A 40 x 30 x 60 box at `o`, every edge rounded r 1.5: eight Ball corners.
fn rounded_box(k: &mut Kernel, o: [f64; 3]) -> Brep {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
    use solidcore::query::api_queries::get_edges;
    use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
    let mut b = primitives::create_box(k, Vec3::new(o[0], o[1], o[2]), 40.0, 30.0, 60.0).unwrap();
    let edges = get_edges(&b).unwrap();
    let xs = vec![FilletSurfaceGeneratorType::Circular; edges.len()];
    {
        let mut s = FilletSession::new(k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(k, &edges, &[1.5; 12], &xs, 1, 1.0)
            .unwrap();
        s.do_fillet(k).unwrap();
    }
    stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()).unwrap();
    b
}

/// The record's ball patch faces, by index.
fn ball_faces(r: &Record) -> Vec<usize> {
    (0..r.faces.len())
        .filter(|&i| matches!(r.faces[i].surface, Surface::BallPatch { .. }))
        .collect()
}

/// A record face's net, its homogeneous control points as bits.
fn record_net_bits(f: &Face) -> Vec<[u64; 4]> {
    let Some(Surface::RationalSpline { homogeneous, .. }) = f.nurbs.as_deref() else {
        panic!("a ball patch face on a rational net");
    };
    homogeneous
        .iter()
        .flatten()
        .map(|h| h.map(f64::to_bits))
        .collect()
}

/// A kernel net's homogeneous control points as bits, as the record stores them.
fn kernel_net_bits(net: &solidcore::nurbs::b_spline_surface::BSplineSurface) -> Vec<[u64; 4]> {
    use solidcore::nurbs::math::NOW;
    let n = net.gw_nurb().unwrap();
    n.rows()
        .flatten()
        .map(|c| [c.x, c.y, c.z, if c.w == NOW { 1.0 } else { c.w }].map(f64::to_bits))
        .collect()
}

/// What record face `i` of `r` reads as: `Some` (centre, radius, net bits) for a ball patch,
/// `None` with the net's bits checked equal to the record's for a face read as its NURBS.
fn read_ball(k: &mut Kernel, r: &Record, i: usize) -> Option<([f64; 3], f64, Vec<[u64; 4]>)> {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::face::p2 as face2;
    let (back, order) = to_kernel(k, r, true).unwrap();
    let s = face2::surface(&back, order.faces[i]).unwrap().unwrap();
    match s.kind() {
        SurfaceKind::BallPatch(bp) => {
            let c = bp.centre();
            Some(([c.x, c.y, c.z], bp.radius(), kernel_net_bits(bp.net())))
        }
        SurfaceKind::BSpline(net) => {
            assert_eq!(
                kernel_net_bits(net),
                record_net_bits(&r.faces[i]),
                "face {i}"
            );
            None
        }
        other => panic!("face {i} read as {other:?}"),
    }
}

/// Moves the homogeneous points of a NURBS record curve by `d` (times each weight); false for a
/// curve that is not one.
fn move_curve(c: &mut Curve, d: f64) -> bool {
    match c {
        Curve::RationalSpline { homogeneous, .. } => {
            for h in homogeneous.iter_mut() {
                let w = h[3];
                for x in &mut h[..3] {
                    *x += d * w;
                }
            }
            true
        }
        Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. } => {
            for x in &mut frame.origin {
                *x += d;
            }
            true
        }
        Curve::Spline { points, .. } => {
            for p in points.iter_mut() {
                for x in p.iter_mut() {
                    *x += d;
                }
            }
            true
        }
        _ => false,
    }
}

/// The eight corners read back as ball patches on their record's sphere and net, bit for bit;
/// each centre r in from its three faces, R = 1.5.
#[test]
fn a_certified_ball_patch_reads_as_one() {
    let mut k = kernel();
    let mut b = rounded_box(&mut k, [0.0; 3]);
    let (r, _) = to_record(&mut k, &mut b).unwrap();
    let balls = ball_faces(&r);
    assert_eq!(balls.len(), 8);
    let (back, order) = to_kernel(&mut k, &r, true).unwrap();
    for i in balls {
        let Surface::BallPatch { center, radius } = r.faces[i].surface else {
            unreachable!()
        };
        let s = solidcore::topology::face::p2::surface(&back, order.faces[i])
            .unwrap()
            .unwrap();
        let solidcore::surface::surface::SurfaceKind::BallPatch(bp) = s.kind() else {
            panic!("face {i} read as {:?}", s.kind());
        };
        let c = bp.centre();
        assert_eq!([c.x, c.y, c.z].map(f64::to_bits), center.map(f64::to_bits));
        assert_eq!(bp.radius().to_bits(), radius.to_bits());
        assert_eq!(radius, 1.5);
        assert_eq!(kernel_net_bits(bp.net()), record_net_bits(&r.faces[i]));
        for (x, side) in [(c.x, 40.0), (c.y, 30.0), (c.z, 60.0)] {
            let near = (x - 1.5).abs().min((x - (side - 1.5)).abs());
            assert!(near <= 1e-12, "face {i}: {c:?}");
        }
    }
}

/// A sphere 1e-9 larger than the net, a net point moved 1e-7, a loop curve moved 1e-7: each
/// corner reads as its exact NURBS with no ball patch label, and the body is still read.
#[test]
fn a_ball_patch_off_its_sphere_reads_as_its_nurbs() {
    let mut k = kernel();
    let mut b = rounded_box(&mut k, [0.0; 3]);
    let (r, _) = to_record(&mut k, &mut b).unwrap();
    let balls = ball_faces(&r);
    assert_eq!(balls.len(), 8);
    for &i in &balls {
        let mut off = r.clone();
        if let Surface::BallPatch { radius, .. } = &mut off.faces[i].surface {
            *radius += 1e-9;
        }
        assert!(
            read_ball(&mut k, &off, i).is_none(),
            "face {i}: larger sphere"
        );

        let mut off = r.clone();
        if let Some(Surface::RationalSpline { homogeneous, .. }) = off.faces[i].nurbs.as_deref_mut()
        {
            let (u, v) = (homogeneous.len() / 2, homogeneous[0].len() / 2);
            let h = &mut homogeneous[u][v];
            h[0] += 1e-7 * h[3];
        }
        assert!(read_ball(&mut k, &off, i).is_none(), "face {i}: net moved");

        let mut off = r.clone();
        let Loop::Edges { edges } = &off.faces[i].loops[0] else {
            panic!("face {i}: an edge loop");
        };
        let e = &mut off.edges[edges[0].edge as usize];
        // the curve and its NURBS form move together, so the record stays consistent and the
        // loop curve lies 1e-7 off the sphere
        let moved = match e.nurbs.as_deref_mut() {
            Some(n) => move_curve(n, 1e-7) && move_curve(&mut e.curve, 1e-7),
            None => move_curve(&mut e.curve, 1e-7),
        };
        assert!(moved, "face {i}: a loop curve that can be moved");
        assert!(read_ball(&mut k, &off, i).is_none(), "face {i}: loop moved");
    }
    // unchanged, every corner still reads as its ball patch
    for &i in &balls {
        assert!(read_ball(&mut k, &r, i).is_some(), "face {i}");
    }
}

/// Far from the origin the certificate is as tight: the corners of a box at
/// (1e5, -7e4, 3e4) read as ball patches, and a sphere 1e-9 larger there reads as the NURBS.
#[test]
fn a_ball_patch_far_from_the_origin_reads_as_one() {
    let mut k = kernel();
    let mut b = rounded_box(&mut k, [1e5, -7e4, 3e4]);
    let (r, _) = to_record(&mut k, &mut b).unwrap();
    let balls = ball_faces(&r);
    assert_eq!(balls.len(), 8);
    for &i in &balls {
        let (c, radius, _) = read_ball(&mut k, &r, i).unwrap_or_else(|| panic!("face {i}"));
        assert_eq!(radius, 1.5);
        assert!(
            c[0] > 9.9e4 && c[1] < -6.9e4 && c[2] > 2.9e4,
            "face {i}: {c:?}"
        );
        let mut off = r.clone();
        if let Surface::BallPatch { radius, .. } = &mut off.faces[i].surface {
            *radius += 1e-9;
        }
        assert!(read_ball(&mut k, &off, i).is_none(), "face {i}");
    }
}

/// A record whose body tolerance is above its edges' and vertices' builds with the body's
/// lowered to the least of them (the flat import's `own_tolerances`): valid at Level 2, and
/// every edge and vertex at least the body's (invariant 5 of `docs/validity-and-tolerances.md`
/// §10), each at its own (the zone, half the record's), none raised.
#[test]
fn a_body_tolerance_above_its_entities_comes_down_to_theirs() {
    let mut k = kernel();
    let mut r = cube(10.0);
    r.tolerance = 1e-4;
    r.edges[3].tolerance = 4e-6;
    r.vertices[5].tolerance = 2e-6;
    r.validate().unwrap();
    let (mut b, _) = to_kernel(&mut k, &r, true).unwrap();
    valid(&mut k, &mut b);
    // the least is the other edges' 1e-6, as a zone: half of it
    assert_eq!(b.tolerance(), 5e-7);
    for &e in b.edge_list() {
        assert!(b.edge(e).unwrap().tolerance >= b.tolerance(), "edge {e:?}");
    }
    for &v in b.vertex_list() {
        assert!(
            b.vertex(v).unwrap().tolerance >= b.tolerance(),
            "vertex {v:?}"
        );
    }
    let mut own: Vec<f64> = b
        .edge_list()
        .iter()
        .map(|&e| b.edge(e).unwrap().tolerance)
        .collect();
    own.sort_by(f64::total_cmp);
    own.dedup();
    assert_eq!(own, vec![5e-7, 2e-6], "edges keep their own zones");
}

/// A tolerance so small that its zone (half of it) underflows to zero passes the record's
/// validation and is refused by the conversion, not dropped to the body's.
#[test]
fn a_tolerance_whose_zone_underflows_is_refused() {
    let mut k = kernel();
    let mut r = cube(1.0);
    r.vertices[0].tolerance = f64::from_bits(1);
    assert!(matches!(
        to_kernel(&mut k, &r, true),
        Err(Unsupported::Invalid(_))
    ));
}

/// An elliptic cylinder: the extrusion of a 2a by 2b ellipse (four conic walls), `h` high.
fn elliptic_cylinder(k: &mut Kernel, a: f64, b: f64, h: f64) -> Brep {
    let q = Point2::new;
    let corners = [q(a, 0.0), q(0.0, b), q(-a, 0.0), q(0.0, -b)];
    let outer = Loop2 {
        segs: (0..4)
            .map(|i| Seg2::Conic {
                a: corners[i],
                apex: corners[i] + corners[(i + 1) % 4],
                b: corners[(i + 1) % 4],
                w: std::f64::consts::FRAC_1_SQRT_2,
            })
            .collect(),
    };
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    extrude_region(
        k,
        &frame,
        &Region2 {
            outer,
            holes: Vec::new(),
        },
        0.0,
        h,
    )
    .unwrap()
}

/// An elliptic cylinder (40 by 15, 10 high) offset as a whole body by 2 out and by 2 in, under its
/// least radius of curvature (b^2 / a = 5.6): the kernel's offset keeps each wall as an implicit
/// offset surface, which the record writes as its certified net within the face's approximation
/// tolerance, keeping the offset as its definition, and reads back to the same record.
#[test]
fn an_implicit_offset_wall_goes_round_as_its_certified_net() {
    for d in [2.0, -2.0] {
        let mut k = kernel();
        let mut body = elliptic_cylinder(&mut k, 40.0, 15.0, 10.0);
        let options = OffsetOptions {
            distance: d,
            extend_convex_edges: true,
            merge_results: true,
        };
        let mut offset = offset_brep_simple(&mut k, &mut body, options).unwrap();
        let (record, _) = to_record(&mut k, &mut offset).unwrap_or_else(|e| panic!("d = {d}: {e}"));
        let definitions = record
            .faces
            .iter()
            .filter(|f| {
                matches!(&f.surface, Surface::Blend { definition }
                if matches!(
                    definition.as_ref(),
                    solidcore_record::brep::blend::BlendDefinition::Offset(_)
                ))
            })
            .count();
        assert!(definitions > 0, "d = {d}: the walls keep their offset");
        let (mut back, _) =
            to_kernel(&mut k, &record, true).unwrap_or_else(|e| panic!("d = {d}: {e}"));
        let (again, _) = to_record(&mut k, &mut back).unwrap_or_else(|e| panic!("d = {d}: {e}"));
        // the faces' surfaces, definitions and nets, bit for bit: the part this change is about.
        // The edges' fitted pcurves are the kernel's own trims and move by rounding on a second
        // write (SolidCraft #21927: a record that does not settle on a second write); that is
        // outside the offset definition and is not compared here.
        let faces = |r: &solidcore_record::brep::Brep| {
            r.faces
                .iter()
                .map(|f| (f.surface.clone(), f.nurbs.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(faces(&again), faces(&record), "d = {d}");
    }
}

/// A face whose tolerance is below the certified bound of its offset net is refused by name: the
/// net is within its bound of the definition, and the record states no bound above the face's own
/// tolerance.
#[test]
fn an_offset_net_with_a_bound_above_the_face_tolerance_is_refused_by_name() {
    let mut k = kernel();
    let mut body = elliptic_cylinder(&mut k, 40.0, 15.0, 10.0);
    let options = OffsetOptions {
        distance: 2.0,
        extend_convex_edges: true,
        merge_results: true,
    };
    let mut offset = offset_brep_simple(&mut k, &mut body, options).unwrap();
    // the walls become their certified nets, as a shell or a thicken leaves them
    let (mut records, mut attributes) = (
        solidcore::topology::topology::NotifyRecords::new(),
        AttributeStore::default(),
    );
    OffsetExecutive::replace_implicit_offsets(
        &mut k,
        &mut offset,
        1e-5,
        &mut NotificationStores {
            records: &mut records,
            attributes: &mut attributes,
            key_of: &solidcore::topology::loopuse::notify_ref,
        },
    )
    .unwrap();
    let faces = solidcore::topology::brep::p1::faces(&offset, None).unwrap();
    for &f in &faces {
        solidcore::topology::face::p3::set_tolerance(&mut offset, f, 1e-5, false, false).unwrap();
    }
    // a face tolerance at the operation's, the bound's: the walls are written
    to_record(&mut k, &mut offset).unwrap();
    for &f in &faces {
        solidcore::topology::face::p3::set_tolerance(&mut offset, f, 1e-12, false, false).unwrap();
    }
    let error = to_record(&mut k, &mut offset).unwrap_err().to_string();
    assert!(
        error.contains("an offset's certified bound is above the face's tolerance"),
        "{error}"
    );
}

#[test]
fn union_mixes_up_names_of_a_unioned_second_operand() {
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::geom::attribute::{
        ids, ApplicationValue, Attribute, AttributeHandlers, AttributeValue, AttributeView,
        Behavior, Placement,
    };
    use solidcore::topology::brep::mirror::transform_matrix;
    use solidcore::EntityRef;

    const PYRAMID_WEDGE_JSON: &str = r#"{"version":5,"tolerance":0.00002,"regions":[{"shells":[0],"void":false},{"shells":[0],"void":false}],"shells":[{"kind":"faces","faces":[{"face":0,"forward":true},{"face":1,"forward":true},{"face":2,"forward":true},{"face":3,"forward":true}],"wires":[]}],"faces":[{"surface":{"kind":"plane","origin":[0.0,-150.00000000000003,259.8076211353316],"u_axis":[0.0,0.5000000000000001,-0.8660254037844387],"v_axis":[1.0,0.0,0.0]},"domain":[[0.0,300.0],[0.0,300.0]],"loops":[{"kind":"edges","edges":[{"edge":0,"forward":true,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[300.00000000000034,300.00000000000017],[1.1368683772161603e-13,1.1368683772161603e-13]]}},{"edge":1,"forward":true,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[0.0,0.0],[300.0,0.0]]}},{"edge":2,"forward":true,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[300.0,0.0],[300.0,300.0]]}}]}]},{"surface":{"kind":"plane","origin":[0.0,0.0,0.0],"u_axis":[0.0,0.49999999999999994,0.8660254037844387],"v_axis":[1.0,0.0,0.0]},"domain":[[0.0,300.0],[0.0,300.0]],"loops":[{"kind":"edges","edges":[{"edge":3,"forward":true,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[300.0000000000002,-1.1368683772161603e-13],[5.684341886080802e-14,299.99999999999994]]}},{"edge":2,"forward":false,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[0.0,0.0],[0.0,300.0]]}},{"edge":4,"forward":true,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[0.0,0.0],[300.0,0.0]]}}]}]},{"surface":{"kind":"plane","origin":[0.0,260.6684889983427,274.7497216870127],"u_axis":[0.0,-0.4999999999999999,-0.8660254037844387],"v_axis":[0.0,-0.8660254037844387,0.5]},"domain":[[0.0,436.5489663256573],[0.0,436.5489663256574]],"loops":[{"kind":"edges","edges":[{"edge":4,"forward":false,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[368.2744831628286,88.37067259516293],[68.27448316282873,88.37067259516293]]}},{"edge":1,"forward":false,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[218.27448316282863,348.1782937304945],[368.2744831628286,88.3706725951629]]}},{"edge":5,"forward":false,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[68.27448316282872,88.37067259516293],[218.27448316282863,348.1782937304945]]}}]}]},{"surface":{"kind":"plane","origin":[-168.90530382580778,-100.06313787692318,406.0839050824102],"u_axis":[0.6546536707079771,-0.4999999999999999,-0.566946709513841],"v_axis":[0.37796447300922714,0.8660254037844388,-0.3273268353539886]},"domain":[[68.47376607685786,487.1669431985464],[68.4737660768581,396.8089249743683]],"loops":[{"kind":"edges","edges":[{"edge":5,"forward":true,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[68.47376607685813,328.28138721218966],[218.4737660768581,68.47376607685804]]}},{"edge":0,"forward":false,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[487.1669431985464,396.8089249743683],[218.47376607685823,68.4737660768581]]}},{"edge":3,"forward":false,"pcurve":{"kind":"spline","knots":[0.0,0.0,1.0,1.0],"points":[[68.47376607685786,328.28138721218966],[487.16694319854605,396.8089249743681]]}}]}]}],"edges":[{"curve":{"kind":"line","start":[300.00000000000017,8.526512829121202e-14,-2.8421709430404007e-13],"end":[1.1368683772161603e-13,-150.00000000000003,259.8076211353315]},"interval":[0.0,1.0],"vertices":[0,1],"tolerance":0.00002,"uses":[{"face":0,"loop":0,"position":0,"upper":false},{"face":3,"loop":0,"position":1,"upper":true}]},{"curve":{"kind":"line","start":[0.0,-150.00000000000003,259.8076211353316],"end":[0.0,0.0,0.0]},"interval":[0.0,1.0],"vertices":[1,2],"tolerance":0.00002,"uses":[{"face":0,"loop":0,"position":1,"upper":false},{"face":2,"loop":0,"position":1,"upper":true}]},{"curve":{"kind":"line","start":[0.0,0.0,0.0],"end":[300.0,0.0,0.0]},"interval":[0.0,1.0],"vertices":[2,0],"tolerance":0.00002,"uses":[{"face":0,"loop":0,"position":2,"upper":false},{"face":1,"loop":0,"position":1,"upper":true}]},{"curve":{"kind":"line","start":[-1.1368683772161603e-13,150.00000000000009,259.80762113533183],"end":[299.99999999999994,2.842170943040401e-14,5.684341886080802e-14]},"interval":[0.0,1.0],"vertices":[3,0],"tolerance":0.00002,"uses":[{"face":1,"loop":0,"position":0,"upper":false},{"face":3,"loop":0,"position":2,"upper":true}]},{"curve":{"kind":"line","start":[0.0,0.0,0.0],"end":[0.0,149.99999999999997,259.8076211353316]},"interval":[0.0,1.0],"vertices":[2,3],"tolerance":0.00002,"uses":[{"face":1,"loop":0,"position":2,"upper":false},{"face":2,"loop":0,"position":0,"upper":true}]},{"curve":{"kind":"line","start":[0.0,149.99999999999997,259.8076211353316],"end":[0.0,-150.00000000000003,259.8076211353316]},"interval":[0.0,1.0],"vertices":[3,1],"tolerance":0.00002,"uses":[{"face":2,"loop":0,"position":2,"upper":true},{"face":3,"loop":0,"position":0,"upper":false}]}],"vertices":[{"point":[300.0,0.0,0.0],"tolerance":0.00002},{"point":[0.0,-150.00000000000003,259.8076211353316],"tolerance":0.00002},{"point":[0.0,0.0,0.0],"tolerance":0.00002},{"point":[0.0,149.99999999999997,259.8076211353316],"tolerance":0.00002}]}"#;

    #[derive(Clone, Debug, PartialEq)]
    struct Names(std::collections::BTreeSet<u32>);
    const NAMES: u64 = ids::USER_1 + 7;

    fn join(view: &AttributeView<'_>, x: ObjectKey, names: &Names) -> Vec<Placement> {
        match view.find_attribute(x, NAMES) {
            Some((handle, a)) => {
                let now = a
                    .application_value::<Names>()
                    .cloned()
                    .unwrap_or_else(|| Names(std::collections::BTreeSet::new()));
                let joined = Names(now.0.union(&names.0).copied().collect());
                if joined == now {
                    return Vec::new();
                }
                vec![Placement::Edit {
                    handle,
                    value: AttributeValue::Application(ApplicationValue::new(joined)),
                }]
            }
            None => vec![Placement::Add {
                on: x,
                attribute: Attribute::application(NAMES, Behavior::Copy, names.clone()),
            }],
        }
    }

    impl AttributeHandlers for Names {
        fn merge(
            &self,
            view: &AttributeView<'_>,
            a: ObjectKey,
            b: ObjectKey,
            merged: ObjectKey,
        ) -> solidcore::Result<Vec<Placement>> {
            let mut all = self.0.clone();
            for x in [a, b, merged] {
                if let Some(n) = view
                    .find_attribute(x, NAMES)
                    .and_then(|(_, a)| a.application_value::<Names>().cloned())
                {
                    all.extend(n.0);
                }
            }
            Ok(join(view, merged, &Names(all)))
        }

        fn coincident(
            &self,
            view: &AttributeView<'_>,
            _from: ObjectKey,
            to: ObjectKey,
        ) -> solidcore::Result<Vec<Placement>> {
            Ok(join(view, to, self))
        }
    }

    let record: Record = serde_json::from_str(PYRAMID_WEDGE_JSON).unwrap();
    let mut k = Kernel::new(&KernelOptions::default());
    let copy = |k: &mut Kernel, i: u32| {
        let (mut body, order) = to_kernel(k, &record, true).unwrap();
        for (f, &face) in order.faces.iter().enumerate() {
            body.add_attribute(
                EntityRef::Face(face),
                Attribute::application(NAMES, Behavior::Copy, Names([10 * i + f as u32].into())),
            )
            .unwrap();
        }
        let sqrt3_2 = 0.866_025_403_784_438_6_f64;
        let sin_cos = [
            (0.0, 1.0),
            (sqrt3_2, 0.5),
            (sqrt3_2, -0.5),
            (0.0, -1.0),
            (-sqrt3_2, -0.5),
            (-sqrt3_2, 0.5),
        ];
        let (s, c) = sin_cos[i as usize];
        let m = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, c, s, 0.0],
            [0.0, -s, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        transform_matrix(k, &mut body, &m, false).unwrap();
        body
    };
    let plane_key = |surface: &Surface| -> (i64, i64, i64, i64) {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = surface
        else {
            panic!("expected planar face in union_mixes_up_names_of_a_unioned_second_operand");
        };
        let raw = [
            u_axis[1] * v_axis[2] - u_axis[2] * v_axis[1],
            u_axis[2] * v_axis[0] - u_axis[0] * v_axis[2],
            u_axis[0] * v_axis[1] - u_axis[1] * v_axis[0],
        ];
        let sign = if raw[0].abs() > 1e-6 {
            if raw[0] < 0.0 {
                -1.0
            } else {
                1.0
            }
        } else if raw[1].abs() > 1e-6 {
            if raw[1] < 0.0 {
                -1.0
            } else {
                1.0
            }
        } else if raw[2] < 0.0 {
            -1.0
        } else {
            1.0
        };
        let n = [raw[0] * sign, raw[1] * sign, raw[2] * sign];
        let d = origin[0] * n[0] + origin[1] * n[1] + origin[2] * n[2];
        (
            (n[0] * 1e4).round() as i64,
            (n[1] * 1e4).round() as i64,
            (n[2] * 1e4).round() as i64,
            (d * 1e4).round() as i64,
        )
    };
    let names_by_plane = |k: &mut Kernel,
                          mut body: Brep|
     -> std::collections::BTreeMap<(i64, i64, i64, i64), Vec<u32>> {
        let (rec, order) = to_record(k, &mut body).unwrap();
        assert_eq!(rec.faces.len(), order.faces.len());
        let mut got = std::collections::BTreeMap::new();
        for (face_rec, &f) in rec.faces.iter().zip(order.faces.iter()) {
            let pk = plane_key(&face_rec.surface);
            let vals = body
                .find_attribute(EntityRef::Face(f), NAMES)
                .and_then(|a| a.application_value::<Names>().cloned())
                .map(|n| n.0.into_iter().collect())
                .unwrap_or_default();
            assert!(got.insert(pk, vals).is_none(), "duplicate plane key {pk:?}");
        }
        got
    };
    let others = |k: &mut Kernel| {
        (2..6).fold(copy(k, 1), |s, i| {
            let c = copy(k, i);
            boolean_union(k, s, c).unwrap()
        })
    };

    let mut want = std::collections::BTreeMap::new();
    let mut base_plane = None;
    for i in 0..6 {
        let mut c = copy(&mut k, i);
        let (rec, _) = to_record(&mut k, &mut c).unwrap();
        let bpk = plane_key(&rec.faces[2].surface);
        if let Some(prev) = base_plane {
            assert_eq!(prev, bpk, "all copies share the merged base plane");
        } else {
            base_plane = Some(bpk);
            want.insert(bpk, vec![2, 12, 22, 32, 42, 52]);
        }
        let spk = plane_key(&rec.faces[3].surface);
        assert!(want.insert(spk, vec![10 * i + 3]).is_none());
    }
    assert_eq!(want.len(), 7);

    let (first, rest) = (copy(&mut k, 0), others(&mut k));
    let r_left = boolean_union(&mut k, rest, first).unwrap();
    assert_eq!(names_by_plane(&mut k, r_left), want, "union(others, first)");

    let (first, rest) = (copy(&mut k, 0), others(&mut k));
    for &f in rest.face_list() {
        let owner = rest
            .face(f)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .owner()
            .unwrap();
        assert_ne!(
            owner,
            solidcore::boolean::merge::p4::notification_key(0, false, EntityRef::Face(f)),
            "union result face {f:?} kept primary merge-namespace owner {owner:?}"
        );
        assert_ne!(
            owner,
            solidcore::boolean::merge::p4::notification_key(0, true, EntityRef::Face(f)),
            "union result face {f:?} kept other merge-namespace owner {owner:?}"
        );
        assert_eq!(
            rest.geometry_owner_key(EntityRef::Face(f)),
            Some(owner),
            "union result face {f:?} geometry_owner_key must stay in sync with surface owner"
        );
    }
    let mut r_right = boolean_union(&mut k, first, rest).unwrap();
    assert!(check_brep(&mut k, &mut r_right, CheckLevel::Level2)
        .unwrap()
        .is_valid());
    assert_eq!(
        names_by_plane(&mut k, r_right),
        want,
        "union(first, others)"
    );

    let seq = (1..6).fold(copy(&mut k, 0), |s, i| {
        let c = copy(&mut k, i);
        boolean_union(&mut k, s, c).unwrap()
    });
    assert_eq!(names_by_plane(&mut k, seq), want, "sequential fold");
}
