use super::*;
use cad_geom::det::DetMath;
use solidcore_record::brep::{
    Brep as Record, Curve, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace, Region, Shell, Surface, Vertex,
};
use solidcraft_geom::prelude::*;

/// A closed polyhedron record from its corner points and its faces, each a cycle of corner
/// indices counter-clockwise seen from outside: planar faces, straight edges, canonical order.
fn polyhedron(corners: &[[f64; 3]], cycles: &[&[usize]]) -> Record {
    let unit = |a: [f64; 3]| {
        let n = dot(a, a).sqrt();
        scale(a, 1.0 / n)
    };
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
            uses[e as usize].push(EdgeUseRef { face: fi as u32, r#loop: 0, position: k as u32, upper: !forward });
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
                pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![uv(corners[s]), uv(corners[t])] }.into(),
            });
        }
        faces.push(Face {
            nurbs: None,
            surface: Surface::Plane { origin: o, u_axis: x, v_axis: y },
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    // Vertices in first appearance along the edges.
    let mut vertex_of: HashMap<usize, u32> = HashMap::new();
    let mut vertices = Vec::new();
    let mut number = |c: usize, vertices: &mut Vec<Vertex>| {
        *vertex_of.entry(c).or_insert_with(|| {
            vertices.push(Vertex { point: corners[c], tolerance: 1e-6 });
            vertices.len() as u32 - 1
        })
    };
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(s, t), uses)| {
            let vs = [number(s, &mut vertices), number(t, &mut vertices)];
            Edge { nurbs: None, curve: Curve::Line { start: corners[s], end: corners[t] }, interval: [0.0, 1.0], vertices: vs, tolerance: 1e-6, uses }
        })
        .collect();
    Record {
        version: solidcore_record::brep::VERSION,
        tolerance: 1e-6,
        regions: vec![Region { shells: vec![0], void: false }, Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: (0..cycles.len() as u32).map(|face| OrientedFace { face, forward: true }).collect(), wires: vec![] }],
        faces,
        edges,
        vertices,
    }
}

fn cube(s: f64) -> Record {
    let c = [[0., 0., 0.], [s, 0., 0.], [s, s, 0.], [0., s, 0.], [0., 0., s], [s, 0., s], [s, s, s], [0., s, s]];
    polyhedron(&c, &[&[0, 3, 2, 1], &[4, 5, 6, 7], &[0, 1, 5, 4], &[1, 2, 6, 5], &[2, 3, 7, 6], &[3, 0, 4, 7]])
}

#[test]
fn a_cube_record_is_valid_and_maps_to_two_shells() {
    let r = cube(10.0);
    solidcore_ops::record_check::validate(&r).unwrap();
    let a = arrays(&r, true).unwrap();
    // The infinite region (a void in SMLib) and the solid, one shell each, every face once per side.
    assert_eq!(a.ints[&flat::REGION_SHELL_COUNT], vec![1, 1]);
    assert_eq!(a.ints[&flat::REGION_TYPE], vec![1, 0]);
    assert_eq!(a.ints[&flat::SHELL_FACEUSE_COUNT], vec![6, 6]);
    assert_eq!(a.ints[&flat::FACEUSE_ORIENTATION], [vec![1; 6], vec![0; 6]].concat());
    assert_eq!(a.ints[&flat::EDGE_CURVE_TYPE], vec![i64::from(flat::CURVE_LINE); 12]);
    assert_eq!(a.ints[&flat::FACE_SURFACE_TYPE], vec![i64::from(flat::SURFACE_PLANE); 6]);
    // Each edge's two uses cycle into each other; no trims on analytic faces.
    let next = &a.ints[&flat::EDGEUSE_NEXT_RADIAL];
    assert_eq!(next.len(), 24);
    assert!(next.iter().enumerate().all(|(i, &n)| n != i as i64 && next[n as usize] == i as i64));
    assert!(!a.ints.contains_key(&flat::EDGEUSE_NURBS_VERTEX_COUNT));
}

#[test]
fn records_smlib_cannot_take_are_errors() {
    let mut r = cube(1.0);
    r.version = 3;
    assert!(matches!(arrays(&r, true), Err(Unsupported::Invalid(_))));
    let mut r = cube(1.0);
    r.shells = vec![Shell::Vertex { vertex: 0 }];
    assert!(arrays(&r, true).is_err());
}

#[test]
fn a_cube_record_imports_into_smlib() {
    let b = crate::Brep::from_record(&cube(10.0), true).unwrap();
    assert!((b.volume(1e-7).unwrap() - 1000.0).abs() < 1e-6);
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    assert!(b.is_manifold_solid().unwrap());
}

#[test]
fn a_plane_on_other_axes_goes_as_smlibs_plane() {
    // A tetrahedron: its faces' natural frames are unit and orthogonal, so make one plane's axes
    // non-unit and check it still goes as SMLib's plane, the volume unchanged.
    let c = [[0., 0., 0.], [6., 0., 0.], [0., 6., 0.], [0., 0., 6.]];
    let mut r = polyhedron(&c, &[&[0, 2, 1], &[0, 1, 3], &[1, 2, 3], &[2, 0, 3]]);
    if let Some(Face { nurbs: None, surface: Surface::Plane { u_axis, v_axis, .. }, domain, loops }) = r.faces.get_mut(0) {
        *u_axis = scale(*u_axis, 2.0);
        *v_axis = scale(*v_axis, 2.0);
        *domain = domain.map(|d| d.map(|x| x / 2.0));
        if let Some(Loop::Edges { edges }) = loops.get_mut(0) {
            for e in edges {
                if let Curve2::Spline { points, .. } = &mut *e.pcurve {
                    points.iter_mut().for_each(|p| *p = p.map(|x| x / 2.0));
                }
            }
        }
    }
    solidcore_ops::record_check::validate(&r).unwrap();
    let a = arrays(&r, true).unwrap();
    assert_eq!(a.ints[&flat::FACE_SURFACE_TYPE][0], i64::from(flat::SURFACE_PLANE));
    let b = crate::Brep::from_record(&r, true).unwrap();
    assert!((b.volume(1e-7).unwrap() - 36.0).abs() < 1e-6, "{:?}", b.volume(1e-7));
}

