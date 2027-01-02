//! The record evaluator's tests (`solidcraft_geom::brep`), with solidcore's checks as the oracle,
//! and the record motions' ([`crate::placement`]) and face flux's ([`crate::face_flux`]).
use crate::placement;
use crate::services::brep::{eval, form};
use cad_geom::det::DetMath;
use solidcore_ops::{label, pcurve, record_check as check};
use solidcore_record::Vec3;
use solidcore_record::brep::*;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::Projections as _;
use std::f64::consts::{FRAC_PI_2, TAU};

fn segment(a: f64, b: f64) -> Curve2 {
    Curve2::Spline { knots: vec![a, a, b, b], points: vec![[a, 0.], [b, 1.]] }
}
fn a_frame() -> Frame {
    Frame { origin: [1., 2., 3.], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] }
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
                    let at = EdgeUseRef { face: fi as u32, r#loop: li as u32, position: p as u32, upper: !u.forward };
                    b.edges[u.edge as usize].uses.push(at);
                }
            }
        }
    }
}

/// Every analytic face and conic edge on its NURBS form, as producers make them: a face's form
/// over its stated domain, a circle about a face's axis labelled on its frame (`form::edge`).
fn on_forms(b: &mut Brep) {
    let frames: Vec<Frame> = b.faces.iter().filter(|f| f.nurbs.is_none()).filter_map(|f| form::frame_of(&f.surface)).collect();
    for f in &mut b.faces {
        if f.nurbs.is_none()
            && let Some((n, d)) = form::surface(&f.surface, f.domain)
        {
            (f.nurbs, f.domain) = (Some(n.into()), d);
        }
    }
    for e in &mut b.edges {
        if e.nurbs.is_none()
            && let Some((label, _, Some((n, iv)))) = form::edge(&e.curve, e.interval, &frames, b.tolerance)
        {
            (e.curve, e.nurbs, e.interval) = (label, Some(n.into()), iv);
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
    let mut b = Brep { version: VERSION, tolerance: 1e-7, regions, shells: Vec::new(), faces: Vec::new(), edges: Vec::new(), vertices: Vec::new() };
    let mut vertex_of = vec![None; points.len()];
    let mut vertex = |b: &mut Brep, p: usize| -> u32 {
        *vertex_of[p].get_or_insert_with(|| {
            b.vertices.push(Vertex { point: points[p], tolerance: 1e-7 });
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
                            curve: Curve::Line { start: points[a], end: points[z] },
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
                loop_.push(OrientedEdge { edge, forward, pcurve: segment(0., 1.).into() });
            }
            uses.push(OrientedFace { face: b.faces.len() as u32, forward: true });
            // The plane through the cycle's first three points: its natural normal is the cycle's.
            let [o, p, q] = [0, 1, 2].map(|k| points[cycle[k]]);
            let axis = |a: [f64; 3]| [a[0] - o[0], a[1] - o[1], a[2] - o[2]];
            let surface = Surface::Plane { origin: o, u_axis: axis(p), v_axis: axis(q) };
            b.faces.push(Face { nurbs: None, surface, domain: [[-10., 10.], [-10., 10.]], loops: vec![Loop::Edges { edges: loop_ }] });
        }
        b.shells.push(Shell::Faces { faces: uses, wires: vec![] });
    }
    list_uses(&mut b);
    fit_pcurves(&mut b);
    b
}

fn infinite(shells: Vec<u32>) -> Region {
    Region { shells, void: false }
}
const SQUARE: [[f64; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]];
fn sheet() -> Brep {
    faceted(&SQUARE, &[&[&[0, 1, 2, 3]]], vec![infinite(vec![0])])
}
const TETRA: [[f64; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
const TETRA_FACES: [&[usize]; 4] = [&[0, 2, 1], &[0, 1, 3], &[1, 2, 3], &[0, 3, 2]];
fn tetra() -> Brep {
    faceted(&TETRA, &[&TETRA_FACES], vec![infinite(vec![0]), Region { shells: vec![0], void: false }])
}
/// A tetrahedron with a tetrahedral void inside it.
fn hollow() -> Brep {
    let mut points = TETRA.to_vec();
    points.extend(TETRA.map(|p| p.map(|x| 0.2 + 0.1 * x)));
    let inner: Vec<Vec<usize>> = TETRA_FACES.iter().map(|c| c.iter().rev().map(|i| i + 4).collect()).collect();
    let inner: Vec<&[usize]> = inner.iter().map(Vec::as_slice).collect();
    faceted(
        &points,
        &[&TETRA_FACES, &inner],
        vec![infinite(vec![0]), Region { shells: vec![0, 1], void: false }, Region { shells: vec![1], void: true }],
    )
}
/// The side of a cylinder: one face bounded by two circles and a seam edge used twice.
fn tube() -> Brep {
    let f = a_frame();
    let circle = |z: f64| Curve::Circle { frame: Frame { origin: [1., 2., 3. + z], ..f.clone() }, radius: 2. };
    let edge = |curve, interval, vertices| Edge { nurbs: None, curve, interval, vertices, tolerance: 1e-7, uses: vec![] };
    let mut b = Brep {
        version: VERSION,
        tolerance: 1e-7,
        regions: vec![infinite(vec![0])],
        shells: vec![Shell::Faces { faces: vec![OrientedFace { face: 0, forward: true }], wires: vec![] }],
        faces: vec![Face {
            nurbs: None,
            surface: Surface::Cylinder { frame: f.clone(), radius: 2. },
            domain: [[0., TAU], [0., 5.]],
            loops: vec![Loop::Edges {
                edges: vec![
                    OrientedEdge { edge: 0, forward: true, pcurve: segment(0., TAU).into() },
                    OrientedEdge { edge: 1, forward: true, pcurve: segment(0., 1.).into() },
                    OrientedEdge { edge: 2, forward: false, pcurve: segment(0., TAU).into() },
                    OrientedEdge { edge: 1, forward: false, pcurve: segment(0., 1.).into() },
                ],
            }],
        }],
        edges: vec![
            edge(circle(0.), [0., TAU], [0, 0]),
            edge(Curve::Line { start: [3., 2., 3.], end: [3., 2., 8.] }, [0., 1.], [0, 1]),
            edge(circle(5.), [0., TAU], [1, 1]),
        ],
        vertices: vec![Vertex { point: [3., 2., 3.], tolerance: 1e-7 }, Vertex { point: [3., 2., 8.], tolerance: 1e-7 }],
    };
    list_uses(&mut b);
    on_forms(&mut b);
    fit_pcurves(&mut b);
    b
}
/// One face on `surface` bounded by one loop of `uses` (edge index, forward), each edge's
/// pcurves fitted, as an open sheet.
fn one_face(surface: Surface, domain: [[f64; 2]; 2], edges: Vec<(Curve, [f64; 2], [u32; 2])>, vertices: &[[f64; 3]], uses: &[(u32, bool)]) -> Brep {
    let mut b = Brep {
        version: VERSION,
        tolerance: 1e-7,
        regions: vec![infinite(vec![0])],
        shells: vec![Shell::Faces { faces: vec![OrientedFace { face: 0, forward: true }], wires: vec![] }],
        faces: vec![Face {
            nurbs: None,
            surface,
            domain,
            loops: vec![Loop::Edges {
                edges: uses.iter().map(|&(edge, forward)| OrientedEdge { edge, forward, pcurve: segment(0., 1.).into() }).collect(),
            }],
        }],
        edges: edges
            .into_iter()
            .map(|(curve, interval, vertices)| Edge { nurbs: None, curve, interval, vertices, tolerance: 1e-7, uses: vec![] })
            .collect(),
        vertices: vertices.iter().map(|&point| Vertex { point, tolerance: 1e-7 }).collect(),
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
        frame: Frame { origin: [0., 0., 0.], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] },
        major_radius: big,
        minor_radius: small,
        tube_start: 0.0,
    };
    let about = |z: f64| Frame { origin: [0., 0., z], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] };
    let quarter = Curve::Circle { frame: Frame { origin: [big, 0., 0.], x_axis: [1., 0., 0.], y_axis: [0., 0., 1.] }, radius: small };
    one_face(
        torus,
        [[0., TAU], [0., FRAC_PI_2]],
        vec![
            (Curve::Circle { frame: about(0.), radius: big + small }, [0., TAU], [0, 0]),
            (quarter, [0., FRAC_PI_2], [0, 1]),
            (Curve::Circle { frame: about(small), radius: big }, [0., TAU], [1, 1]),
        ],
        &[[big + small, 0., 0.], [big, 0., small]],
        &[(0, true), (1, true), (2, false), (1, false)],
    )
}
/// A whole sphere bounded by one meridian from pole to pole, used twice: a closed shell.
fn ball() -> Brep {
    let meridian = Curve::Circle { frame: Frame { origin: [1., 2., 3.], x_axis: [1., 0., 0.], y_axis: [0., 0., 1.] }, radius: 2. };
    let mut b = one_face(
        Surface::Sphere { frame: a_frame(), radius: 2. },
        [[0., TAU], [-FRAC_PI_2, FRAC_PI_2]],
        vec![(meridian, [-FRAC_PI_2, FRAC_PI_2], [0, 1])],
        &[[1., 2., 1.], [1., 2., 5.]],
        &[(0, true), (0, false)],
    );
    b.regions.push(Region { shells: vec![0], void: false });
    b
}
/// The sheet with a vertex loop inside it, a wire shell and a vertex shell beside it.
fn sheet_with_lower_forms() -> Brep {
    let mut b = sheet();
    let n = b.vertices.len() as u32;
    // Vertex order: edge vertices first (the wire edge's), then the vertex loop's, then the shell's.
    b.vertices.extend([[2., 0., 0.], [3., 0., 0.], [0.5, 0.5, 0.], [5., 5., 5.]].map(|point| Vertex { point, tolerance: 1e-7 }));
    b.edges.push(Edge {
        nurbs: None,
        curve: Curve::Line { start: [2., 0., 0.], end: [3., 0., 0.] },
        interval: [0., 1.],
        vertices: [n, n + 1],
        tolerance: 1e-7,
        uses: vec![],
    });
    b.faces[0].loops.push(Loop::Vertex { vertex: n + 2 });
    b.shells.push(Shell::Wire { edges: vec![4] });
    b.shells.push(Shell::Vertex { vertex: n + 3 });
    b.regions[0].shells.extend([1, 2]);
    b
}

#[test]
fn every_form_validates_and_round_trips_without_a_kernel() {
    for (name, body) in [
        ("sheet", sheet()),
        ("closed", tetra()),
        ("void", hollow()),
        ("seam", tube()),
        ("seam on a closed spline", closed_band()),
        ("seam from pole to pole", ball()),
        ("lower forms", sheet_with_lower_forms()),
    ] {
        check::validate(&body).unwrap_or_else(|e| panic!("{name}: {e}"));
        solidcore_ops::record_check::agreement(&body).unwrap_or_else(|e| panic!("{name}: {e}"));
        let bytes = serde_json::to_vec(&body).unwrap();
        let restored: Brep = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body, restored, "{name}");
        assert!(!String::from_utf8(bytes).unwrap().contains("truck"));
    }
}

/// One defect each on a record with NURBS forms; every one is refused (the rest are the
/// record's own tests).
#[test]
fn one_defect_fixtures_on_forms_are_refused() {
    let cases: Vec<(&str, &str, Brep)> = vec![
        ("pcurve interval", "pcurve interval differs from its edge's", {
            let mut b = tube();
            if let Loop::Edges { edges } = &mut b.faces[0].loops[0] {
                edges[0].pcurve = segment(0., TAU - 1e-3).into();
            }
            b
        }),
        ("edge interval past its form", "parameter interval outside the natural domain", {
            let mut b = tube();
            b.edges[0].interval = [0., 4.1];
            b
        }),
        ("face domain outside the sphere", "parameter interval outside the natural domain", {
            let mut b = sheet();
            formed(&mut b, Surface::Sphere { frame: a_frame(), radius: 2. }, [[0., TAU], [-FRAC_PI_2, FRAC_PI_2]]);
            b.faces[0].domain[1][0] -= 0.1;
            b
        }),
        ("face domain past its form", "parameter interval outside the natural domain", {
            let mut b = tube();
            b.faces[0].domain[0] = [0., 4.1];
            b
        }),
        ("cone domain past its apex", "parameter interval outside the natural domain", {
            let mut b = sheet();
            formed(&mut b, Surface::Cone { frame: a_frame(), radius_at_origin: 1., half_angle: 0.25 * std::f64::consts::PI }, [[0., 1.], [-1., 1.]]);
            b.faces[0].domain[1][0] = -2.;
            b
        }),
    ];
    for (name, expected, body) in cases {
        let error = check::validate(&body).err().unwrap_or_else(|| panic!("{name} was accepted"));
        assert_eq!(error.0, expected, "{name}");
    }
}

/// Face 0 relabelled `surface` on its NURBS form over `domain` (its loops left as they were).
fn formed(b: &mut Brep, surface: Surface, domain: [[f64; 2]; 2]) {
    let (nurbs, domain) = form::surface(&surface, domain).expect("a form");
    let f = &mut b.faces[0];
    (f.surface, f.nurbs, f.domain) = (surface, Some(nurbs.into()), domain);
}
fn pcurve_of(b: &mut Brep, face: usize, position: usize) -> &mut Curve2 {
    let Loop::Edges { edges } = &mut b.faces[face].loops[0] else { panic!("an edge loop") };
    &mut edges[position].pcurve
}
fn shift(c: &mut Curve2, by: [f64; 2]) {
    match c {
        Curve2::Spline { points, .. } => points.iter_mut().for_each(|p| *p = [p[0] + by[0], p[1] + by[1]]),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter_mut().for_each(|h| *h = [h[0] + by[0] * h[2], h[1] + by[1] * h[2], h[2]]),
    }
}

/// A pcurve whose interval ends a rounding short of its edge's (as a kernel that snaps an edge's
/// end to its knot hands it back) is read at its end: the record validates and checks.
#[test]
fn a_pcurve_a_rounding_short_of_its_edge_is_read_at_its_end() {
    let mut b = sheet();
    let Curve2::Spline { knots, .. } = pcurve_of(&mut b, 0, 0) else { panic!("a spline pcurve") };
    let end = *knots.last().unwrap();
    let short = end - 1e-11 * end.abs().max(1.0);
    for k in knots.iter_mut().filter(|k| **k == end) {
        *k = short;
    }
    check::validate(&b).unwrap();
    solidcore_ops::record_check::agreement(&b).unwrap();
}

/// One geometric defect each, structurally valid: every one is refused, naming the record.
#[test]
fn geometric_defects_are_refused_by_record() {
    use solidcore_ops::record_check::{Problem, Record};
    let off = |what| move |p: &Problem| matches!(p, Problem::Off { what: w, .. } if *w == what);
    let cases: Vec<(&str, Record, Box<dyn Fn(&Problem) -> bool>, Brep)> = vec![
        ("vertex off its curve's start", Record::Edge(0), Box::new(off("curve start misses its start vertex")), {
            let mut b = sheet();
            b.vertices[0].point = [0., 0., 0.01];
            b
        }),
        ("vertex off its curve's end", Record::Edge(0), Box::new(off("curve end misses its end vertex")), {
            let mut b = sheet();
            b.edges[0].curve = Curve::Line { start: SQUARE[0], end: [1., 0., 0.01] };
            b
        }),
        ("pcurve shifted off its edge", Record::Use { face: 0, r#loop: 0, position: 1 }, Box::new(off("pcurve start lifts off its edge's curve")), {
            let mut b = sheet();
            shift(pcurve_of(&mut b, 0, 1), [0., 0.1]);
            b
        }),
        ("pcurve bowed off its edge", Record::Use { face: 0, r#loop: 0, position: 0 }, Box::new(off("pcurve middle lifts off its edge's curve")), {
            let mut b = sheet();
            let pc = pcurve_of(&mut b, 0, 0);
            let (a, z) = (pcurve::eval(pc, 0.).unwrap(), pcurve::eval(pc, 1.).unwrap());
            let middle = [0.5 * (a[0] + z[0]), 0.5 * (a[1] + z[1]) + 0.1];
            *pc = Curve2::Spline { knots: vec![0., 0., 0., 1., 1., 1.], points: vec![a, middle, z] };
            b
        }),
        (
            "seam pcurve on the wrong period",
            Record::Use { face: 0, r#loop: 0, position: 1 },
            Box::new(|p: &Problem| matches!(p, Problem::Period { .. })),
            {
                // One turn of the tube's NURBS form is four quarters.
                let mut b = tube();
                shift(pcurve_of(&mut b, 0, 1), [4., 0.]);
                b
            },
        ),
        ("vertex loop off its surface", Record::VertexLoop { face: 0, r#loop: 1 }, Box::new(off("vertex lies off its face's surface")), {
            let mut b = sheet_with_lower_forms();
            b.vertices[6].point[2] = 0.01;
            b
        }),
        (
            "seam uses of a closed spline on one line",
            Record::Use { face: 0, r#loop: 0, position: 1 },
            // On the ring's NURBS form one turn is four quarters.
            Box::new(|p: &Problem| *p == Problem::Period { gap: 4., period: 4. }),
            {
                let mut b = closed_band();
                shift(pcurve_of(&mut b, 0, 1), [-4., 0.]);
                b
            },
        ),
        (
            "seam from pole to pole on one line",
            Record::Loop { face: 0, r#loop: 0 },
            Box::new(|p: &Problem| {
                matches!(p, Problem::Empty { area } if area.abs() < 1e-9) && p.to_string().starts_with("loop encloses no (u, v) area (signed area ")
            }),
            {
                let mut b = ball();
                let mid = |b: &mut Brep, k: usize| pcurve::eval(pcurve_of(b, 0, k), 0.).unwrap()[0];
                let by = mid(&mut b, 0) - mid(&mut b, 1);
                // On the sphere's NURBS form one turn is four quarters.
                assert!((by.abs() - 4.).abs() < 1e-9, "a period apart: {by}");
                shift(pcurve_of(&mut b, 0, 1), [by, 0.]);
                b
            },
        ),
        (
            "outer loop clockwise",
            Record::Loop { face: 0, r#loop: 0 },
            Box::new(|p: &Problem| {
                matches!(p, Problem::Turn { outer: true, area } if (*area + 1.).abs() < 1e-12)
                    && p.to_string() == "outer loop runs clockwise in (u, v) (signed area -1)"
            }),
            {
                // The plane's axes swapped turn its natural normal over: the loop, unchanged in
                // space, runs clockwise about it.
                let mut b = sheet();
                if let Surface::Plane { u_axis, v_axis, .. } = &mut b.faces[0].surface {
                    std::mem::swap(u_axis, v_axis);
                }
                fit_pcurves(&mut b);
                b
            },
        ),
    ];
    for (name, record, problem, body) in cases {
        check::validate(&body).unwrap_or_else(|e| panic!("{name}: structurally valid: {e}"));
        let error = solidcore_ops::record_check::agreement(&body).err().unwrap_or_else(|| panic!("{name} was accepted"));
        assert_eq!(error.record, record, "{name}: {error}");
        assert!(problem(&error.problem), "{name}: {error}");
    }
}

/// Records `validate` would refuse, checked anyway: errors, never panics.
#[test]
fn hostile_records_never_panic_the_geometry_check() {
    let mut cases: Vec<Brep> = Vec::new();
    let mut b = sheet();
    b.vertices[0].point = [f64::NAN; 3];
    cases.push(b);
    let mut b = sheet();
    b.edges[0].vertices = [u32::MAX; 2];
    cases.push(b);
    let mut b = sheet();
    if let Loop::Edges { edges } = &mut b.faces[0].loops[0] {
        edges[2].edge = u32::MAX;
    }
    cases.push(b);
    let mut b = sheet();
    shift(pcurve_of(&mut b, 0, 0), [f64::NAN, 0.]);
    cases.push(b);
    let mut b = sheet();
    *pcurve_of(&mut b, 0, 3) = Curve2::Spline { knots: vec![], points: vec![] };
    cases.push(b);
    let mut b = sheet();
    b.edges[1].interval = [f64::NEG_INFINITY, f64::INFINITY];
    cases.push(b);
    let mut b = sheet_with_lower_forms();
    b.faces[0].loops[1] = Loop::Vertex { vertex: u32::MAX };
    cases.push(b);
    let mut b = tube();
    if let Some(Surface::RationalSpline { homogeneous, .. }) = b.faces[0].nurbs.as_deref_mut() {
        homogeneous[0][0][0] = f64::NAN;
    }
    cases.push(b);
    let mut b = tube();
    b.edges[0].tolerance = f64::NAN;
    cases.push(b);
    let mut b = sheet();
    let circle = Box::new(Curve::Circle { frame: a_frame(), radius: 1. });
    let identity = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    b.faces[0].surface = Surface::PlacedRevolution { profile: circle, origin: [0.; 3], axis: [0., 0., 1.], matrix: identity, forward: true };
    cases.push(b);
    for (i, b) in cases.iter().enumerate() {
        let checked = std::panic::catch_unwind(|| solidcore_ops::record_check::agreement(b));
        assert!(matches!(checked, Ok(Err(_))), "case {i}: {checked:?}");
    }
}

/// The record's geometric records the kernel checks, which the record's structural validation
/// leaves alone: frames, planes, placements and a cone's apex.
#[test]
fn frames_planes_placements_and_apexes_are_the_kernels() {
    let f = a_frame();
    let mut skewed = f.clone();
    skewed.y_axis = skewed.x_axis;
    assert!(check::frame(&f).is_ok());
    assert_eq!(check::frame(&skewed).map_err(|e| e.0), Err("nonorthonormal frame"));
    let p = Surface::Plane { origin: [0.; 3], u_axis: [1., 0., 0.], v_axis: [2., 0., 0.] };
    assert_eq!(check::surface(&p).map_err(|e| e.0), Err("degenerate plane"));
    let line = Box::new(Curve::Line { start: [0.; 3], end: [1.; 3] });
    let identity = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let s = Surface::PlacedRevolution { profile: line.clone(), origin: [0.; 3], axis: [0., 0., 1.], matrix: identity, forward: false };
    check::surface(&s).unwrap();
    assert_eq!(label::surface_natural(&s), [Natural::Periodic, UNBOUNDED]);
    let mut flat = identity;
    flat[2] = [0.; 4];
    let bad = Surface::PlacedRevolution { profile: line, origin: [0.; 3], axis: [0., 0., 1.], matrix: flat, forward: true };
    assert_eq!(check::surface(&bad).map_err(|e| e.0), Err("singular revolution placement"));
    // A cone narrowing along z (a negative half angle, as SMLib makes them) lies below its apex.
    let apex = 2. / 0.2f64.det_tan();
    let narrowing = Surface::Cone { frame: f, radius_at_origin: 2., half_angle: -0.2 };
    assert_eq!(label::surface_natural(&narrowing)[1], Natural::Range(f64::NEG_INFINITY, apex));
    // A record with a skewed frame is structurally valid, and refused by the kernel's check.
    let mut b = tube();
    let Surface::Cylinder { frame, .. } = &mut b.faces[0].surface else { panic!("a cylinder") };
    frame.y_axis = frame.x_axis;
    b.validate().unwrap();
    assert_eq!(check::validate(&b).map_err(|e| e.0), Err("nonorthonormal frame"));
}

/// A face's box on its label ([`solidcore_ops::eval_surface::extent`]), poles to rounding.
fn extent(label: &Surface, loops: &[Vec<(&Curve, [f64; 2], bool)>]) -> [[f64; 2]; 2] {
    solidcore_ops::eval_surface::extent(label, loops, 1e-9).expect("no refusal").expect("an extent")
}

/// A cylinder face round its axis with a hole beside its seam: the seam at 350 degrees (so its
/// loop projects from 350 degrees on), the hole at 15..25 degrees (which on its own projects a
/// turn below). The face's box is the outer loop's turn with the hole in it; the hole's own
/// placement made a box from 15 degrees that cut the turn short and left the seam outside it
/// (#4598: a bored rod read back with its bore's pcurve a period off its face).
#[test]
fn a_hole_beside_the_seam_lies_in_its_face_turn() {
    let (r, h) = (20.0f64, 60.0);
    let cylinder = Surface::Cylinder { frame: Frame { origin: [0.; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] }, radius: r };
    let s = -10f64.to_radians();
    let at = |a: f64, z: f64| [r * a.det_cos(), r * a.det_sin(), z];
    let ring = |z: f64| Curve::Circle {
        frame: Frame { origin: [0., 0., z], x_axis: [s.det_cos(), s.det_sin(), 0.], y_axis: [-s.det_sin(), s.det_cos(), 0.] },
        radius: r,
    };
    let (bottom, top) = (ring(0.), ring(h));
    let seam = Curve::Line { start: at(s, 0.), end: at(s, h) };
    let (a0, a1) = (15f64.to_radians(), 25f64.to_radians());
    let hole =
        Curve::Spline { knots: vec![0., 0., 1., 2., 3., 4., 4.], points: vec![at(a0, 25.), at(a1, 25.), at(a1, 35.), at(a0, 35.), at(a0, 25.)] };
    let outer = vec![(&bottom, [0., TAU], true), (&seam, [0., 1.], true), (&top, [0., TAU], false), (&seam, [0., 1.], false)];
    let inner = vec![(&hole, [0., 4.], true)];
    let [u, v] = extent(&cylinder, &[outer, inner]);
    assert!((u[1] - u[0] - TAU).abs() < 1e-9, "one turn: {u:?}");
    assert!((u[0].rem_euclid(TAU) - s.rem_euclid(TAU)).abs() < 1e-9, "from the seam: {u:?}");
    let hole_u = a0 + ((u[0] - a0) / TAU).ceil() * TAU;
    assert!(hole_u > u[0] && hole_u + (a1 - a0) < u[1], "the hole in the turn: {u:?}");
    assert!(v[0].abs() < 1e-9 && (v[1] - h).abs() < 1e-9, "{v:?}");
}

/// A hemisphere bounded by its rim and its seam, its loop starting a quarter turn along the rim
/// (the order a re-imported dimple's loop came in): along the rim to the seam, down the seam to
/// the pole, up it on the other side and round the rest of the rim. Through the pole the loop goes
/// on a turn away; continuing from the point before the pole put the seam's second use on the
/// first and the box a quarter turn off the seam (oracle 14: the re-imported face's form over
/// -270..90 degrees, its pcurves over 0..360, and its area a quarter short).
#[test]
fn a_loop_through_a_pole_closes_its_turn_from_the_seam() {
    let r = 15.0f64;
    let sphere = Surface::Sphere { frame: Frame { origin: [0.; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] }, radius: r };
    let rim = Curve::Circle { frame: Frame { origin: [0.; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] }, radius: r };
    let seam = Curve::Circle { frame: Frame { origin: [0.; 3], x_axis: [1., 0., 0.], y_axis: [0., 0., -1.] }, radius: r };
    let outer =
        vec![(&rim, [0., FRAC_PI_2], false), (&seam, [0., FRAC_PI_2], true), (&seam, [0., FRAC_PI_2], false), (&rim, [FRAC_PI_2, TAU], false)];
    let [u, v] = extent(&sphere, &[outer]);
    assert!((u[1] - u[0] - TAU).abs() < 1e-9, "one turn: {u:?}");
    let from = u[0].rem_euclid(TAU);
    assert!(from.min(TAU - from) < 1e-9, "from the seam: {u:?}");
    assert!((v[0] + FRAC_PI_2).abs() < 1e-9 && v[1].abs() < 1e-9, "{v:?}");
}

/// A face's box reaches its boundary's extremes, not its samples' nearest ones: an ellipse cut
/// from a cylinder of radius 20 by a plane at 45 degrees rises 20 above its centre, at an angle
/// between the points the box is sampled at. Short of it, the face's NURBS form stopped below the
/// edge (#4598: the bore of a re-imported rod ended 2.3e-4 short of where it meets the rod).
#[test]
fn a_face_box_reaches_its_boundary_extremes() {
    let r = 20.0f64;
    let cylinder = Surface::Cylinder { frame: Frame { origin: [0.; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] }, radius: r };
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let cut = Curve::Ellipse { frame: Frame { origin: [0., 0., 30.], x_axis: [c, 0., c], y_axis: [0., 1., 0.] }, radii: [r * 2f64.sqrt(), r] };
    let [_, v] = extent(&cylinder, &[vec![(&cut, [0.1, 0.1 + TAU], true)]]);
    assert!((v[0] - 10.0).abs() < 1e-9 && (v[1] - 50.0).abs() < 1e-9, "{v:?}");
}

/// A point next to a sphere's pole is a pole to within the reach it is given: crossing half a
/// turn of longitude there moves it about π times its distance from the axis, and no further.
#[test]
fn a_point_beside_a_pole_is_one_within_its_reach() {
    let sphere = eval::SurfaceEval::new(&Surface::Sphere { frame: a_frame(), radius: 2. }).unwrap();
    let near = [0.3, FRAC_PI_2 - 1e-7];
    // 2e-7 mm from the axis: half a turn moves it 2π·1e-7.
    assert_eq!(sphere.pole(near), [false, false]);
    assert_eq!(sphere.pole_within(near, 1e-6), [true, false]);
    assert_eq!(sphere.pole_within(near, 1e-7), [false, false]);
    assert_eq!(sphere.pole_within([0.3, 0.2], 1e-3), [false, false]);
}

/// The analytic surfaces' partials up to the fourth order agree with their first and second
/// derivatives and are each the derivative of the order below (central differences).
#[test]
fn analytic_partials_are_the_derivatives_of_the_order_below() {
    use crate::services::tess::partials::MAX_PARTIAL_ORDER;
    let f = Frame { origin: [1., 2., 3.], x_axis: [0.6, 0.8, 0.], y_axis: [0., 0., 1.] };
    let surfaces = [
        Surface::Cylinder { frame: f.clone(), radius: 3. },
        Surface::Cone { frame: f.clone(), radius_at_origin: 2., half_angle: 0.3 },
        Surface::Sphere { frame: f.clone(), radius: 4. },
        Surface::Torus { frame: f.clone(), major_radius: 5., minor_radius: 1.5, tube_start: 0.0 },
    ];
    let (u, v, h) = (0.8, 0.4, 1e-4);
    let close = |a: solidcore_record::Vec3, b: solidcore_record::Vec3, tol: f64| a.dist(b) <= tol * (1.0 + a.len().max(b.len()));
    for s in &surfaces {
        let e = eval::SurfaceEval::new(s).unwrap();
        let d = e.partials(u, v).unwrap();
        let (p, su, sv) = e.derivs(u, v).unwrap();
        let (suu, suv, svv) = e.second(u, v).unwrap();
        for (a, b) in [(d[0][0], p), (d[1][0], su), (d[0][1], sv), (d[2][0], suu), (d[1][1], suv), (d[0][2], svv)] {
            assert!(close(a, b, 1e-12), "{s:?}: {a:?} vs {b:?}");
        }
        let (up, um, vp, vm) =
            (e.partials(u + h, v).unwrap(), e.partials(u - h, v).unwrap(), e.partials(u, v + h).unwrap(), e.partials(u, v - h).unwrap());
        for i in 0..MAX_PARTIAL_ORDER {
            for j in 0..MAX_PARTIAL_ORDER - i {
                assert!(close((up[i][j] - um[i][j]) * (0.5 / h), d[i + 1][j], 1e-6), "{s:?} d/du ({i},{j})");
                assert!(close((vp[i][j] - vm[i][j]) * (0.5 / h), d[i][j + 1], 1e-6), "{s:?} d/dv ({i},{j})");
            }
        }
    }
}

/// A curve's curvature vector, exactly, on every kind of record: a circle's is 1/R towards its
/// centre (as a conic and as SMLib's rational quadratic B-spline of it); an ellipse's at its
/// vertices is a/b² and b/a²; a line is straight; and the circle where a plane z = 3 cuts a
/// sphere of radius 5 about the origin, traced from a rough leader, has radius 4.
#[test]
fn curve_jets_are_exact_on_every_record() {
    use solidcore_record::Vec3;
    let near = |a: Vec3, b: Vec3| a.dist(b) <= 1e-9 * (1.0 + b.len());
    let jet = |c: &Curve, t: f64| eval::CurveEval::new(c).unwrap().jet(t).unwrap();
    let flat = Frame { origin: [1., 2., 3.], x_axis: [0.6, 0.8, 0.], y_axis: [-0.8, 0.6, 0.] };
    let o = Vec3::new(1., 2., 3.);
    for t in [0.0, 0.7, 2.5, 5.9] {
        let j = jet(&Curve::Circle { frame: flat.clone(), radius: 4. }, t);
        assert!(near(j.curvature, (o - j.point) * (1.0 / 16.0)), "{j:?}");
        assert!(j.tangent.dot(j.curvature).abs() < 1e-12);
    }
    // A quarter circle of radius 2 as a rational quadratic.
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quarter =
        Curve::RationalSpline { knots: vec![0., 0., 0., 1., 1., 1.], homogeneous: vec![[2., 0., 0., 1.], [2. * w, 2. * w, 0., w], [0., 2., 0., 1.]] };
    for t in [0.0, 0.3, 0.5, 1.0] {
        let j = jet(&quarter, t);
        assert!(near(j.curvature, j.point * -0.25), "{t}: {j:?}");
    }
    let (a, b) = (10.0, 4.0);
    let ellipse = Curve::Ellipse { frame: flat.clone(), radii: [a, b] };
    assert!((jet(&ellipse, 0.0).curvature.len() - a / (b * b)).abs() < 1e-12);
    assert!((jet(&ellipse, FRAC_PI_2).curvature.len() - b / (a * a)).abs() < 1e-12);
    assert_eq!(jet(&Curve::Line { start: [0.; 3], end: [1., 2., 3.] }, 0.4).curvature, Vec3::ZERO);
    // The plane z = 3 and a sphere of radius 5: a circle of radius 4 about (0, 0, 3).
    let z = Frame { origin: [0.; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] };
    let leader = Curve::Polyline { points: (0..=12).map(|k| (k as f64 * TAU / 12.0).det_sin_cos()).map(|(s, c)| [4.1 * c, 4.1 * s, 3.2]).collect() };
    let cut = Curve::SurfaceIntersection {
        surfaces: [
            Box::new(Surface::Plane { origin: [0., 0., 3.], u_axis: [1., 0., 0.], v_axis: [0., 1., 0.] }),
            Box::new(Surface::Sphere { frame: z, radius: 5. }),
        ],
        leader: Box::new(leader),
        tolerance: 1e-6,
    };
    for t in [0.0, 1.5, 4.25, 11.0] {
        let j = jet(&cut, t);
        let centre = Vec3::new(0., 0., 3.);
        assert!((j.point.dist(centre) - 4.0).abs() < 1e-9 && (j.point.z - 3.0).abs() < 1e-12, "{j:?}");
        assert!(near(j.curvature, (centre - j.point) * (1.0 / 16.0)), "{t}: {j:?}");
        assert!(j.tangent.dot(j.point - centre).abs() < 1e-9);
    }
}

#[test]
fn a_form_on_arcs_of_its_own_is_the_surface_and_does_not_close_around_an_open_face() {
    // A torus face round 280° of its tube: on the quarter grid it needs all four quarters, a form
    // that closes on itself; on arcs of its own it starts where the face does and stops past
    // where it ends.
    let torus = Surface::Torus { frame: a_frame(), major_radius: 5., minor_radius: 1.5, tube_start: 0. };
    let label = [[0.3, 1.2], [-2.9, 2.0]];
    let tube = |s: &Surface| match s {
        Surface::RationalSpline { v_knots, .. } => (v_knots.first().copied().unwrap(), v_knots.last().copied().unwrap()),
        _ => panic!("not a NURBS: {s:?}"),
    };
    let (grid, _) = form::surface(&torus, label).unwrap();
    assert_eq!(tube(&grid), (-2.0, 2.0), "the grid's form is the whole tube");
    let tol = 1e-3;
    let (own, domain) = form::surface_on_own_arcs(&torus, label, tol).unwrap();
    let (v0, v1) = tube(&own);
    assert_eq!((v0, v1), (0.0, 4.0));
    let (label_at, own_at) = (eval::SurfaceEval::new(&torus).unwrap(), eval::SurfaceEval::new(&own).unwrap());
    let u = domain[0][0];
    assert!(own_at.point([u, v0]).unwrap().dist(own_at.point([u, v1]).unwrap()) > 0.1, "the form does not close");
    // Every point of the form is on the torus: (√(x² + y²) − R)² + z² = r² in its frame.
    for i in 0..=8 {
        for j in 0..=12 {
            let uv = [domain[0][0] + (domain[0][1] - domain[0][0]) * i as f64 / 8., v0 + (v1 - v0) * j as f64 / 12.];
            let p = own_at.point(uv).unwrap() - solidcore_record::Vec3::new(1., 2., 3.);
            let off = ((p.x.det_hypot(p.y) - 5.).det_powi(2) + p.z.det_powi(2)).sqrt() - 1.5;
            assert!(off.abs() < 1e-12, "{uv:?}: {off}");
        }
    }
    // Its domain is the face's: the corners land where the label's do, the form past them by the
    // angle the tolerance makes.
    for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let (p, q) = (label_at.point([label[0][a], label[1][b]]).unwrap(), own_at.point([domain[0][a], domain[1][b]]).unwrap());
        assert!(p.dist(q) < 1e-9, "corner {a}{b}: {p:?} vs {q:?}");
    }
    assert!(domain[1][0] > v0 && domain[1][1] < v1, "{domain:?}");
    // A whole turn stays on the grid (periodic), and a plane has no form.
    let (whole, _) = form::surface_on_own_arcs(&torus, [[0.3, 1.2], [-FRAC_PI_2, -FRAC_PI_2 + TAU]], tol).unwrap();
    assert_eq!(tube(&whole), (-1.0, 3.0));
    assert!(form::surface_on_own_arcs(&Surface::Plane { origin: [0.; 3], u_axis: [1., 0., 0.], v_axis: [0., 1., 0.] }, label, tol).is_none());
}

/// The flux of p / 3 out of a tetrahedron is its volume, 1/6, to rounding; a constant added to the
/// field (as about a far origin) adds nothing, however large the faces' shares grow.
#[test]
fn the_flux_of_p_over_3_out_of_a_tetrahedron_is_its_volume() {
    let b = tetra();
    let Shell::Faces { faces, .. } = &b.shells[0] else { panic!("faces") };
    for c in [Vec3::ZERO, Vec3::new(1e3, -2e3, 5e2)] {
        let mut sum = 0.0;
        for of in faces {
            let face = &b.faces[of.face as usize];
            let s = solidcore_ops::eval_surface::ExactSurface::new(&face.surface).unwrap();
            let loops: Vec<Vec<(&Curve2, bool)>> = face
                .loops
                .iter()
                .map(|l| match l {
                    Loop::Edges { edges } => edges.iter().map(|e| (&*e.pcurve, e.forward)).collect(),
                    _ => Vec::new(),
                })
                .collect();
            let flux = crate::face_flux::face_flux(&s, face.domain[1][0], &loops, &|p| (p + c) * (1.0 / 3.0)).unwrap();
            sum += if of.forward { flux } else { -flux };
        }
        assert!((sum - 1.0 / 6.0).abs() < 1e-12 * (1.0 + c.len()), "{c:?}: {sum}");
    }
}

/// A whole turn whose seam lies a rounding short of a quarter line (as a file's seam on its
/// frame's x axis measures, 2π − 2e-12 or −2e-12) has its form from that quarter line: four
/// quarters that end where the seam's second use lies (#12760; from the quarter before, the
/// form ended a quarter short of it and the face's last quarter was off its form).
#[test]
fn a_whole_turn_a_rounding_short_of_a_quarter_line_has_its_form_from_it() {
    let cylinder = Surface::Cylinder { frame: a_frame(), radius: 21.2 };
    let u_knots = |s: &Surface| match s {
        Surface::RationalSpline { u_knots, .. } => (u_knots.first().copied().unwrap(), u_knots.last().copied().unwrap()),
        _ => panic!("not a NURBS: {s:?}"),
    };
    for (start, q) in [(TAU - 2e-12, 4.0), (-2.2e-12, 0.0), (TAU + 2e-12, 4.0)] {
        let (form, domain) = form::surface_within(&cylinder, [[start, start + TAU], [0., 10.]], 2e-5).unwrap();
        assert_eq!(u_knots(&form), (q, q + 4.0), "seam at {start}");
        assert_eq!(domain[0], [q, q + 4.0], "seam at {start}");
    }
}

/// A disc (a plane bounded by a circle) mapped by a scaling and a shear stays a plane bounded by
/// an ellipse: the record is valid and agrees with its topology, the circle's NURBS form mapped
/// with its parameter lies on the ellipse labelling it, and a reflection is left to the kernel.
#[test]
fn a_disc_scaled_and_sheared_is_a_plane_bounded_by_an_ellipse() {
    use solidcore_record::Vec3;
    let disc = one_face(
        Surface::Plane { origin: [1., 2., 3.], u_axis: [1., 0., 0.], v_axis: [0., 1., 0.] },
        [[-3., 3.], [-3., 3.]],
        vec![(Curve::Circle { frame: a_frame(), radius: 2. }, [0., TAU], [0, 0])],
        &[[3., 2., 3.]],
        &[(0, true)],
    );
    check::validate(&disc).unwrap();
    let m = [[2., 0., 0., 0.], [0.7, 3., 0., 0.], [0.3, 0., 0.5, 0.], [4., -1., 2., 1.]];
    let mapped = placement::mapped(&disc, &m).unwrap();
    check::validate(&mapped).unwrap();
    solidcore_ops::record_check::agreement(&mapped).unwrap();
    assert!(matches!(mapped.faces[0].surface, Surface::Plane { .. }));
    let edge = &mapped.edges[0];
    let Curve::Ellipse { frame, radii } = &edge.curve else { panic!("{:?}", edge.curve) };
    let (o, x, y) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
    let form = eval::CurveEval::new(edge.nurbs.as_deref().unwrap()).unwrap();
    for k in 0..12 {
        let t = edge.interval[0] + (edge.interval[1] - edge.interval[0]) * k as f64 / 12.0;
        let d = form.jet(t).unwrap().point - o;
        let on = (d.dot(x) / radii[0]).det_powi(2) + (d.dot(y) / radii[1]).det_powi(2);
        assert!((on - 1.0).abs() < 1e-9 && d.dot(x.cross(y)).abs() < 1e-9, "{t}: {on}");
    }
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    assert!(placement::mapped(&disc, &mirror).is_none());
}

mod native_ray {
    use crate::services::ray::{ClipDepth, Front, Scene};
    use solidcore_record::brep::*;

    type Wire = [[f64; 2]; 4];

    #[test]
    fn viewport_clip_encloses_both_planes_without_admitting_boundary_hits() {
        let orthographic = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let perspective = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 2.0, 1.0], [0.0, 0.0, -2.0, 0.0]];
        for (matrix, origin) in [(orthographic, [0.0, 0.0, -1.0]), (perspective, [0.0; 3])] {
            let clip = ClipDepth::from_projection(matrix, origin, [0.0, 0.0, 1.0]).unwrap();
            let [lo, hi] = clip.range();
            assert!(lo <= 1.0 && hi >= 2.0 && hi - lo < 1.00001);
            assert!(clip.contains([1.1, 1.9]));
            assert!(!clip.contains([1.0, 1.9]));
            assert!(!clip.contains([1.1, 2.0]));
        }
        assert!(ClipDepth::from_projection(orthographic, [1.0, 0.0, -1.0], [0.0, 0.0, 1.0]).is_none());
    }

    fn square(lo: f64, hi: f64) -> Wire {
        [[lo, lo], [hi, lo], [hi, hi], [lo, hi]]
    }

    fn sheets(spec: &[(f64, Wire, Option<Wire>)]) -> Brep {
        let mut record = Brep {
            version: VERSION,
            tolerance: 1e-7,
            regions: vec![Region { shells: (0..spec.len() as u32).collect(), void: false }],
            shells: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
        };
        for (native, &(z, outer, hole)) in spec.iter().enumerate() {
            let loops = std::iter::once(outer)
                .chain(hole.map(|mut points| {
                    points.reverse();
                    points
                }))
                .map(|wire| {
                    let base = record.vertices.len() as u32;
                    record.vertices.extend(wire.map(|[x, y]| Vertex { point: [x, y, z], tolerance: 1e-7 }));
                    let edges = (0..4)
                        .map(|i| {
                            let next = (i + 1) % 4;
                            let [[ax, ay], [bx, by]] = [wire[i], wire[next]];
                            let index = record.edges.len() as u32;
                            record.edges.push(Edge {
                                curve: Curve::Line { start: [ax, ay, z], end: [bx, by, z] },
                                nurbs: None,
                                interval: [0.0, 1.0],
                                vertices: [base + i as u32, base + next as u32],
                                tolerance: 1e-7,
                                uses: Vec::new(),
                            });
                            OrientedEdge {
                                edge: index,
                                forward: true,
                                pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![wire[i], wire[next]] }.into(),
                            }
                        })
                        .collect();
                    Loop::Edges { edges }
                })
                .collect();
            record.faces.push(Face {
                surface: Surface::Plane { origin: [0.0, 0.0, z], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
                nurbs: None,
                domain: [[outer[0][0], outer[2][0]], [outer[0][1], outer[2][1]]],
                loops,
            });
            record.shells.push(Shell::Faces { faces: vec![OrientedFace { face: native as u32, forward: true }], wires: Vec::new() });
        }
        let canonical = record.canonical().unwrap();
        assert_eq!(canonical.faces, (0..spec.len() as u32).collect::<Vec<_>>());
        canonical.brep
    }

    #[test]
    fn trim_hole_reveals_a_rear_owner_and_context_keeps_its_own_trim() {
        let outer = square(-2.0, 2.0);
        let hole = Some(square(-0.5, 0.5));
        let record = sheets(&[(1.0, outer, hole), (2.0, outer, None)]);
        let scene = Scene::prepare(&record, &[Some(55), Some(7)], &[], &mut 2_000_000).unwrap();
        assert!(matches!(scene.front([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap(), Front::Hit { owner: 7, .. }));
        assert!(matches!(scene.front([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap(), Front::Hit { owner: 55, .. }));
        let rear = sheets(&[(2.0, outer, None)]);
        let context = sheets(&[(1.0, outer, hole)]);
        let scene = Scene::prepare(&rear, &[Some(7)], &[&context], &mut 2_000_000).unwrap();
        assert!(matches!(scene.front([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap(), Front::Hit { owner: 7, .. }));
        assert!(matches!(scene.front([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap(), Front::Occluded { .. }));
    }

    #[test]
    fn context_cylinder_only_blocks_rays_that_enter_its_bounds() {
        let rear = sheets(&[(3.0, square(-4.0, 4.0), None)]);
        let mut context = sheets(&[(1.0, square(-2.0, 2.0), None)]);
        context.faces[0].surface =
            Surface::Cylinder { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 1.0 };
        let scene = Scene::prepare(&rear, &[Some(7)], &[&context], &mut 2_000_000).unwrap();
        let hit = |x| scene.front([x, 0.3, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap();
        assert!(matches!(hit(2.5), Front::Hit { owner: 7, .. }));
        assert_eq!(hit(0.5), Front::Unresolved);
    }

    #[test]
    fn a_procedural_blend_net_cannot_clear_a_rear_owner() {
        use solidcore_record::brep::blend::{
            BlendDefinition, BlendDefinitionRecord, NurbsCurveRecord, NurbsSurfaceRecord, ParameterMapRecord, RadiusRecord, SupportKindRecord,
            SupportRecord,
        };
        let rear = sheets(&[(2.0, square(-2.0, 2.0), None)]);
        let mut context = sheets(&[(1.0, square(0.0, 1.0), None)]);
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let support = |vertical| SupportRecord::Nurbs {
            kind: SupportKindRecord::Plane,
            revolution: None,
            plane: None,
            form: NurbsSurfaceRecord {
                u_degree: 1,
                v_degree: 1,
                u_count: 2,
                v_count: 2,
                u_knots: knots.clone(),
                v_knots: knots.clone(),
                points: [0.0, 1.0].into_iter().flat_map(|x| [0.0, 1.0].map(|v| if vertical { [x, 0.0, 1.0 + v] } else { [x, v, 1.0] })).collect(),
                weights: None,
            },
        };
        let line = |points, dim| NurbsCurveRecord { dim, points_3d: dim == 3, degree: 1, knots: knots.clone(), points, weights: None };
        context.faces[0].surface = Surface::Blend {
            definition: Box::new(BlendDefinition::Procedural(Box::new(BlendDefinitionRecord {
                supports: [support(false), support(true)],
                sides: [1.0, -1.0],
                radius: RadiusRecord::Constant { offsets: [0.2, 0.2] },
                order: 1,
                thumbweight: 0.0,
                leader: line(vec![[0.0, 0.2, 1.2], [1.0, 0.2, 1.2]], 3),
                seeds: [line(vec![[0.0, 0.2, 0.0], [1.0, 0.2, 0.0]], 2), line(vec![[0.0, 0.2, 0.0], [1.0, 0.2, 0.0]], 2)],
                bound: 0.2,
                map: ParameterMapRecord { a: [0.0; 2], b: [1.0; 2], swapped: false },
                chamfer: None,
            }))),
        };
        context.faces[0].nurbs = Some(
            (Surface::Spline {
                u_knots: knots.clone(),
                v_knots: knots,
                points: vec![vec![[0.0, 0.0, 1.0], [0.0, 1.0, 1.0]], vec![[1.0, 0.0, 1.0], [1.0, 1.0, 1.0]]],
            })
            .into(),
        );
        let scene = Scene::prepare(&rear, &[Some(7)], &[&context], &mut 2_000_000).unwrap();
        assert_eq!(scene.front([-0.1, 0.4, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap(), Front::Unresolved);
    }

    #[test]
    fn planar_trim_joins_block_only_with_qualified_native_vertex_closure() {
        let rear = sheets(&[(2.0, square(-2.0, 2.0), None)]);
        let exact = sheets(&[(1.0, square(-1.0, 1.0), None)]);
        let shifted = |displacement: f64| {
            let mut context = exact.clone();
            let Loop::Edges { edges } = &mut context.faces[0].loops[0] else { return None };
            let Curve2::Spline { points, .. } = &mut *edges[0].pcurve else { return None };
            let original = points[0];
            points[0][0] -= original[0].signum() * displacement;
            Some((context, original))
        };
        let query = |context: &Brep, [x, y]: [f64; 2]| {
            let scene = Scene::prepare(&rear, &[Some(7)], &[context], &mut 2_000_000).unwrap();
            scene.front([x, y, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap()
        };
        let (small, original) = shifted(1e-8).unwrap();
        let near_join = original.map(|x| x - x.signum() * 1e-7);
        assert!(matches!(query(&exact, near_join), Front::Occluded { .. }));
        assert!(matches!(query(&small, [0.3, 0.4]), Front::Occluded { depth } if depth[0] <= 1.0 && depth[1] >= 1.0));
        assert_eq!(query(&small, near_join), Front::Unresolved);
        assert_eq!(query(&shifted(1e-2).unwrap().0, [0.3, 0.4]), Front::Unresolved);
    }

    #[test]
    fn curved_side_join_proves_the_front_owner_but_keeps_the_native_tolerance_band() {
        let rear = sheets(&[(2.0, square(-2.0, 2.0), None)]);
        let mut exact = sheets(&[(1.0, square(0.0, 1.0), None)]);
        let lift = |x, y| [x, y, 1.0 + x * y * 0.25];
        exact.faces[0].surface = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: [0.0, 1.0].map(|u| [0.0, 1.0].map(|v| lift(u, v)).to_vec()).to_vec(),
        };
        for vertex in &mut exact.vertices {
            vertex.point = lift(vertex.point[0], vertex.point[1]);
        }
        for edge in &mut exact.edges {
            let [start, end] = edge.vertices.map(|vertex| exact.vertices[vertex as usize].point);
            edge.curve = Curve::Line { start, end };
        }
        let shifted = |x, y| {
            let mut result = exact.clone();
            let Loop::Edges { edges } = &mut result.faces[0].loops[0] else { panic!("one edge loop") };
            let Curve2::Spline { points, .. } = &mut *edges[0].pcurve else { panic!("a linear pcurve") };
            assert_eq!(points[0], [0.0, 0.0]);
            points[0] = [x, y];
            result
        };
        let query = |context: &Brep, [x, y]: [f64; 2]| {
            let scene = Scene::prepare(&rear, &[Some(7)], &[context], &mut 2_000_000).unwrap();
            scene.front([x, y, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap()
        };
        let rounded = shifted(2.0 * f64::EPSILON, 0.0);
        let depth = lift(0.3, 0.4)[2];
        assert!(matches!(query(&rounded, [0.3, 0.4]), Front::Occluded { depth: [lo, hi] } if lo <= depth && depth <= hi));
        assert!(matches!(query(&rounded, [1.3, 0.4]), Front::Hit { owner: 7, .. }));
        assert!(matches!(query(&exact, [1e-7, 1e-7]), Front::Occluded { .. }));
        assert_eq!(query(&rounded, [1e-7, 1e-7]), Front::Unresolved);
        let rounded_corner = shifted(2.0 * f64::EPSILON, f64::EPSILON);
        assert!(matches!(query(&rounded_corner, [0.3, 0.4]), Front::Occluded { depth: [lo, hi] } if lo <= depth && depth <= hi));
        assert_eq!(query(&rounded_corner, [1e-7, 1e-7]), Front::Unresolved);
        let mut false_corner = rounded_corner;
        false_corner.vertices[0].point[2] += 1e-2;
        assert_eq!(query(&false_corner, [0.3, 0.4]), Front::Unresolved);
        assert_eq!(query(&shifted(1e-2, 0.0), [0.3, 0.4]), Front::Unresolved);
        assert_eq!(query(&shifted(1e-10, 1e-10), [0.3, 0.4]), Front::Unresolved);
    }

    #[test]
    fn nearer_unresolved_face_blocks_a_different_owner() {
        let record = sheets(&[(1.0, square(0.0, 1.0), None), (2.0, square(-2.0, 2.0), None)]);
        let query = |owners| {
            let scene = Scene::prepare(&record, owners, &[], &mut 2_000_000).unwrap();
            scene.front([0.0, 0.25, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap()
        };
        assert_eq!(query(&[Some(1), Some(2)]), Front::Unresolved);
        assert!(matches!(query(&[Some(2), Some(2)]), Front::Hit { owner: 2, depth: [lo, hi] } if lo <= 1.0 && hi >= 2.0));
        assert!(matches!(query(&[None, Some(2)]), Front::Unresolved));
    }

    #[test]
    fn overlapping_depth_intervals_cannot_choose_a_different_owner() {
        let outer = square(-2.0, 2.0);
        let record = sheets(&[(2.0, outer, None), (2.0_f64.next_up(), outer, None)]);
        let query = |owners| {
            let scene = Scene::prepare(&record, owners, &[], &mut 2_000_000).unwrap();
            scene.front([0.0, 0.25, -1.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap()
        };
        assert_eq!(query(&[Some(1), Some(2)]), Front::Unresolved);
        assert!(matches!(query(&[Some(1), Some(1)]), Front::Hit { owner: 1, .. }));
    }

    #[test]
    fn reusable_scene_owns_its_exact_records_and_preserves_depth_order() {
        use std::sync::Arc;
        let edited = Arc::new(sheets(&[(2.0, square(-2.0, 2.0), None)]));
        let context = Arc::new(sheets(&[(1.0, square(-0.5, 0.5), None)]));
        let weak = Arc::downgrade(&context);
        let scene = Scene::prepare(edited, &[Some(7)], &[context], &mut 2_000_000).unwrap();
        assert!(weak.upgrade().is_some());
        let front = |x| scene.front([x, 0.25, 0.0], [0.0, 0.0, 1.0], [0.0, 10.0], &mut 2_000_000).unwrap();
        assert!(matches!(front(0.0), Front::Occluded { .. }));
        assert!(matches!(front(1.0), Front::Hit { owner: 7, .. }));
        drop(scene);
        assert!(weak.upgrade().is_none());
    }
}

/// A plane given by points keeps its UV coordinates and remains importable after successive
/// rigid turns, just as a plane given by axes does. Its conic frame stays unit and square too.
#[test]
fn a_plane_through_points_stays_importable_after_successive_rigid_turns() {
    let mut disc = one_face(
        Surface::PlaneThrough { origin: [1., 2., 3.], u_point: [2., 2., 3.], v_point: [1., 3., 3.] },
        [[-3., 3.], [-3., 3.]],
        vec![(Curve::Circle { frame: a_frame(), radius: 2. }, [0., TAU], [0, 0])],
        &[[3., 2., 3.]],
        &[(0, true)],
    );
    let tilt = solidcore_ops::affine::rotation([0.; 3], [1., 0., 0.], 1.5e-6).unwrap();
    disc = placement::moved(&disc, &placement::Rigid::of_matrix(&tilt).unwrap()).unwrap();
    let step = solidcore_ops::affine::rotation([0.; 3], [0., 0., 1.], 1_f64.to_radians()).unwrap();
    let step = placement::Rigid::of_matrix(&step).unwrap();
    for deg in 1..=80 {
        disc = placement::moved(&disc, &step).unwrap();
        assert!(solidcore_ops::Body::from_record(&disc, true).is_ok(), "{deg} degrees");
        assert_eq!(disc.faces[0].domain, [[-3., 3.], [-3., 3.]]);
    }
}

/// Aligning a coaxial cone or cylinder to another frame turns its x axis onto that frame's
/// quarter grid (even when their axes are anti-parallel) while leaving the 3D surface and its
/// natural normal unchanged; non-coaxial or planar surfaces return `None`.
#[test]
fn aligned_to_frame_turns_coaxial_surfaces_onto_one_quarter_grid() {
    use solidcore_record::Vec3;
    let ref_frame = Frame { origin: [0., 0., 0.], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] };
    // Cone turned 100° about Z with anti-parallel axis (-Z) — as a cone roll's rim wall has.
    let a = 100_f64.to_radians();
    let (s, c) = a.det_sin_cos();
    let x = [c, s, 0.];
    let y = [s, -c, 0.]; // (-Z) × x
    let rim = Surface::Cone { frame: Frame { origin: [0., 0., 40.], x_axis: x, y_axis: y }, radius_at_origin: 30., half_angle: 0.6 };
    let aligned = form::aligned_to_frame(&rim, &ref_frame, 1e-6).expect("coaxial cone aligns");
    let got_frame = form::frame_of(&aligned).unwrap();
    assert!((Vec3::from(got_frame.x_axis) - Vec3::X).len() < 1e-12, "{:?}", got_frame.x_axis);
    assert!((Vec3::from(got_frame.y_axis) - Vec3::new(0., -1., 0.)).len() < 1e-12, "{:?}", got_frame.y_axis);
    // The 3D point and natural normal at the same physical azimuth match.
    let e_old = eval::SurfaceEval::new(&rim).unwrap();
    let e_new = eval::SurfaceEval::new(&aligned).unwrap();
    let (p_old, su_old, sv_old) = e_old.derivs(0.3, 1.5).unwrap();
    let (p_new, su_new, sv_new) = e_new.derivs(0.3 - a, 1.5).unwrap();
    assert!(p_old.dist(p_new) < 1e-12, "{p_old:?} vs {p_new:?}");
    let n_old = su_old.cross(sv_old).normalized().unwrap();
    let n_new = su_new.cross(sv_new).normalized().unwrap();
    assert!(n_old.dist(n_new) < 1e-12, "{n_old:?} vs {n_new:?}");

    // Off-axis and planar surfaces are not aligned.
    let shifted = Surface::Cylinder { frame: Frame { origin: [1., 0., 0.], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] }, radius: 5. };
    assert!(form::aligned_to_frame(&shifted, &ref_frame, 1e-6).is_none());
    let plane = Surface::Plane { origin: [0.; 3], u_axis: [1., 0., 0.], v_axis: [0., 1., 0.] };
    assert!(form::aligned_to_frame(&plane, &ref_frame, 1e-6).is_none());
}

/// A cylinder written as a revolution of a line parallel to its axis is curved: not a sketch plane.
#[test]
fn a_curved_revolution_face_is_not_a_sketch_plane() {
    let identity = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let mut b = tube();
    b.faces[0].surface = Surface::PlacedRevolution {
        profile: Box::new(Curve::Line { start: [2., 0., 0.], end: [2., 0., 1.] }),
        origin: [1., 2., 3.],
        axis: [0., 0., 1.],
        matrix: identity,
        forward: true,
    };
    b.faces[0].nurbs = None;
    on_forms(&mut b);
    let body = crate::Body::from_record(b).expect("a cylinder written as a revolution is a valid record");
    assert!(body.ops_body().is_some(), "the kernel decides the record, so NotFlat is an answer");
    assert_eq!(body.sketch_plane_of_face(0), crate::SketchPlane::NotFlat);
}

/// A disc written as a revolution about its axis, in both senses of `forward`. The picker's
/// normal is the kernel's own oriented normal for the face, `forward` turns it over, and one
/// sense is the disc's plane's normal: the convention, not a guessed direction.
#[test]
fn a_disc_written_as_a_flat_revolution_takes_its_sense_from_forward() {
    use solidcore_record::Vec3;
    let identity = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let disc = |surface| {
        one_face(
            surface,
            [[-3., 3.], [-3., 3.]],
            vec![(Curve::Circle { frame: a_frame(), radius: 2. }, [0., TAU], [0, 0])],
            &[[3., 2., 3.]],
            &[(0, true)],
        )
    };
    let plane = crate::Body::from_record(disc(Surface::Plane { origin: [1., 2., 3.], u_axis: [1., 0., 0.], v_axis: [0., 1., 0.] })).unwrap();
    let want = plane.planar_face(0).expect("the disc is a plane").normal();
    let revolved = |forward| {
        crate::Body::from_record(disc(Surface::PlacedRevolution {
            profile: Box::new(Curve::Line { start: [1., 2., 3.], end: [3., 2., 3.] }),
            origin: [1., 2., 3.],
            axis: [0., 0., 1.],
            matrix: identity,
            forward,
        }))
        .expect("a disc written as a revolution is a valid record")
    };
    let mut normals = Vec::new();
    for body in [revolved(true), revolved(false)] {
        assert!(body.ops_body().is_some(), "the kernel decides the record");
        let crate::SketchPlane::Flat(got) = body.sketch_plane_of_face(0) else { panic!("a flat revolution") };
        let form = body.ops_body().expect("the kernel decides the record");
        let (ops, order) = &*form;
        let oriented = Vec3::from(ops.face_plane_normal(order, 0).unwrap().unwrap().value);
        assert!(got.normal().dot(oriented) > 1. - 1e-9, "the picker's normal is the oriented one: {:?} vs {oriented:?}", got.normal());
        assert!((got.origin.z - 3.).abs() < 1e-9, "the origin is on the disc's plane: {:?}", got.origin);
        normals.push(got.normal());
    }
    assert!(normals[0].dot(normals[1]) < -1. + 1e-9, "forward turns the normal over: {normals:?}");
    assert!(normals.iter().any(|n| n.dot(want) > 1. - 1e-9), "one sense is the plane's normal {want:?}: {normals:?}");
}

/// A clamped spline of `n` controls and degree `p` on a circle of radius 10 in z = 0, knots 0, 1,
/// 2... to `n - p`, its domain `[0, n - p]`.
fn big_circle_spline(n: usize, p: usize) -> Curve {
    let mut knots = vec![0.0; p + 1];
    knots.extend((1..n - p).map(|i| i as f64));
    knots.extend(std::iter::repeat_n((n - p) as f64, p + 1));
    let points = (0..n)
        .map(|i| {
            let t = TAU * (i as f64) / (n as f64);
            [10.0 * t.det_cos(), 10.0 * t.det_sin(), 0.0]
        })
        .collect();
    Curve::Spline { knots, points }
}

/// A record with no faces whose edges are the given curves over the given intervals, each with
/// its own two vertices at the curve's ends: all the edge reading in a plane looks at.
fn edges_only(edges: &[(Curve, [f64; 2])]) -> crate::Body {
    let mut record = crate::body::empty_record();
    for (curve, interval) in edges {
        let evaluator = eval::CurveEval::new(curve).unwrap();
        let first = record.vertices.len() as u32;
        for t in interval {
            let p = evaluator.point(*t).unwrap();
            record.vertices.push(Vertex { point: [p.x, p.y, p.z], tolerance: 1e-6 });
        }
        record.edges.push(Edge {
            curve: curve.clone(),
            nurbs: None,
            interval: *interval,
            vertices: [first, first + 1],
            tolerance: 1e-6,
            uses: Vec::new(),
        });
    }
    crate::Body::bare(record, None)
}

/// Like [`edges_only`], when many edges share one big curve: builds the curve evaluator once
/// instead of once per edge.
fn edges_only_shared(shared: &Curve, intervals: &[[f64; 2]], extra: &[(Curve, [f64; 2])]) -> crate::Body {
    let mut record = crate::body::empty_record();
    let shared_eval = eval::CurveEval::new(shared).unwrap();
    for interval in intervals {
        let first = record.vertices.len() as u32;
        for t in interval {
            let p = shared_eval.point(*t).unwrap();
            record.vertices.push(Vertex { point: [p.x, p.y, p.z], tolerance: 1e-6 });
        }
        record.edges.push(Edge {
            curve: shared.clone(),
            nurbs: None,
            interval: *interval,
            vertices: [first, first + 1],
            tolerance: 1e-6,
            uses: Vec::new(),
        });
    }
    for (curve, interval) in extra {
        let evaluator = eval::CurveEval::new(curve).unwrap();
        let first = record.vertices.len() as u32;
        for t in interval {
            let p = evaluator.point(*t).unwrap();
            record.vertices.push(Vertex { point: [p.x, p.y, p.z], tolerance: 1e-6 });
        }
        record.edges.push(Edge {
            curve: curve.clone(),
            nurbs: None,
            interval: *interval,
            vertices: [first, first + 1],
            tolerance: 1e-6,
            uses: Vec::new(),
        });
    }
    crate::Body::bare(record, None)
}

/// Many edges of one body that share one 131072-control curve, each on a part of it, spend one
/// budget between them, in the order given: `Body::planar_edges` reads, for each, whether it
/// is parallel to the view and then its pieces, two reads of the net, each costing `n (p + 1) 2`
/// units to cut, from the `NET_WORK` units of the body. So `NET_WORK / unit` reads (111 at degree 3,
/// 26 at degree 16: 117301504 / 1048576 and 117301504 / 4456448, rounded down) are made, `reads / 2`
/// edges whole, and the rest (and the edge whose second read finds the budget spent) are `None`;
/// ordinary edges of the body, a line and a spline of 50 controls, are read after them all the same,
/// and read alone a single big edge is read.
#[test]
fn edges_sharing_one_big_spline_are_read_from_one_budget() {
    let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let n = 131_072;
    std::thread::scope(|scope| {
        let handles: Vec<_> = [(3usize, 40usize), (16, 9)]
            .into_iter()
            .map(|(p, reads)| {
                scope.spawn(move || {
                    let unit = n * (p + 1) * 2;
                    assert_eq!(solidcore_ops::spline_projection::NET_WORK / unit, reads, "degree {p}");
                    let big = big_circle_spline(n, p);
                    let domain = (n - p) as f64;
                    let intervals: Vec<[f64; 2]> = (0..300u32)
                        .map(|i| {
                            let from = 0.3 * domain + f64::from(i % 7);
                            [from, from + 0.4 * domain]
                        })
                        .collect();
                    let extra =
                        [(Curve::Line { start: [0.0, 0.0, 0.0], end: [1.0, 0.0, 0.0] }, [0.0, 1.0]), (big_circle_spline(50, 3), [10.0, 30.0])];
                    let body = edges_only_shared(&big, &intervals, &extra);
                    let all: Vec<usize> = (0..intervals.len() + extra.len()).collect();
                    let read = body.planar_edges(&plane, &all);
                    let big_read: Vec<bool> = read.iter().take(300).map(Option::is_some).collect();
                    assert_eq!(big_read.iter().filter(|r| **r).count(), reads / 2, "degree {p}: big edges read");
                    assert!(big_read.iter().take(reads / 2).all(|r| *r), "degree {p}: the first edges are the ones read");
                    assert!(read[300].is_some(), "degree {p}: the line is read");
                    assert!(read[301].is_some(), "degree {p}: the small spline is read");
                    // The same edge alone, from a budget of its own, is read.
                    assert!(body.planar_edges(&plane, &[0])[0].is_some(), "degree {p}: one big edge alone");
                    // A caller that has no budget to share reads no big net, and the rest as before.
                    let none = body.planar_edges_within(&plane, &all, &mut 0);
                    assert!(none.iter().take(300).all(Option::is_none), "degree {p}: no budget");
                    assert!(none[300].is_some() && none[301].is_some(), "degree {p}: ordinary edges need none");
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The reading of whole edges and of parts of curves for a sketch, each stretch of an outline
/// one of them, takes its big nets from the one budget it is given: a part costs one read of the
/// net (`n (p + 1) 2` units), an edge two (is it parallel, then its pieces), and the plain forms,
/// with no budget, read no big net. A budget spent leaves the rest `None` (or an edge refused),
/// which the sketch's outline takes as an edge it cannot read exactly.
#[test]
fn parts_of_one_big_spline_draw_on_the_budget_they_are_given() {
    let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let (n, p) = (131_072usize, 3usize);
    let unit = n * (p + 1) * 2;
    let reads = solidcore_ops::spline_projection::NET_WORK / unit;
    assert_eq!(reads, 40);
    let big = big_circle_spline(n, p);
    let domain = (n - p) as f64;
    let part = |i: u32| {
        let from = 0.3 * domain + f64::from(i % 7);
        [from, from + 0.4 * domain]
    };
    let evaluator = eval::CurveEval::new(&big).unwrap();
    let at = |t: f64| evaluator.point(t).unwrap();
    let tol = 1e-3;
    let mut nets = solidcore_ops::spline_projection::NET_WORK;
    let done = (0..300u32)
        .filter(|i| {
            let range = part(*i);
            let ends = [at(range[0]), at(range[1])];
            crate::backend::Solidcore.project_curve_within(&big, range, true, ends, &plane, tol, &mut 262_144, &mut nets).is_some()
        })
        .count();
    assert_eq!(done, reads, "parts read");
    assert_eq!(nets, solidcore_ops::spline_projection::NET_WORK - reads * unit, "the budget left");
    let range = part(0);
    let ends = [at(range[0]), at(range[1])];
    assert!(crate::backend::Solidcore.project_curve(&big, range, true, ends, &plane, tol, &mut 262_144).is_none(), "no budget, no big net");
}

/// The whole edges of one big net: see [`parts_of_one_big_spline_draw_on_the_budget_they_are_given`].
#[test]
fn edges_of_one_big_spline_draw_on_the_budget_they_are_given() {
    let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let (n, p) = (5_000usize, 3usize);
    let unit = n * (p + 1) * 2;
    let big = big_circle_spline(n, p);
    let domain = (n - p) as f64;
    let part = |i: u32| {
        let from = 0.3 * domain + f64::from(i % 7);
        [from, from + 0.4 * domain]
    };
    let edges: Vec<(Curve, [f64; 2])> = (0..12u32).map(|i| (big.clone(), part(i))).collect();
    let body = edges_only(&edges);
    // A budget of two reads of the net and of the merge of the first edge's spline is one whole
    // edge (is it parallel, then its pieces, then the merge). The first edge is the interval
    // 1499.1 to 3497.9 of the integer knots, so 1998 interior knots (1500 to 3497), each once, a
    // spline of 1998 + 4 controls: the merge is 1998 * 2002 = 3999996 visits of one unit. The 11
    // edges after it find nothing left. (A budget of the whole `NET_WORK` would read many more,
    // each fitted to a circle after: the same count, slower.)
    let merge = 1998 * (1998 + p + 1);
    assert_eq!(merge, 3_999_996);
    let mut nets = 2 * unit + merge;
    let whole = (0..edges.len()).filter(|e| matches!(body.projected_edge_within(&plane, *e, 200_000, 1e6, &mut nets), Ok(Some(_)))).count();
    assert_eq!(whole, 1, "edges read");
    assert!(nets < unit, "the budget is spent: {nets}");
    // One unit short of the merge, the first edge is still read (as many pieces as it was read,
    // not refused): the two reads are paid, the merge is not, and its units stay in the budget.
    let mut nets = 2 * unit + merge - 1;
    assert!(matches!(body.projected_edge_within(&plane, 0, 200_000, 1e6, &mut nets), Ok(Some(_))));
    assert_eq!(nets, merge - 1, "the merge was not paid, so nothing of it was taken");
    assert!(matches!(body.projected_edge(&plane, 0, 200_000, 1e6), Ok(None) | Err(_)), "an edge with no budget reads no big net");
}

/// One whole edge of a big net costs about `n^2` after it is read, so an edge past the bound
/// (9500 controls) or past degree 9 is refused at once, by count, before any work.
/// Nets of 4096 controls or fewer, all the reader took before, are untouched. A net at the
/// bound is read for a part whose merge the body's budget pays for (1500 knots here, 2.3 million
/// units of the 42 million); the budget's whole is shown in
/// [`many_whole_edges_of_a_big_net_pay_for_the_merge_from_one_budget`].
#[test]
fn a_whole_edge_of_a_huge_net_is_refused_before_the_work() {
    let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let refused = |n: usize, p: usize| {
        let big = big_circle_spline(n, p);
        let domain = (n - p) as f64;
        let body = edges_only(&[(big, [0.3 * domain, 0.7 * domain])]);
        let start = std::time::Instant::now();
        let mut nets = solidcore_ops::spline_projection::NET_WORK;
        let r = body.projected_edge_within(&plane, 0, 200_000, 1e6, &mut nets);
        (r, start.elapsed())
    };
    let (r, took) = refused(65_536, 16);
    assert!(r.is_err(), "degree 16 over 4096 controls is refused");
    assert!(took.as_secs_f64() < 1.0, "refused at once, took {took:?}");
    let (r, took) = refused(131_072, 3);
    assert!(r.is_err(), "131072 controls cost too much for one edge");
    assert!(took.as_secs_f64() < 1.0, "refused at once, took {took:?}");
    let (r, _) = refused(9_501, 3);
    assert!(r.is_err(), "one control over the bound is refused");
    let body = edges_only(&[(big_circle_spline(9_500, 3), [1000.5, 2500.5])]);
    let r = body.projected_edge_within(&plane, 0, 200_000, 1e6, &mut solidcore_ops::spline_projection::NET_WORK.clone());
    assert!(matches!(r, Ok(Some(_))), "the bound itself is read: {r:?}");
    let (r, _) = refused(4_096, 3);
    assert!(matches!(r, Ok(Some(_))), "4096 controls, as the reader always took, is read: {r:?}");
}

/// A part of a big net read for a sketch's outline (a stretch) is classified with the same merge
/// as a whole edge, and pays for it from the same budget: `1 * k n` units for the part's `k`
/// distinct interior knots on `n` controls. The net is 5000 controls of degree 3 (integer knots,
/// the domain 0 to 4997); the part 1499.1 to 3497.9 has the integers 1500 to 3497 inside, 1998
/// of them each once, so it is a spline of 1998 + 4 = 2002 controls and the merge is
/// 1998 * 2002 = 3999996 units. A budget that cannot pay it classifies the part as it was read,
/// to the same geometry, and takes nothing. Nets of 4096 controls or fewer are never charged.
#[test]
fn a_stretch_of_a_big_net_pays_its_merge_from_the_shared_budget() {
    let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let big = big_circle_spline(5_000, 3);
    let evaluator = eval::CurveEval::new(&big).unwrap();
    let range = [1499.1, 3497.9];
    let ends = [evaluator.point(range[0]).unwrap(), evaluator.point(range[1]).unwrap()];
    let mut nets = solidcore_ops::spline_projection::NET_WORK;
    let pieces = crate::backend::Solidcore.project_curve_within(&big, range, true, ends, &plane, 1e-3, &mut 262_144, &mut nets).unwrap();
    let read_only = nets;
    assert_eq!(read_only, solidcore_ops::spline_projection::NET_WORK - 5_000 * 4 * 2, "one read of the net");
    let (paid, paid_nets, unmerged, short, plain) = std::thread::scope(|scope| {
        let h_paid = scope.spawn(|| {
            let mut n = read_only;
            let r = crate::backend::Solidcore.classify_pieces_within(&plane, &pieces, 200_000, 1e6, &mut n).unwrap();
            (r, n)
        });
        let h_unmerged = scope.spawn(|| {
            let mut short = 3_999_995;
            let r = crate::backend::Solidcore.classify_pieces_within(&plane, &pieces, 200_000, 1e6, &mut short).unwrap();
            (r, short)
        });
        let plain = crate::backend::Solidcore.classify_pieces(&plane, &pieces, 200_000, 1e6).unwrap();
        let (paid, paid_nets) = h_paid.join().unwrap();
        let (unmerged, short) = h_unmerged.join().unwrap();
        (paid, paid_nets, unmerged, short, plain)
    });
    assert_eq!(paid_nets, read_only - 3_999_996, "the merge's units");
    // A budget one unit short classifies it unmerged and takes nothing.
    assert_eq!(short, 3_999_995);
    // The part as it was read is the 1998 + 4 = 2002 controls counted above; the merge, which
    // is what the budget pays for, takes knots from it (it may not add any).
    let controls = |all: &[solidcore_record::projection::Projection]| -> usize {
        all.iter()
            .map(|p| match p {
                solidcore_record::projection::Projection::Spline { spline, .. } => spline.points.len(),
                _ => 0,
            })
            .sum()
    };
    assert_eq!(controls(&unmerged), 2_002, "unmerged is the part as it was read");
    assert!(controls(&paid) < 2_002, "the paid merge takes knots out: {}", controls(&paid));
    // The plain form has no budget: it merges, as the paid form does.
    assert_eq!(format!("{plain:?}"), format!("{paid:?}"));
}

/// The merge after a whole edge is read is quadratic (every distinct interior knot is offered
/// to a removal that works through the net), so it is paid from the body's budget, one unit for
/// each of its `k n` control visits, and a merge the budget cannot pay is not made: the edge is
/// read as the spline it was, never refused.
///
/// The net is 9500 controls of degree 3 with knots at the integers, so the domain is 0 to 9497.
/// An edge over 1000.5 to 2500.5 has the integers 1001 to 2500 strictly inside: 1500 distinct
/// interior knots, each once, so the part is a spline of 1500 + 3 + 1 = 1504 controls. One such
/// edge is charged
/// * two reads of the net, each `n (p + 1) 2 = 9500 * 4 * 2 = 76000` units, 152000 (is it
///   parallel to the view, then its pieces), and
/// * the merge, `1500 * 1504 = 2256000` units,
///
/// 2408000 in all. `NET_WORK` is 17301504 (the reads of the largest legal net, twice) plus
/// 25000000 (5000 * 5000 visits): 42301504 units, which is 17 edges (40936000) and 1365504 left
/// over. The 18th edge pays its two reads (152000, 1213504 left), finds the merge dearer than
/// what is left, and is read unmerged: the budget stays at 1213504.
///
/// The whole domain is 9496 interior knots on 9500 controls, `9496 * 9500 = 90212000` units,
/// more than the whole budget: it is read, whole, unmerged, for its two reads only.
#[test]
fn many_whole_edges_of_a_big_net_pay_for_the_merge_from_one_budget() {
    let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let (n, p) = (9_500usize, 3usize);
    let big = big_circle_spline(n, p);
    let part = [1000.5, 2500.5];
    let reads = 2 * (n * (p + 1) * 2);
    let merge = 1500 * (1500 + p + 1);
    let per_edge = reads + merge;
    assert_eq!((reads, merge, per_edge), (152_000, 2_256_000, 2_408_000));
    assert_eq!(solidcore_ops::spline_projection::NET_WORK, 17_301_504 + 5_000 * 5_000);
    assert_eq!(solidcore_ops::spline_projection::NET_WORK / per_edge, 17);
    let edges: Vec<(Curve, [f64; 2])> = (0..18).map(|_| (big.clone(), part)).collect();
    let body = edges_only(&edges);
    // One edge's units read one edge and are spent exactly.
    let mut nets = per_edge;
    assert!(matches!(body.projected_edge_within(&plane, 0, 200_000, 1e6, &mut nets), Ok(Some(_))));
    assert_eq!(nets, 0, "one edge costs {per_edge}");
    // One unit short of an edge reads it too, unmerged: the merge's units are not taken.
    let mut nets = per_edge - 1;
    assert!(matches!(body.projected_edge_within(&plane, 0, 200_000, 1e6, &mut nets), Ok(Some(_))));
    assert_eq!(nets, merge - 1);
    // A whole body's budget pays 17 merges, then reads the 18th without one.
    let mut nets = solidcore_ops::spline_projection::NET_WORK;
    let read: Vec<bool> = (0..edges.len()).map(|e| matches!(body.projected_edge_within(&plane, e, 200_000, 1e6, &mut nets), Ok(Some(_)))).collect();
    assert!(read.iter().all(|r| *r), "every edge is read: {read:?}");
    assert_eq!(nets, 1_213_504);
    // The whole domain is dearer than the whole budget to merge: read, unmerged.
    let whole = edges_only(&[(big_circle_spline(n, p), [0.0, (n - p) as f64])]);
    let mut nets = solidcore_ops::spline_projection::NET_WORK;
    assert!(matches!(whole.projected_edge_within(&plane, 0, 200_000, 1e6, &mut nets), Ok(Some(_))));
    assert_eq!(nets, solidcore_ops::spline_projection::NET_WORK - reads);
}

/// geom's B-spline segments ([`solidcraft_geom::bspline::segment`]) with the kernel's curve
/// evaluator as the oracle.
mod segments {
    use solidcore_record::Vec3;
    use solidcore_record::brep::Curve;
    use solidcraft_geom::bspline::{self, HPoint};
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel_services::brep::eval::CurveEval;

    /// A small deterministic generator for test data.
    struct Lcg(u64);
    impl Lcg {
        fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    const KNOTS: [f64; 12] = [0.0, 0.0, 0.0, 0.0, 0.3, 0.3, 0.5, 0.9, 1.0, 1.0, 1.0, 1.0];

    fn samples() -> Vec<f64> {
        (0..=200).map(|k| k as f64 / 200.0).collect()
    }

    #[test]
    fn a_segment_is_the_same_curve_on_its_interval() {
        let p = 3;
        let mut rng = Lcg(11);
        let ctrl: Vec<HPoint> = (0..KNOTS.len() - p - 1)
            .map(|_| HPoint::weighted(Vec3::new(rng.unit() * 10.0, rng.unit() * 10.0, rng.unit() * 10.0), 0.5 + rng.unit()))
            .collect();
        let record =
            |k: &[f64], c: &[HPoint]| Curve::RationalSpline { knots: k.to_vec(), homogeneous: c.iter().map(|h| [h.x, h.y, h.z, h.w]).collect() };
        let whole = CurveEval::new(&record(&KNOTS, &ctrl)).unwrap();
        // Inside one span, across knots (a double one included), from or to a domain end, and
        // from one existing knot to another.
        for (a, b) in [(0.1, 0.2), (0.12, 0.95), (0.0, 0.42), (0.3, 1.0), (0.3, 0.5), (0.0, 1.0)] {
            let (k, c) = bspline::segment(p, &KNOTS, &ctrl, a, b).unwrap();
            assert_eq!((k.first(), k.last()), (Some(&a), Some(&b)), "[{a}, {b}]: clamped on the interval");
            assert_eq!(k.len(), c.len() + p + 1);
            let piece = CurveEval::new(&record(&k, &c)).unwrap();
            for x in samples() {
                let t = a + (b - a) * x;
                let (q, r) = (whole.point(t).unwrap(), piece.point(t).unwrap());
                assert!(q.dist(r) < 1e-12, "[{a}, {b}] at {t}: {q:?} vs {r:?}");
            }
        }
        assert!(bspline::segment(p, &KNOTS, &ctrl, 0.5, 0.5).is_err());
        assert!(bspline::segment(p, &KNOTS, &ctrl, -0.1, 0.5).is_err());
        assert!(bspline::segment(p, &KNOTS, &ctrl, 0.2, f64::NAN).is_err());
    }

    /// Every span of a dense cubic (400 spans, a double knot among them, as a fitted trim of a
    /// modelled thread has) cut out on its own is the curve on that span, its ends exactly the
    /// span's: the pieces an import cuts a dense pcurve into, one after another.
    #[test]
    fn every_span_of_a_dense_curve_is_its_own_segment() {
        let p = 3;
        let mut knots = vec![0.0; p + 1];
        knots.extend((1..400).map(|i| f64::from(i) / 400.0));
        knots.push(0.5);
        knots.sort_by(f64::total_cmp);
        knots.extend([1.0; 4]);
        let mut rng = Lcg(23);
        let ctrl: Vec<HPoint> = (0..knots.len() - p - 1)
            .map(|_| HPoint::weighted(Vec3::new(rng.unit() * 10.0, rng.unit() * 10.0, rng.unit()), 0.5 + rng.unit()))
            .collect();
        let record =
            |k: &[f64], c: &[HPoint]| Curve::RationalSpline { knots: k.to_vec(), homogeneous: c.iter().map(|h| [h.x, h.y, h.z, h.w]).collect() };
        let whole = CurveEval::new(&record(&knots, &ctrl)).unwrap();
        let mut ends: Vec<f64> = knots.clone();
        ends.dedup();
        for w in ends.windows(2) {
            let &[a, b] = w else { continue };
            let (k, c) = bspline::segment(p, &knots, &ctrl, a, b).unwrap();
            assert_eq!(c.len(), p + 1, "[{a}, {b}]: one Bezier piece");
            let piece = CurveEval::new(&record(&k, &c)).unwrap();
            for x in [0.0, 0.3, 0.7, 1.0] {
                let t = a + (b - a) * x;
                let (q, r) = (whole.point(t).unwrap(), piece.point(t).unwrap());
                assert!(q.dist(r) < 1e-12, "[{a}, {b}] at {t}: {q:?} vs {r:?}");
            }
        }
    }
}

/// The record evaluator (`solidcraft_kernel_services::brep::eval`) against solidcore's through
/// `solidcore_ops` ([`solidcore_ops::eval_surface::ExactSurface`], [`solidcore_ops::eval_curve::ExactCurve`])
/// on random records of every kind: the gate before callers move. Run by hand
/// (`cargo test -p solidcraft-kernel-solidcore --release differential -- --ignored --nocapture`);
/// prints, per kind and quantity, the cases whose outcome differs (one gives a value, the other
/// none), the largest relative difference and how many differ at all.
mod differential {
    use cad_geom::det::DetMath;
    use solidcore_ops::eval_curve::ExactCurve;
    use solidcore_ops::eval_surface::{self as ops, ExactSurface};
    use solidcore_record::Vec3;
    use solidcore_record::brep::{Curve, Frame, Surface};
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel_services::brep::eval as svc;
    use solidcraft_kernel_services::brep::normal_section as svc_section;
    use std::collections::BTreeMap;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn range(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * self.next()
        }
        fn point(&mut self, r: f64) -> [f64; 3] {
            [self.range(-r, r), self.range(-r, r), self.range(-r, r)]
        }
        fn unit(&mut self) -> Vec3 {
            loop {
                let p = Vec3::from(self.point(1.0));
                if p.len() > 0.1 && p.len() < 1.0 {
                    return p * (1.0 / p.len());
                }
            }
        }
        fn frame(&mut self) -> Frame {
            let x = self.unit();
            let y = loop {
                let t = self.unit();
                let y = t - x * t.dot(x);
                if y.len() > 0.1 {
                    break y * (1.0 / y.len());
                }
            };
            Frame { origin: self.point(50.0), x_axis: [x.x, x.y, x.z], y_axis: [y.x, y.y, y.z] }
        }
        fn knots(&mut self, n: usize, p: usize) -> Vec<f64> {
            let inner = n - p - 1;
            let mut k = vec![0.0; p + 1];
            let mut t: Vec<f64> = (0..inner).map(|_| self.range(0.05, 0.95)).collect();
            t.sort_by(f64::total_cmp);
            k.extend(t);
            k.extend(vec![1.0; p + 1]);
            k
        }
        fn surface(&mut self, kind: usize) -> Surface {
            match kind {
                0 => Surface::Plane { origin: self.point(50.0), u_axis: self.point(2.0), v_axis: self.point(2.0) },
                1 => Surface::Cylinder { frame: self.frame(), radius: self.range(0.1, 40.0) },
                2 => Surface::Cone { frame: self.frame(), radius_at_origin: self.range(0.0, 30.0), half_angle: self.range(0.05, 1.4) },
                3 => Surface::Sphere { frame: self.frame(), radius: self.range(0.1, 40.0) },
                4 => {
                    let minor = self.range(0.1, 10.0);
                    Surface::Torus {
                        frame: self.frame(),
                        major_radius: minor + self.range(0.1, 30.0),
                        minor_radius: minor,
                        tube_start: self.range(-3.0, 3.0),
                    }
                }
                5 | 6 => {
                    let (pu, pv) = (1 + (self.next() * 3.0) as usize, 1 + (self.next() * 3.0) as usize);
                    let (nu, nv) = (pu + 1 + (self.next() * 4.0) as usize, pv + 1 + (self.next() * 4.0) as usize);
                    let (u_knots, v_knots) = (self.knots(nu, pu), self.knots(nv, pv));
                    if kind == 5 {
                        let points = (0..nu)
                            .map(|i| {
                                (0..nv)
                                    .map(|j| {
                                        let q = self.point(3.0);
                                        [i as f64 * 10.0 + q[0], j as f64 * 10.0 + q[1], q[2] * 5.0]
                                    })
                                    .collect()
                            })
                            .collect();
                        Surface::Spline { u_knots, v_knots, points }
                    } else {
                        let homogeneous = (0..nu)
                            .map(|i| {
                                (0..nv)
                                    .map(|j| {
                                        let q = self.point(3.0);
                                        let w = self.range(0.5, 2.0);
                                        [(i as f64 * 10.0 + q[0]) * w, (j as f64 * 10.0 + q[1]) * w, q[2] * 5.0 * w, w]
                                    })
                                    .collect()
                            })
                            .collect();
                        Surface::RationalSpline { u_knots, v_knots, homogeneous }
                    }
                }
                _ => {
                    let p = 1 + (self.next() * 3.0) as usize;
                    let n = p + 1 + (self.next() * 3.0) as usize;
                    let knots = self.knots(n, p);
                    let points = (0..n).map(|i| [self.range(2.0, 20.0), 0.0, i as f64 * 5.0 + self.range(-1.0, 1.0)]).collect();
                    let identity = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
                    Surface::PlacedRevolution {
                        profile: Box::new(Curve::Spline { knots, points }),
                        origin: [0.0; 3],
                        axis: [0.0, 0.0, 1.0],
                        matrix: identity,
                        forward: self.next() < 0.5,
                    }
                }
            }
        }
        fn curve(&mut self, kind: usize) -> Curve {
            match kind {
                0 => Curve::Line { start: self.point(50.0), end: self.point(50.0) },
                1 => Curve::Circle { frame: self.frame(), radius: self.range(0.1, 40.0) },
                2 => Curve::Ellipse { frame: self.frame(), radii: [self.range(0.1, 40.0), self.range(0.1, 40.0)] },
                3 => Curve::Polyline { points: (0..2 + (self.next() * 5.0) as usize).map(|_| self.point(50.0)).collect() },
                4 | 5 => {
                    let p = 1 + (self.next() * 4.0) as usize;
                    let n = p + 1 + (self.next() * 5.0) as usize;
                    let knots = self.knots(n, p);
                    if kind == 4 {
                        Curve::Spline { knots, points: (0..n).map(|_| self.point(50.0)).collect() }
                    } else {
                        Curve::RationalSpline {
                            knots,
                            homogeneous: (0..n)
                                .map(|_| {
                                    let q = self.point(50.0);
                                    let w = self.range(0.5, 2.0);
                                    [q[0] * w, q[1] * w, q[2] * w, w]
                                })
                                .collect(),
                        }
                    }
                }
                _ => {
                    // A plane through a cylinder's axis: the two lines it cuts, traced from a
                    // polyline near one of them.
                    let r = self.range(1.0, 20.0);
                    let cyl = Surface::Cylinder { frame: Frame { origin: [0.0; 3], x_axis: [1., 0., 0.], y_axis: [0., 1., 0.] }, radius: r };
                    let a = self.range(0.0, std::f64::consts::TAU);
                    let (s, c) = a.det_sin_cos();
                    let plane = Surface::Plane { origin: [0.0; 3], u_axis: [c, s, 0.0], v_axis: [0.0, 0.0, 1.0] };
                    let near = |h: f64| [r * c * 1.001, r * s * 1.001, h];
                    Curve::SurfaceIntersection {
                        surfaces: [Box::new(plane), Box::new(cyl)],
                        leader: Box::new(Curve::Polyline { points: vec![near(-10.0), near(10.0)] }),
                        tolerance: 1e-6,
                    }
                }
            }
        }
    }

    #[derive(Default, Debug)]
    struct Stat {
        cases: u64,
        outcome: u64,
        differ: u64,
        worst: f64,
    }

    fn rel(a: f64, b: f64) -> f64 {
        if a == b { 0.0 } else { (a - b).abs() / a.abs().max(b.abs()).max(1.0) }
    }
    fn rel3(a: Vec3, b: Vec3) -> f64 {
        rel(a.x, b.x).max(rel(a.y, b.y)).max(rel(a.z, b.z))
    }
    fn note(stats: &mut BTreeMap<String, Stat>, key: String, d: Option<Option<f64>>) {
        let s = stats.entry(key).or_default();
        s.cases += 1;
        match d {
            None => s.outcome += 1,
            Some(None) => {}
            Some(Some(d)) => {
                if d > 0.0 {
                    s.differ += 1;
                }
                s.worst = s.worst.max(d);
            }
        }
    }
    /// `Some(None)` when both give nothing, `Some(Some(diff))` when both give a value, `None`
    /// when only one does.
    fn pair<A, B>(a: Option<A>, b: Option<B>, d: impl Fn(&A, &B) -> f64) -> Option<Option<f64>> {
        match (a, b) {
            (None, None) => Some(None),
            (Some(a), Some(b)) => Some(Some(d(&a, &b))),
            _ => None,
        }
    }

    const SURFACE_KINDS: [&str; 8] = ["plane", "cylinder", "cone", "sphere", "torus", "spline", "rational", "revolution"];
    const CURVE_KINDS: [&str; 7] = ["line", "circle", "ellipse", "polyline", "spline", "rational", "intersection"];

    #[test]
    #[ignore = "differential run by hand before the record evaluator's callers move to solidcore's"]
    fn differential_record_eval_against_solidcore() {
        let cases: u64 = std::env::var("DIFF_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(400_000);
        let mut rng = Rng(0x0005_eed2_8491_u64);
        let mut stats = BTreeMap::new();
        for case in 0..cases {
            if case % 2 == 0 {
                let kind = (case / 2) as usize % SURFACE_KINDS.len();
                let name = SURFACE_KINDS[kind];
                let s = rng.surface(kind);
                let (a, b) = (svc::SurfaceEval::new(&s), ExactSurface::new(&s));
                let (a, b) = match (a, b) {
                    (Ok(a), Ok(b)) => (a, b),
                    (Err(_), Err(_)) => {
                        note(&mut stats, format!("{name} new"), Some(None));
                        continue;
                    }
                    _ => {
                        note(&mut stats, format!("{name} new"), None);
                        continue;
                    }
                };
                note(&mut stats, format!("{name} new"), Some(Some(0.0)));
                let (da, db) = (a.domain(), b.domain());
                note(&mut stats, format!("{name} domain"), Some(Some(if format!("{da:?}") == format!("{db:?}") { 0.0 } else { 1.0 })));
                let span = |r: Option<(f64, f64)>, rng: &mut Rng| match r {
                    Some((lo, hi)) => rng.range(lo, hi),
                    None => rng.range(-20.0, 20.0),
                };
                let (u, v) = (span(da.range[0], &mut rng), span(da.range[1], &mut rng));
                note(
                    &mut stats,
                    format!("{name} derivs"),
                    pair(a.derivs(u, v), b.derivs(u, v), |x, y| rel3(x.0, y.0).max(rel3(x.1, y.1)).max(rel3(x.2, y.2))),
                );
                note(
                    &mut stats,
                    format!("{name} second"),
                    pair(a.second(u, v), b.second(u, v), |x, y| rel3(x.0, y.0).max(rel3(x.1, y.1)).max(rel3(x.2, y.2))),
                );
                let (pa, pb) = (a.partials(u, v), b.partials(u, v));
                note(
                    &mut stats,
                    format!("{name} partials"),
                    pair(pa, pb, |x, y| x.iter().flatten().zip(y.iter().flatten()).map(|(p, q)| rel3(*p, *q)).fold(0.0, f64::max)),
                );
                if let (Some(pa), Some(pb)) = (pa, pb) {
                    let n = pa[1][0].cross(pa[0][1]);
                    if n.len() > 1e-9 {
                        let n = n * (1.0 / n.len());
                        let w = pa[1][0] * (1.0 / pa[1][0].len().max(1e-300));
                        note(
                            &mut stats,
                            format!("{name} normal_section"),
                            pair(svc_section::normal_section(&pa, n, w), ops::normal_section(&pb, n, w), |x, y| {
                                x.values().iter().zip(y.values()).map(|(p, q)| rel(*p, q)).fold(0.0, f64::max)
                            }),
                        );
                    }
                }
                if let Some(p) = a.point([u, v]) {
                    let q = p + Vec3::from(rng.point(1e-7));
                    note(
                        &mut stats,
                        format!("{name} project"),
                        pair(a.project(q, None, 1e-6), b.project(q, None, 1e-6), |x, y| {
                            // Compare the points, not the parameters: a periodic or polar parameter may differ by a period.
                            match (a.point(*x), b.point(*y)) {
                                (Some(px), Some(py)) => rel3(px, py),
                                _ => 1.0,
                            }
                        }),
                    );
                }
                let (pole_a, pole_b) = (a.pole([u, v]), b.pole([u, v]).ok());
                note(&mut stats, format!("{name} pole"), pair(Some(pole_a), pole_b, |x, y| if x == y { 0.0 } else { 1.0 }));
            } else {
                let kind = (case / 2) as usize % CURVE_KINDS.len();
                let name = CURVE_KINDS[kind];
                let c = rng.curve(kind);
                let (a, b) = match (svc::CurveEval::new(&c), ExactCurve::read(&c)) {
                    (Ok(a), Ok(b)) => (a, b),
                    (Err(_), Err(_)) => {
                        note(&mut stats, format!("{name} new"), Some(None));
                        continue;
                    }
                    _ => {
                        note(&mut stats, format!("{name} new"), None);
                        continue;
                    }
                };
                note(&mut stats, format!("{name} new"), Some(Some(0.0)));
                let t = match &c {
                    Curve::Polyline { points } => rng.range(0.0, (points.len() - 1) as f64),
                    Curve::Spline { .. } | Curve::RationalSpline { .. } => rng.range(0.0, 1.0),
                    Curve::SurfaceIntersection { .. } => rng.range(0.0, 1.0),
                    Curve::Line { .. } => rng.range(-2.0, 3.0),
                    _ => rng.range(-7.0, 7.0),
                };
                note(&mut stats, format!("{name} point"), pair(a.point(t), b.point(t), |x, y| rel3(*x, *y)));
                note(&mut stats, format!("{name} derivs"), pair(a.derivs(t), b.derivs(t), |x, y| rel3(x.0, y.0).max(rel3(x.1, y.1))));
                note(
                    &mut stats,
                    format!("{name} jet"),
                    pair(a.jet(t), b.jet(t), |x, y| rel3(x.point, y.point).max(rel3(x.tangent, y.tangent)).max(rel3(x.curvature, y.curvature))),
                );
            }
        }
        let mut real = Vec::new();
        println!("{:<26} {:>8} {:>8} {:>8} {:>10}", "kind quantity", "cases", "outcome", "differ", "worst rel");
        for (k, s) in &stats {
            println!("{k:<26} {:>8} {:>8} {:>8} {:>10.3e}", s.cases, s.outcome, s.differ, s.worst);
            if s.outcome > 0 || s.worst > 1e-9 {
                real.push(k.clone());
            }
        }
        println!("beyond last bits (an outcome differs or a value by more than 1e-9 relative): {real:?}");
    }
}