/// The surface `arrays` wrote for the first face, back as a schema 4 rational spline, with its range.
fn first_nurbs(a: &Arrays) -> (Surface, [f64; 4]) {
    let (nu, nv) = (a.ints[&flat::FACE_NURBS_U_VERTEX_COUNT][0] as usize, a.ints[&flat::FACE_NURBS_V_VERTEX_COUNT][0] as usize);
    let cvs = &a.reals[&flat::FACE_NURBS_CVS];
    let w = &a.reals[&flat::FACE_NURBS_WEIGHTS];
    let homogeneous = (0..nu)
        .map(|i| {
            (0..nv)
                .map(|j| {
                    let k = i * nv + j;
                    [cvs[3 * k] * w[k], cvs[3 * k + 1] * w[k], cvs[3 * k + 2] * w[k], w[k]]
                })
                .collect()
        })
        .collect();
    let r = &a.reals[&flat::FACE_RANGE];
    (
        Surface::RationalSpline {
            u_knots: a.reals[&flat::FACE_NURBS_U_KNOTS].clone(),
            v_knots: a.reals[&flat::FACE_NURBS_V_KNOTS].clone(),
            homogeneous,
        },
        [r[0], r[1], r[2], r[3]],
    )
}

#[test]
fn revolutions_become_the_same_surface_as_a_rational_spline() {
    use solidcore_ops::eval_surface::ExactSurface;
    // A quarter-circle profile (rational) away from the axis, so the surface is a torus piece.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let profile = Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![[3.0, 0.0, 0.0, 1.0], [3.0 * s, 0.0, 1.0 * s, s], [2.0, 0.0, 1.0, 1.0]],
    };
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mirror = [[0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [1.0, -2.0, 3.0, 1.0]];
    for matrix in [identity, mirror] {
        for forward in [true, false] {
            let rev =
                Surface::PlacedRevolution { profile: Box::new(profile.clone()), origin: [0.0, 0.0, 0.0], axis: [0.0, 0.0, 1.0], matrix, forward };
            let (angles, prof) = ([0.4, 0.4 + 1.9 * std::f64::consts::PI], [0.0, 1.0]);
            let domain = if forward { [prof, angles] } else { [angles, prof] };
            let mut a = Arrays::default();
            surface(&mut a, &rev, domain, true).unwrap();
            let (nurbs, range) = first_nurbs(&a);
            let (re, ne) = (ExactSurface::new(&rev).unwrap(), ExactSurface::new(&nurbs).unwrap());
            let det = {
                let col = |c: usize| [matrix[c][0], matrix[c][1], matrix[c][2]];
                dot(cross(col(0), col(1)), col(2))
            };
            for i in 0..=6 {
                for j in 0..=6 {
                    let (sp, ang) = (i as f64 / 6.0, angles[0] + (angles[1] - angles[0]) * j as f64 / 6.0);
                    let uv = if forward { [sp, ang] } else { [ang, sp] };
                    let (p, du, dv) = re.derivs(uv[0], uv[1]).unwrap();
                    let n = du.cross(dv) * det.signum();
                    let t = circle_param(ang - angles[0]);
                    let profile_first = forward == (det > 0.0);
                    let q = if profile_first { [sp, t] } else { [t, sp] };
                    assert!(q[0] >= range[0] - 1e-12 && q[0] <= range[2] + 1e-12 && q[1] >= range[1] - 1e-12 && q[1] <= range[3] + 1e-12);
                    let (pn, nu_, nv_) = ne.derivs(q[0], q[1]).unwrap();
                    assert!((pn - p).len() < 1e-12, "forward {forward} det {det}: {p:?} vs {pn:?}");
                    assert!(nu_.cross(nv_).dot(n) > 0.0, "normal flipped: forward {forward} det {det}");
                }
            }
        }
    }
}

/// A circle or ellipse edge past a full turn (schema 4 allows up to one turn past the seam)
/// goes to SMLib a whole turn back, within [-2π, 2π]; other curves keep their interval.
#[test]
fn arcs_past_a_turn_come_a_turn_back() {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let frame = solidcore_record::brep::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let circle = Curve::Circle { frame, radius: 2.0 };
    assert_eq!(turned(&circle, [TAU, TAU + FRAC_PI_2]), ([0.0, FRAC_PI_2], -TAU));
    assert_eq!(turned(&circle, [-TAU - FRAC_PI_2, -TAU]), ([-FRAC_PI_2, 0.0], TAU));
    let (i, s) = turned(&circle, [5.0, 5.0 + TAU]);
    assert!(s == -TAU && i[0] >= -TAU && i[1] <= TAU, "{i:?}");
    assert_eq!(turned(&circle, [0.5, 2.0]), ([0.5, 2.0], 0.0));
    let line = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
    assert_eq!(turned(&line, [7.0, 9.0]), ([7.0, 9.0], 0.0));
}

/// A revolved circle is SMLib's ring torus only where its tube stays off the axis: a tube that
/// reaches it to rounding (a horn torus, its centre as far from the axis as its radius, give or
/// take an ulp) and one across it (a spindle) go as their rational B-splines.
#[test]
fn only_a_tube_clear_of_its_axis_is_a_ring_torus() {
    let ring = |major: f64| {
        let frame = solidcore_record::brep::Frame { origin: [major, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
        let (profile, _) = solidcraft_kernel_services::brep::form::curve(&Curve::Circle { frame, radius: 1.0 }, [-1.0, 1.0]).unwrap();
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let surface =
            Surface::PlacedRevolution { profile: Box::new(profile), origin: [0.0; 3], axis: [0.0, 0.0, 1.0], matrix: identity, forward: false };
        let face = Face { surface, nurbs: None, domain: [[0.0, 1.0], [-0.5, 0.5]], loops: Vec::new() };
        let record = Record {
            version: b::VERSION,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: vec![face],
            edges: Vec::new(),
            vertices: Vec::new(),
        };
        let made = analytic::analytic(&record).unwrap();
        made.faces[0].surface.clone()
    };
    assert!(matches!(ring(1.5), Surface::Torus { .. }));
    for major in [1.0, 1.0 + 4.0 * f64::EPSILON, 0.5] {
        assert!(matches!(ring(major), Surface::PlacedRevolution { .. }), "major {major}");
    }
}

/// A ring torus read from a revolved circle takes a tube range SMLib's torus takes: both ends
/// within one turn either way ([-360°, 360°], `create_circle_segment`), over the tube's own span.
/// A tube from the outer equator up (a round's quarter, [0, π/2]) starts a rounding error below 0
/// and went to [360°, 450°]; one across the equator went to [331°, 389°]. Both were refused
/// ("end angle outside [-360, 360]"), as a part turned by 180° was (tangency-labs/solidcore#3507).
#[test]
fn a_ring_torus_from_a_revolution_keeps_its_tube_within_one_turn() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (c, s) = (PI.det_cos(), PI.det_sin());
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    // 180° about x, as a move builds it (sin π is 1.2e-16, not 0).
    let half_turn = [[1.0, 0.0, 0.0, 0.0], [0.0, c, s, 0.0], [0.0, -s, c, 0.0], [5.0, 7.0, -3.0, 1.0]];
    for (t0, t1) in [(0.0, FRAC_PI_2), (-0.5, 0.5), (-FRAC_PI_2, 0.0), (FRAC_PI_2, PI), (-PI, -FRAC_PI_2), (0.2, 1.3), (3.0, 3.5)] {
        let frame = solidcore_record::brep::Frame { origin: [3.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
        let (profile, interval) = solidcraft_kernel_services::brep::form::curve(&Curve::Circle { frame, radius: 1.0 }, [t0, t1]).unwrap();
        for matrix in [identity, half_turn] {
            let surface =
                Surface::PlacedRevolution { profile: Box::new(profile.clone()), origin: [0.0; 3], axis: [0.0, 0.0, 1.0], matrix, forward: false };
            let face = Face { surface, nurbs: None, domain: [[0.0, 1.0], interval], loops: Vec::new() };
            let record = Record {
                version: b::VERSION,
                tolerance: 1e-6,
                regions: Vec::new(),
                shells: Vec::new(),
                faces: vec![face],
                edges: Vec::new(),
                vertices: Vec::new(),
            };
            let made = analytic::analytic(&record).unwrap();
            let face = &made.faces[0];
            assert!(matches!(face.surface, Surface::Torus { .. }), "tube [{t0}, {t1}]");
            let [v0, v1] = face.domain[1];
            // In SMLib's degrees, which snap to ±360° within 1e-9° (`snap_angular_boundary_deg`).
            let (d0, d1) = (v0.to_degrees(), v1.to_degrees());
            assert!(d0 >= -360.0 - 1e-9 && d1 <= 360.0 + 1e-9, "tube [{t0}, {t1}]: v [{d0}°, {d1}°] past one turn");
            assert!(((v1 - v0) - (t1 - t0)).abs() <= 1e-12, "tube [{t0}, {t1}]: v [{v0}, {v1}]");
        }
    }
}

#[test]
fn a_full_circle_keeps_its_axis_and_radius_in_the_adapter() {
    let axis = [0.0, 0.0, 1.0];
    let seam = 0.6131;
    let profile = [crate::sweeps::Curve::Arc {
        center: [0.0, 0.0, 0.0],
        axis,
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: seam,
        end: seam + std::f64::consts::TAU,
    }];
    let body = crate::Brep::extrude(&profile, axis, 60.0, 0.0, crate::sweeps::DraftCorner::default(), true).unwrap();
    let (built, _) = body.to_native_ordered().unwrap();
    let import_thread_cylinders = |record: &Record| {
        let mut arrays = super::arrays(record, true).unwrap();
        arrays.preserve_thread_cylinders = true;
        crate::Brep::from_arrays(&arrays).unwrap().to_native_ordered().unwrap().0
    };
    let reopened = import_thread_cylinders(&built);
    let cylinder = |body: &Record| {
        body.faces
            .iter()
            .find_map(|face| match &face.surface {
                Surface::Cylinder { frame, radius } => {
                    let [x, y, _] = frame.origin;
                    Some((x, y, *radius))
                }
                _ => None,
            })
            .expect("analytic cylinder wall")
    };
    assert_eq!([cylinder(&built), cylinder(&reopened)], [(0.0, 0.0, 5.0); 2]);

    // A conflicting label must not override the cylinder drawn by the supplied form.
    let mut conflicting = built;
    for face in &mut conflicting.faces {
        if let Surface::Cylinder { radius, .. } = &mut face.surface {
            *radius = 5.125;
        }
    }
    let recovered = import_thread_cylinders(&conflicting);
    let (x, y, radius) = cylinder(&recovered);
    assert!(cad_geom::det::hypot(x, y) < 1e-12 && (radius - 5.0).abs() < 1e-12, "the NURBS form still has radius 5");
}

/// #32254: half a disc of radius 15 turned a full turn about an axis 0.00002 from its straight
/// side, at (100000, -200000, 50000). SMLib's test for a cylinder reads anything up to 4e-5
/// across as a point there, so the wall round the axis came back from its own record as a
/// B-spline, which the check refused at its seam. It comes back as the cylinder written, to
/// the last bit, and the body read passes the whole check.
#[test]
fn a_narrow_far_cylinder_comes_back_as_the_cylinder_written() {
    let ([x, y, z], gap, r) = ([100000.0, -200000.0, 50000.0], 0.00002, 15.0);
    let profile = [
        crate::sweeps::Curve::Arc {
            center: [x + gap, y, z + r],
            axis: [0.0, -1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: r,
            start: 0.0,
            end: std::f64::consts::PI,
        },
        crate::sweeps::Curve::Line { start: [x + gap, y, z + 2.0 * r], end: [x + gap, y, z] },
    ];
    let made = crate::Brep::revolve(&profile, [x, y, z], [0.0, 0.0, 1.0], std::f64::consts::TAU, true).unwrap();
    let (written, _) = made.to_native_ordered().unwrap();
    let read = crate::Brep::from_record(&written, true).unwrap();
    let report = read.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report:?}");
    let (again, _) = read.to_native_ordered().unwrap();
    let cylinder = |body: &Record| {
        body.faces.iter().find_map(|face| match &face.surface {
            Surface::Cylinder { frame, radius } => Some((frame.origin, *radius)),
            _ => None,
        })
    };
    let wall = cylinder(&written).expect("the wall round the axis is written as a cylinder");
    // Its radius is the gap to the rounding of x + gap (half a unit in the last place, 7.3e-12).
    assert!((wall.1 - gap).abs() <= 7.3e-12, "{}", wall.1);
    assert_eq!(cylinder(&again), Some(wall));
}

/// #32254: a hole of radius 0.0001 through a box at (5000, 30000), read back from its record,
/// passes the whole check. The reader tries its seam tests on a copy, so that the B-rep it returns
/// is untouched where no face fails them.
#[test]
fn a_very_thin_far_hole_reads_back_as_a_checked_solid() {
    let block = crate::Brep::make_box([4997.0, 29997.0, 0.0], [6.0, 6.0, 6.8]).unwrap();
    let tool = crate::Brep::make_cylinder([5000.0, 30000.0, -1.0], 0.0001, 8.8).unwrap();
    let holed = block.boolean(&tool, crate::BooleanOp::Subtract).unwrap().expect("the box keeps its material");
    let (written, _) = holed.to_native_ordered().unwrap();
    let read = crate::Brep::from_record(&written, true).unwrap();
    let report = read.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report:?}");
}

/// A 6 mm wide patch of an extruded circle of radius 3000 whose trims straddle the knot where
/// the profile's seam lies (u = 4 of a half circle in two quarter spans): the cylinder takes the
/// patch's own range, 0.002 rad round and 7 high, on the circle exactly. Fitted on the patch's
/// range (three points 2 mm apart) the centre came off the circle's plane by 2.5e-10 mm and the
/// radius off by 8e-9 mm, a cylinder SMLib did not take back from its own NURBS of it.
#[test]
fn a_patch_across_an_extruded_circles_seam_is_its_exact_cylinder() {
    let (r, h, half) = (3000.0, 7.0, 0.001);
    let c = [10.0 - r, 0.0, 0.0];
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let profile = [([c[0], -r], 1.0), ([c[0] + r, -r], w), ([c[0] + r, 0.0], 1.0), ([c[0] + r, r], w), ([c[0], r], 1.0)];
    let homogeneous = profile.iter().map(|&([x, y], wt)| vec![[x * wt, y * wt, 0.0, wt], [x * wt, y * wt, h * wt, wt]]).collect();
    let surface = Surface::RationalSpline { u_knots: vec![3.0, 3.0, 3.0, 4.0, 4.0, 5.0, 5.0, 5.0], v_knots: vec![0.0, 0.0, h, h], homogeneous };
    // The quarter span after the seam reaches `half` at quarter_param(half); the one before it
    // ends there, so the trims run symmetrically round the knot.
    let (u0, u1) = (4.0 - quarter_param(half), 4.0 + quarter_param(half));
    let corners = [[u0, 0.0], [u1, 0.0], [u1, h], [u0, h]];
    let edges: Vec<OrientedEdge> = (0..4)
        .map(|k| OrientedEdge {
            edge: k as u32,
            forward: true,
            pcurve: (Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![corners[k], corners[(k + 1) % 4]] }).into(),
        })
        .collect();
    let line = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
    let record = Record {
        version: b::VERSION,
        tolerance: 1e-6,
        regions: Vec::new(),
        shells: Vec::new(),
        faces: vec![Face { surface, nurbs: None, domain: [[3.0, 5.0], [0.0, h]], loops: vec![Loop::Edges { edges }] }],
        edges: (0..4)
            .map(|_| Edge { nurbs: None, curve: line.clone(), interval: [0.0, 1.0], vertices: [0, 0], tolerance: 1e-6, uses: Vec::new() })
            .collect(),
        vertices: Vec::new(),
    };
    let made = analytic::analytic(&record).unwrap();
    let f = &made.faces[0];
    let Surface::Cylinder { frame, radius } = &f.surface else { panic!("{:?}", f.surface) };
    assert!((radius - r).abs() <= 1e-10, "radius {radius}");
    let z = cross(frame.x_axis, frame.y_axis);
    assert!(z[0].abs() <= 1e-15 && z[1].abs() <= 1e-15 && frame.x_axis[2].abs() <= 1e-15, "axis {z:?}, x {:?}", frame.x_axis);
    assert!(frame.origin[2].abs() <= 1e-12 && (frame.origin[0] - c[0]).abs() <= 1e-9 && frame.origin[1].abs() <= 1e-9, "centre {:?}", frame.origin);
    // u from the patch's first edge, 2 * half round; v its height.
    let [[a0, a1], [v0, v1]] = f.domain;
    assert!(a0 == 0.0 && (a1 - 2.0 * half).abs() <= 1e-12, "{:?}", f.domain);
    assert!(v0.abs() <= 1e-12 && (v1 - h).abs() <= 1e-12, "{:?}", f.domain);
    let start = (-half).det_sin_cos();
    assert!((frame.x_axis[0] - start.1).abs() <= 1e-12 && (frame.x_axis[1] - start.0).abs() <= 1e-12, "x {:?}", frame.x_axis);
}

/// One face on the rational quadratic arc `profile` (points in x and z with their weights, one
/// span) extruded `length` along y, trimmed to the whole of it: the record of that face alone.
fn extruded_arc(profile: [([f64; 2], f64); 3], length: f64) -> Record {
    let homogeneous = profile.iter().map(|&([x, z], wt)| vec![[x * wt, 0.0, z * wt, wt], [x * wt, length * wt, z * wt, wt]]).collect();
    let surface = Surface::RationalSpline { u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], v_knots: vec![0.0, 0.0, length, length], homogeneous };
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, length], [0.0, length]];
    let edges: Vec<OrientedEdge> = (0..4)
        .map(|k| OrientedEdge {
            edge: k as u32,
            forward: true,
            pcurve: (Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![corners[k], corners[(k + 1) % 4]] }).into(),
        })
        .collect();
    let line = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
    Record {
        version: b::VERSION,
        tolerance: 1e-6,
        regions: Vec::new(),
        shells: Vec::new(),
        faces: vec![Face { surface, nurbs: None, domain: [[0.0, 1.0], [0.0, length]], loops: vec![Loop::Edges { edges }] }],
        edges: (0..4)
            .map(|_| Edge { nurbs: None, curve: line.clone(), interval: [0.0, 1.0], vertices: [0, 0], tolerance: 1e-6, uses: Vec::new() })
            .collect(),
        vertices: Vec::new(),
    }
}

/// A circle of radius 12.5 seen 3e-4 rad off edge-on is an ellipse 12.5 by 0.00375. The 0.38 rad
/// of it from the end of its short axis, extruded 50, as a CAD system writes it (the circle's
/// arc squashed, weight cos 0.19): a strip 4.6 wide that rises 7e-5 off flat. Its control
/// triangle has legs 12.5 tan 0.19 = 2.4040 and 2.2325, and its weight is 0.982 where a circular
/// arc turning as little has 1 − 1.8e-9: it is not an arc of a circle, and stays the spline it is.
/// It lies within 4.4e-6 of the circle of radius 40.5 m through three of its points, which is
/// within 10⁻⁹ of that radius (4.1e-5): read as that cylinder, the kernel did not take the
/// cylinder back from its own NURBS of it, and no operation could use the body.
#[test]
fn a_flat_strip_of_an_ellipse_stays_the_spline_it_is() {
    let (r, tilt, half) = (12.5_f64, 3e-4_f64, 0.19_f64);
    let short = r * tilt.det_sin();
    let profile =
        [([0.0, short], 1.0), ([r * half.det_tan(), short], half.det_cos()), ([r * (2.0 * half).det_sin(), short * (2.0 * half).det_cos()], 1.0)];
    let record = extruded_arc(profile, 50.0);
    let made = analytic::analytic(&record).unwrap();
    assert!(matches!(made.faces[0].surface, Surface::RationalSpline { .. }), "{:?}", made.faces[0].surface);
}

/// A quarter cylinder (radius 10, 20 tall along z) run off 5 mm flat past its edge at (0, 10),
/// as Surface Extend's Tangent mode builds it: one spline, the arc's span (knots 0 to 5π) then a
/// straight one (to 5π + 5.55), the face trimmed to `trims` in u. Split along the old edge, the
/// arc's piece keeps the whole spline with trims over the arc alone (#35351).
fn quarter_cylinder_run_off(trims: [f64; 2]) -> Record {
    let (arc_end, end) = (5.0 * std::f64::consts::PI, 21.261566940646873);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let row = [([10.0, 0.0], 1.0), ([10.0, 10.0], w), ([0.0, 10.0], 1.0), ([-2.5, 10.0], 1.0), ([-5.0, 10.0], 1.0)];
    let homogeneous = row.iter().map(|&([x, y], wt)| vec![[x * wt, y * wt, 0.0, wt], [x * wt, y * wt, 20.0 * wt, wt]]).collect();
    let surface =
        Surface::RationalSpline { u_knots: vec![0.0, 0.0, 0.0, arc_end, arc_end, end, end, end], v_knots: vec![0.0, 0.0, 20.0, 20.0], homogeneous };
    let [u0, u1] = trims;
    let corners = [[u0, 0.0], [u1, 0.0], [u1, 20.0], [u0, 20.0]];
    let edges: Vec<OrientedEdge> = (0..4)
        .map(|k| OrientedEdge {
            edge: k as u32,
            forward: true,
            pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![corners[k], corners[(k + 1) % 4]] }.into(),
        })
        .collect();
    let line = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
    Record {
        version: b::VERSION,
        tolerance: 1e-6,
        regions: Vec::new(),
        shells: Vec::new(),
        faces: vec![Face { surface, nurbs: None, domain: [[0.0, end], [0.0, 20.0]], loops: vec![Loop::Edges { edges }] }],
        edges: (0..4)
            .map(|_| Edge { nurbs: None, curve: line.clone(), interval: [0.0, 1.0], vertices: [0, 0], tolerance: 1e-6, uses: Vec::new() })
            .collect(),
        vertices: Vec::new(),
    }
}

/// The arc's piece of a quarter cylinder run off flat ([`quarter_cylinder_run_off`]) is the
/// quarter cylinder its trims lie on: radius 10 about the z axis, a quarter turn round and 20
/// tall. It was read as that cylinder over its trims but checked against the spline over its
/// whole domain, which runs on into the flat run-off, 5 mm off the circle at its far end, and
/// the import refused it ("a surface its analytic form does not match"), so no SMLib operation
/// took the sheet. The run-off's piece, and the whole face, are no cylinder: they stay the
/// spline they are.
#[test]
fn an_arcs_piece_of_a_spline_run_on_flat_past_it_is_its_cylinder() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (arc_end, end) = (5.0 * PI, 21.261566940646873);
    let record = quarter_cylinder_run_off([0.0, arc_end]);
    let made = analytic::analytic(&record).expect("the arc's piece is taken");
    let f = &made.faces[0];
    let Surface::Cylinder { frame, radius } = &f.surface else { panic!("{:?}", f.surface) };
    assert!((radius - 10.0).abs() <= 1e-9, "radius {radius}");
    let z = cross(frame.x_axis, frame.y_axis);
    assert!(z[0].abs() <= 1e-12 && z[1].abs() <= 1e-12 && frame.origin[0].abs() <= 1e-9 && frame.origin[1].abs() <= 1e-9, "{frame:?}");
    let [[a0, a1], [v0, v1]] = f.domain;
    assert!(a0 == 0.0 && (a1 - FRAC_PI_2).abs() <= 1e-9 && v0.abs() <= 1e-9 && (v1 - 20.0).abs() <= 1e-9, "{:?}", f.domain);
    for trims in [[arc_end, end], [0.0, end]] {
        let record = quarter_cylinder_run_off(trims);
        let made = analytic::analytic(&record).expect("no cylinder, no refusal");
        assert_eq!(made.faces[0].surface, record.faces[0].surface, "{trims:?}");
    }
}

/// A 100 degree arc of a circle of radius 7 with its weights scaled along it (1, λ cos 50°, λ²:
/// the same curve at another speed) is still that circle's: the weights' ratio is cos 50°.
#[test]
fn an_extruded_arc_is_its_cylinder_however_its_weights_are_scaled() {
    let (r, half, speed) = (7.0_f64, 50.0_f64.to_radians(), 1.7_f64);
    let profile = [
        ([r * half.det_cos(), -r * half.det_sin()], 1.0),
        ([r / half.det_cos(), 0.0], speed * half.det_cos()),
        ([r * half.det_cos(), r * half.det_sin()], speed * speed),
    ];
    let record = extruded_arc(profile, 3.0);
    let made = analytic::analytic(&record).unwrap();
    let Surface::Cylinder { frame, radius } = &made.faces[0].surface else { panic!("{:?}", made.faces[0].surface) };
    assert!((radius - r).abs() <= 1e-12, "radius {radius}");
    assert!(frame.origin[0].abs() <= 1e-12 && frame.origin[2].abs() <= 1e-12, "centre {:?}", frame.origin);
}

/// Elevate the homogeneous quadratic quarter circle to degree three:
/// Q0=P0, Q1=(P0+2P1)/3, Q2=(2P1+P2)/3, Q3=P2.
/// End weights are one and the two inner weights are equal.
fn cubic_extruded_arc(non_circular: bool) -> Record {
    let r = 7.0;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quadratic = [[r, 0.0, 0.0, 1.0], [r * w, 0.0, r * w, w], [0.0, 0.0, r, 1.0]];
    let mut row = [
        quadratic[0],
        std::array::from_fn(|k| (quadratic[0][k] + 2.0 * quadratic[1][k]) / 3.0),
        std::array::from_fn(|k| (2.0 * quadratic[1][k] + quadratic[2][k]) / 3.0),
        quadratic[2],
    ];
    if non_circular {
        // Preserve symmetric weights and end points, but move the inner Cartesian
        // poles radially by changing their weights alone. This is no circular arc.
        row[1][3] *= 1.01;
        row[2][3] *= 1.01;
    }
    let mut record = extruded_arc([([r, 0.0], 1.0), ([r, r], w), ([0.0, r], 1.0)], 3.0);
    record.faces[0].surface = Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 3.0, 3.0],
        homogeneous: row.into_iter().map(|p @ [x, y, z, w]| vec![p, [x, y + 3.0 * w, z, w]]).collect(),
    };
    record
}

#[test]
fn a_non_circular_symmetric_rational_cubic_extrusion_stays_a_spline() {
    let record = cubic_extruded_arc(true);
    let made = analytic::analytic(&record).expect("a non-circular cubic must not refuse the B-rep");
    assert!(matches!(made.faces[0].surface, Surface::RationalSpline { .. }));
    assert_eq!(made.faces[0].surface, record.faces[0].surface);
}

#[test]
fn a_degree_elevated_circular_cubic_extrusion_is_its_cylinder() {
    let record = cubic_extruded_arc(false);
    let made = analytic::analytic(&record).unwrap();
    let Surface::Cylinder { radius, .. } = made.faces[0].surface else { panic!("expected a cylinder") };
    assert!((radius - 7.0).abs() <= 1e-12, "radius {radius}");
}

/// A spline face with a vertex loop stays the spline it is, even on an exact circular arc: an
/// SMLib cylinder takes no vertex loop, and the loop has no pcurve to bound a cylinder's range.
/// SMLib's fillet leaves such a loop where a blend closes to a point on a spline face; the
/// import refused the whole result ("a vertex loop on a cylinder's face"), so every fillet whose
/// result had one failed, as the base-to-pipe fillet of #30299 did. The same face without the
/// vertex loop is the cylinder, so the face reaches the cylinder test.
#[test]
fn a_spline_face_with_a_vertex_loop_stays_the_spline_it_is() {
    let (r, half) = (7.0_f64, 50.0_f64.to_radians());
    let profile = [
        ([r * half.det_cos(), -r * half.det_sin()], 1.0),
        ([r / half.det_cos(), 0.0], half.det_cos()),
        ([r * half.det_cos(), r * half.det_sin()], 1.0),
    ];
    let bare = extruded_arc(profile, 3.0);
    assert!(matches!(analytic::analytic(&bare).unwrap().faces[0].surface, Surface::Cylinder { .. }));
    let mut record = bare.clone();
    record.vertices.push(Vertex { point: [r, 1.5, 0.0], tolerance: 1e-6 });
    record.faces[0].loops.push(Loop::Vertex { vertex: 0 });
    let made = analytic::analytic(&record).expect("a vertex loop on a spline face is taken");
    assert!(matches!(made, std::borrow::Cow::Borrowed(_)), "the record goes as it is");
    assert!(matches!(made.faces[0].surface, Surface::RationalSpline { .. }), "{:?}", made.faces[0].surface);
}

/// Equal plane coefficients mean equal parameters. Projecting the domain corners back onto
/// the same rounded axes instead grows the box on each record import.
#[test]
fn a_plane_import_with_identical_axes_keeps_its_domain() {
    let (s, c) = 0.37_f64.det_sin_cos();
    for sign_u in [-1.0, 1.0] {
        for sign_v in [-1.0, 1.0] {
            let u = scale([c, s, 0.0], sign_u);
            let v = scale([-s, c, 0.0], sign_v);
            for [[u0, u1], [v0, v1]] in
                [[[0.0, 1.0], [0.0, 1.0]], [[-2.0, 18.0], [3.0, 33.0]], [[-1000.0, -3.0], [-0.25, 0.5]], [[-0.0, 1.0], [-0.0, 2.0]]]
            {
                let mut a = Arrays::default();
                plane(&mut a, [7.0, -11.0, 23.0], u, v, [[u0, u1], [v0, v1]], true).unwrap();
                assert_eq!(a.reals[&flat::FACE_PLANE_REF_DIRECTION], u);
                let z = a.reals[&flat::FACE_PLANE_AXIS].as_slice();
                assert_eq!(cross([z[0], z[1], z[2]], u), v);
                let bits = |xs: &[f64]| xs.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&a.reals[&flat::FACE_RANGE]), bits(&[u0, v0, u1, v1]));
            }
        }
    }
}

#[test]
fn a_plane_import_still_maps_scaled_and_skew_axes() {
    for (v, range) in [([0.0, 3.0, 0.0], [-4.0, 9.0, 36.0, 99.0]), ([1.0, 3.0, 0.0], [-1.0, 9.0, 69.0, 99.0])] {
        let mut a = Arrays::default();
        plane(&mut a, [7.0, -11.0, 23.0], [2.0, 0.0, 0.0], v, [[-2.0, 18.0], [3.0, 33.0]], true).unwrap();
        // X = 2u (+ v for the skew frame), Y = 3v, so these are the exact corner bounds.
        assert_eq!(a.reals[&flat::FACE_RANGE], range);
    }
}

/// #27284: periodic face angles within `[-4π, 4π]` (e.g. a cylinder on `[5, 7]` rad or a torus
/// past `2π`) keep their exact bit patterns as main did, and overshoot within `validate`'s `1e-9`
/// tolerance is not modified on either faces or arcs.
#[test]
fn periodic_angles_inside_limits_keep_exact_bits() {
    use std::f64::consts::{PI, TAU};

    // Cylinder face spanning `[5.0, 7.0]` rad (end past 2π, still inside ±4π) reaches the import
    // end-to-end with the exact same `u` bits and imports cleanly.
    let frame = |origin, x_axis, y_axis| solidcore_record::brep::Frame { origin, x_axis, y_axis };
    let r = 3.0;
    let h = 10.0;
    let (u0, u1) = (5.0_f64, 7.0_f64);
    let pt = |u: f64, z: f64| [r * u.det_cos(), r * u.det_sin(), z];
    let dummy_pcurve = Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [1.0, 0.0]] };
    let cyl_edge_defs = [
        (Curve::Circle { frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), radius: r }, [u0, u1], [0, 1], true),
        (Curve::Line { start: pt(u1, 0.0), end: pt(u1, h) }, [0.0, h], [1, 2], true),
        (Curve::Circle { frame: frame([0.0, 0.0, h], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), radius: r }, [u0, u1], [3, 2], false),
        (Curve::Line { start: pt(u0, 0.0), end: pt(u0, h) }, [0.0, h], [0, 3], false),
    ];
    let cyl_rec = Record {
        version: b::VERSION,
        tolerance: 1e-6,
        regions: vec![Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: vec![OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![Face {
            nurbs: None,
            surface: Surface::Cylinder { frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), radius: r },
            domain: [[u0, u1], [0.0, h]],
            loops: vec![Loop::Edges {
                edges: cyl_edge_defs
                    .iter()
                    .enumerate()
                    .map(|(k, (_, _, _, forward))| OrientedEdge { edge: k as u32, forward: *forward, pcurve: dummy_pcurve.clone() })
                    .collect(),
            }],
        }],
        edges: cyl_edge_defs
            .iter()
            .enumerate()
            .map(|(k, (curve, interval, verts, forward))| Edge {
                nurbs: None,
                curve: curve.clone(),
                interval: *interval,
                vertices: *verts,
                tolerance: 1e-6,
                uses: vec![EdgeUseRef { face: 0, r#loop: 0, position: k as u32, upper: !forward }],
            })
            .collect(),
        vertices: vec![
            Vertex { point: pt(u0, 0.0), tolerance: 1e-6 },
            Vertex { point: pt(u1, 0.0), tolerance: 1e-6 },
            Vertex { point: pt(u1, h), tolerance: 1e-6 },
            Vertex { point: pt(u0, h), tolerance: 1e-6 },
        ],
    };
    let ca = arrays_with_bare_uses(&cyl_rec, &HashSet::new()).unwrap();
    let cr = &ca.reals[&flat::FACE_RANGE];
    assert_eq!(cr[0].to_bits(), u0.to_bits());
    assert_eq!(cr[2].to_bits(), u1.to_bits());
    let cyl_body = crate::Brep::from_arrays(&ca).unwrap();
    assert_eq!(cyl_body.counts().unwrap(), [1, 4, 4]);

    // Torus face with both `u` and `v + tube_start` past 2π (still inside ±4π) keeps identical bits.
    let torus = torus_patch_record([2.0 * PI, 2.5 * PI], [1.75 * PI, 2.25 * PI], 0.25 * PI);
    let ta = arrays_with_bare_uses(&torus, &HashSet::new()).unwrap();
    let tr = &ta.reals[&flat::FACE_RANGE];
    assert_eq!(tr[0].to_bits(), (2.0 * PI).to_bits());
    assert_eq!(tr[1].to_bits(), (1.75 * PI + 0.25 * PI).to_bits());
    assert_eq!(tr[2].to_bits(), (2.5 * PI).to_bits());
    assert_eq!(tr[3].to_bits(), (2.25 * PI + 0.25 * PI).to_bits());
    let body = crate::Brep::from_arrays(&ta).unwrap();
    assert_eq!(body.counts().unwrap(), [1, 4, 4]);

    // Tiny overshoot already accepted by validate (`<= 2π*(1+1e-9)` on faces, `<= 2π + 1e-9` on arcs)
    // is left untrimmed, preserving exact bits; only excess past validate's limit is trimmed.
    let small_face = [0.0, TAU + 5e-10];
    let ([flo, fhi], fshift) = wrap_face_turn(small_face);
    assert_eq!((flo.to_bits(), fhi.to_bits(), fshift), (0.0_f64.to_bits(), (TAU + 5e-10).to_bits(), 0.0));
    let ([tlo, thi], tshift) = wrap_face_turn([0.0, TAU + 1e-7]);
    assert_eq!((tlo.to_bits(), thi.to_bits(), tshift), (0.0_f64.to_bits(), TAU.to_bits(), 0.0));

    let circle = Curve::Circle { frame: frame([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), radius: 2.0 };
    let ([alo, ahi], _) = turned(&circle, [0.0, TAU + 5e-10]);
    assert_eq!(alo.to_bits(), (-TAU).to_bits());
    assert_eq!(ahi.to_bits(), (TAU + 5e-10 - TAU).to_bits());
    assert!(ahi - alo > TAU);
}

/// A synthetic one-face torus patch on `u ∈ [0, π/2]`, `w = v + tube_start ∈ [0, π/2]` (mod 2π),
/// with arbitrary whole-turn offsets on `u`, `v` and `tube_start`.
fn torus_patch_record(u_domain: [f64; 2], v_domain: [f64; 2], tube_start: f64) -> Record {
    use std::f64::consts::FRAC_PI_2;
    let frame = |origin, x_axis, y_axis| solidcore_record::brep::Frame { origin, x_axis, y_axis };
    let dummy_pcurve = Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [1.0, 0.0]] };
    let vertices = vec![
        Vertex { point: [12.0, 0.0, 0.0], tolerance: 1e-6 },
        Vertex { point: [0.0, 12.0, 0.0], tolerance: 1e-6 },
        Vertex { point: [0.0, 10.0, 2.0], tolerance: 1e-6 },
        Vertex { point: [10.0, 0.0, 2.0], tolerance: 1e-6 },
    ];
    let edge_defs = [
        (Curve::Circle { frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), radius: 12.0 }, [0, 1], true),
        (Curve::Circle { frame: frame([0.0, 10.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), radius: 2.0 }, [1, 2], true),
        (Curve::Circle { frame: frame([0.0, 0.0, 2.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), radius: 10.0 }, [3, 2], false),
        (Curve::Circle { frame: frame([10.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), radius: 2.0 }, [0, 3], false),
    ];
    let edges: Vec<Edge> = edge_defs
        .iter()
        .enumerate()
        .map(|(k, (curve, verts, forward))| Edge {
            nurbs: None,
            curve: curve.clone(),
            interval: [0.0, FRAC_PI_2],
            vertices: *verts,
            tolerance: 1e-6,
            uses: vec![EdgeUseRef { face: 0, r#loop: 0, position: k as u32, upper: !forward }],
        })
        .collect();
    let oriented: Vec<OrientedEdge> = edge_defs
        .iter()
        .enumerate()
        .map(|(k, (_, _, forward))| OrientedEdge { edge: k as u32, forward: *forward, pcurve: dummy_pcurve.clone() })
        .collect();
    Record {
        version: b::VERSION,
        tolerance: 1e-6,
        regions: vec![Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: vec![OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![Face {
            nurbs: None,
            surface: Surface::Torus {
                frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                major_radius: 10.0,
                minor_radius: 2.0,
                tube_start,
            },
            domain: [u_domain, v_domain],
            loops: vec![Loop::Edges { edges: oriented }],
        }],
        edges,
        vertices,
    }
}

/// #27284: a torus face whose `v + tube_start` (or `u`) falls outside `[-4π, 4π]` wraps by whole
/// turns into `[-2π, 2π]` instead of failing flat-array validation.
#[test]
fn torus_face_with_large_tube_start_wraps_and_imports() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let cases = [
        // v + tube_start = [4π, 4.5π] (> 4π without wrapping)
        ([0.0, FRAC_PI_2], [0.5 * PI, PI], 3.5 * PI),
        // v + tube_start = [-6π, -5.5π] (< -4π without wrapping)
        ([0.0, FRAC_PI_2], [-2.5 * PI, -2.0 * PI], -3.5 * PI),
        // Both u = [4π, 4.5π] and v + tube_start = [4π, 4.5π] exceed 4π
        ([4.0 * PI, 4.5 * PI], [0.5 * PI, PI], 3.5 * PI),
    ];
    for (u_domain, v_domain, tube_start) in cases {
        let rec = torus_patch_record(u_domain, v_domain, tube_start);
        let a = arrays_with_bare_uses(&rec, &HashSet::new()).unwrap();
        let range = &a.reals[&flat::FACE_RANGE];
        let [u0, v0, u1, v1] = [range[0], range[1], range[2], range[3]];
        assert!(u0.abs() <= TAU + 1e-12 && u1.abs() <= TAU + 1e-12, "u not wrapped: [{u0}, {u1}]");
        assert!(v0.abs() <= TAU + 1e-12 && v1.abs() <= TAU + 1e-12, "v not wrapped: [{v0}, {v1}]");
        assert!(((u1 - u0) - FRAC_PI_2).abs() < 1e-12, "u span changed: {u0}..{u1}");
        assert!(((v1 - v0) - FRAC_PI_2).abs() < 1e-12, "v span changed: {v0}..{v1}");
        let body = crate::Brep::from_arrays(&a).unwrap();
        assert_eq!(body.counts().unwrap(), [1, 4, 4]);
    }
}

/// A synthetic one-face planar disk bounded by a single conic edge (circle or ellipse) on `interval`.
fn planar_conic_disk_record(curve: Curve, vertex: [f64; 3], interval: [f64; 2]) -> Record {
    let dummy_pcurve = Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [1.0, 0.0]] };
    Record {
        version: b::VERSION,
        tolerance: 1e-5,
        regions: vec![Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: vec![OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![Face {
            nurbs: None,
            surface: Surface::Plane { origin: [0.0, 0.0, 0.0], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
            domain: [[-5.0, 5.0], [-5.0, 5.0]],
            loops: vec![Loop::Edges { edges: vec![OrientedEdge { edge: 0, forward: true, pcurve: dummy_pcurve }] }],
        }],
        edges: vec![Edge {
            nurbs: None,
            curve,
            interval,
            vertices: [0, 0],
            tolerance: 1e-5,
            uses: vec![EdgeUseRef { face: 0, r#loop: 0, position: 0, upper: false }],
        }],
        vertices: vec![Vertex { point: vertex, tolerance: 1e-5 }],
    }
}

/// #27284: `turned()` clamps tiny floating-point overshoot past `2π` on circle/ellipse edges so
/// full-turn arcs pass flat-array validation, while genuinely multi-turn spans (`3 * TAU`) are
/// still rejected with the specific `"flat arrays: edge ..."` diagnostic.
#[test]
fn turned_guards_tiny_overshoot_and_rejects_multi_turn_arcs() {
    use std::f64::consts::TAU;
    let frame = solidcore_record::brep::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let circle = Curve::Circle { frame: frame.clone(), radius: 2.0 };
    let ellipse = Curve::Ellipse { frame, radii: [3.0, 2.0] };

    for curve in [&circle, &ellipse] {
        for interval in [[0.0, TAU + 1e-7], [-1e-7, TAU + 1e-7], [5.0, 5.0 + TAU + 1e-8], [-5.0 - TAU - 1e-8, -5.0]] {
            let ([lo, hi], _) = turned(curve, interval);
            assert!(hi - lo <= TAU + 1e-12, "overshoot not clamped for {interval:?}: [{lo}, {hi}]");
            assert!(lo.abs() <= TAU + 1e-12 && hi.abs() <= TAU + 1e-12, "bounds outside [-TAU, TAU] for {interval:?}: [{lo}, {hi}]");
        }
        // Truly invalid multi-turn spans must NOT be clamped.
        let ([lo, hi], _) = turned(curve, [0.0, 3.0 * TAU]);
        assert!((hi - lo - 3.0 * TAU).abs() < 1e-12, "multi-turn span was wrongly clamped: [{lo}, {hi}]");
        let ([lo, hi], _) = turned(curve, [0.0, TAU + 1e-3]);
        assert!(hi - lo > TAU + 1e-4, "non-tiny overshoot was wrongly clamped: [{lo}, {hi}]");
    }

    // End-to-end import: tiny rounding overshoot succeeds, multi-turn fails with exact diagnostic.
    for (curve, vertex) in [(circle, [2.0, 0.0, 0.0]), (ellipse, [3.0, 0.0, 0.0])] {
        for interval in [[0.0, TAU + 1e-7], [-1e-7, TAU + 1e-7]] {
            let rec = planar_conic_disk_record(curve.clone(), vertex, interval);
            let a = arrays_with_bare_uses(&rec, &HashSet::new()).unwrap();
            let body = crate::Brep::from_arrays(&a).unwrap();
            assert_eq!(body.counts().unwrap(), [1, 1, 1]);
        }
        let bad_rec = planar_conic_disk_record(curve, vertex, [0.0, 3.0 * TAU]);
        let bad_arrays = arrays_with_bare_uses(&bad_rec, &HashSet::new()).unwrap();
        let err = crate::Brep::from_arrays(&bad_arrays).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, crate::Error::Record(Unsupported::Invalid(_))), "unexpected error variant: {err:?}");
        assert!(msg.contains("flat arrays: edge 0: circle/ellipse span exceeds 2*pi"), "unexpected diagnostic: {msg}");
    }
}

#[test]
fn a_nearly_parallel_plane_keeps_its_original_normal() {
    let mut a = Arrays::default();
    plane(&mut a, [7.0, -11.0, 23.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1e-13], [[0.0, 10.0], [0.0, 30.0]], true).unwrap();
    assert_eq!(a.reals[&flat::FACE_PLANE_AXIS], [0.0, -1.0, 0.0]);
    assert_eq!(a.reals[&flat::FACE_PLANE_REF_DIRECTION], [1.0, 0.0, 0.0]);
    assert_eq!(a.reals[&flat::FACE_PLANE_Y_AXIS], [0.0, 0.0, 1.0]);
    assert_eq!(a.reals[&flat::FACE_RANGE], [0.0, 0.0, 40.0, 30.0 * 1e-13]);
}
