//! Models read into records: cadmpeg's unit cube as it is, and changed the ways a producer may
//! write the same solid (an edge's vertices the other way round, a face on a plane facing the
//! other way), and broken the ways hostile input may be. The cube is 10 mm across: 1000 mm³.
//! A prism over an ellipse's segment, built here, has its curved side on a procedural surface
//! with no solved form.

use super::*;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::FaceLoops;
use solidcore::math::det;
use std::f64::consts::{FRAC_PI_2, PI};

fn cube() -> CadIr {
    cadmpeg_ir::examples::unit_cube().unwrap()
}

fn one(ir: &CadIr) -> Solid {
    let bodies = read_bodies(ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    assert_eq!(bodies.read.len(), 1);
    bodies.read.into_iter().next().unwrap().solid
}

/// The fit of a model of the unit cube's size at its tolerance.
fn fit() -> geometry::Fit {
    geometry::Fit {
        tolerance: 1e-6,
        extent: 20.0,
    }
}

/// A solved surface read as a record surface, and whether it is reversed against CADIR's.
fn record_surface(g: &SurfaceGeometry) -> (solidcore_record::brep::Surface, bool) {
    match geometry::surface(g, fit()).unwrap() {
        Some((geometry::FaceSurface::Record(s), reversed)) => (s, reversed),
        other => panic!("{other:?}"),
    }
}

/// A surface's `∂u × ∂v` at (u, v), by central differences.
fn normal_at(f: impl Fn(f64, f64) -> [f64; 3], u: f64, v: f64) -> [f64; 3] {
    let h = 1e-6;
    let d = |p: [f64; 3], q: [f64; 3]| [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let du = d(f(u - h, v), f(u + h, v));
    let dv = d(f(u, v - h), f(u, v + h));
    [
        du[1] * dv[2] - du[2] * dv[1],
        du[2] * dv[0] - du[0] * dv[2],
        du[0] * dv[1] - du[1] * dv[0],
    ]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The record's volume: positive when its faces face out of the material.
fn volume(s: &Solid) -> f64 {
    let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
    body.volume(1e-9).unwrap()
}

#[test]
fn the_example_cube_is_a_closed_solid_record_of_its_volume() {
    let s = one(&cube());
    assert_eq!(
        (
            s.brep.faces.len(),
            s.brep.edges.len(),
            s.brep.vertices.len()
        ),
        (6, 12, 8)
    );
    assert!(!s.sheet);
    assert!(s.turned.is_empty(), "{:?}", s.turned);
    for e in &s.brep.edges {
        assert_eq!(e.uses.len(), 2);
    }
    assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
    // Each face's origin is its index in the model's faces.
    let mut origins = s.face_origin.clone();
    origins.sort_unstable();
    assert_eq!(origins, vec![0, 1, 2, 3, 4, 5]);
}

#[test]
fn cadir_lines_held_from_1_km_are_reanchored_before_pcurves_are_built() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::topology::EdgeCarrier;
    // With the producer's interval on the carrier, and with none (taken from the vertices).
    for given in [Some([1e6, 1e6 + 10.0]), None] {
        let mut ir = cube();
        for i in 0..ir.geometry.edges.len() {
            let edge = ir.geometry.edges[i].clone();
            let point = |id: &cadmpeg_ir::ids::VertexId| {
                let vertex = ir.geometry.vertices.iter().find(|v| &v.id == id).unwrap();
                ir.geometry
                    .points
                    .iter()
                    .find(|p| p.id == vertex.point)
                    .unwrap()
                    .position()
                    .get()
            };
            let (p, q) = (point(edge.start().unwrap()), point(edge.end().unwrap()));
            let (dx, dy, dz) = (q.x - p.x, q.y - p.y, q.z - p.z);
            let length = (dx * dx + dy * dy + dz * dz).sqrt();
            let d = Vector3::new(dx / length, dy / length, dz / length);
            let far = Point3::new(p.x - 1e6 * d.x, p.y - 1e6 * d.y, p.z - 1e6 * d.z);
            let id = edge.carrier.curve().unwrap().clone();
            let curve = ir.geometry.curves.iter_mut().find(|c| c.id == id).unwrap();
            curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(far, d).unwrap(),
            ));
            ir.geometry.edges[i].carrier = EdgeCarrier::new(Some(id), given).unwrap();
        }
        ir.finalize();
        let solid = one(&ir);
        for e in &solid.brep.edges {
            assert_eq!(
                e.interval[0], 0.0,
                "held from its start ({given:?}): {:?}",
                e.interval
            );
            assert!(
                (e.interval[1] - 10.0).abs() < 1e-9,
                "{given:?}: {:?}",
                e.interval
            );
        }
        solidcore_ops::record_check::validate(&solid.brep).unwrap();
        solidcore_ops::record_check::agreement(&solid.brep).unwrap();
        assert!((volume(&solid) - 1000.0).abs() < 1e-6);
    }
}

#[test]
fn an_edge_whose_vertices_are_written_the_other_way_round_is_turned_and_noted() {
    let mut ir = cube();
    let ends = ir
        .geometry
        .edges
        .first_mut()
        .unwrap()
        .ends
        .as_mut()
        .unwrap();
    std::mem::swap(&mut ends.start, &mut ends.end);
    let s = one(&ir);
    assert!(
        s.notes
            .iter()
            .any(|n| n.contains("1 edges whose vertices lie at the other ends")),
        "{:?}",
        s.notes
    );
    assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn a_face_on_a_plane_facing_the_other_way_keeps_its_side() {
    let mut ir = cube();
    let face = ir.geometry.faces.first().unwrap().clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == face.surface)
        .unwrap();
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("{:?}", surface.geometry)
    };
    let o = plane.origin().get();
    let (n, u) = (
        plane.frame().axis().as_raw(),
        plane.frame().reference().as_raw(),
    );
    let flipped = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
        Point3::new(o.x, o.y, o.z),
        Vector3::new(-n.x, -n.y, -n.z),
        Vector3::new(u.x, u.y, u.z),
    )
    .unwrap();
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(flipped));
    let f = ir.geometry.faces.first_mut().unwrap();
    f.sense = if f.sense == Sense::Forward {
        Sense::Reversed
    } else {
        Sense::Forward
    };
    let s = one(&ir);
    assert!(s.turned.is_empty(), "{:?}", s.turned);
    assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
}

/// A missing coedge is hostile input: no panic, and the face whose loop uses it is left out of an
/// open surface of the others (the refusal names that face).
#[test]
fn a_missing_coedge_leaves_its_face_out_without_a_panic() {
    let mut ir = cube();
    ir.geometry.coedges.remove(0);
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(
        s.sheet && s.brep.faces.len() == 5,
        "{} faces",
        s.brep.faces.len()
    );
    assert!(
        s.notes.iter().any(|n| n.contains("missing coedge")),
        "{:?}",
        s.notes
    );
}

/// The one failure of reading `ir`, whose one region is refused.
fn refused(ir: &CadIr) -> String {
    let bodies = read_bodies(ir, None);
    assert!(bodies.read.is_empty());
    assert_eq!(bodies.failures.len(), 1, "{:?}", bodies.failures);
    bodies.failures[0].message.clone()
}

/// A region's shells, a shell's faces and a face's loops are counted against their caps before
/// the region is read. At the shell and loop caps, the extra ids (none of them in the model) are
/// looked up and the first is missing (a missing loop leaves its face out of an open surface); at
/// the face cap, the extra faces (copies of one, on its loops) are read and the first refused for
/// a loop used twice; one past each cap, the region is refused for the count, before any is
/// looked up. Without the counts, the reader walked them all to join collapsed edges first.
#[test]
fn a_regions_shells_faces_and_loops_are_refused_past_their_caps() {
    use cadmpeg_ir::ids::{FaceId, LoopId, ShellId};
    use solidcore_record::brep::MAX_SHELLS;
    let shells = |n: usize| {
        let mut ir = cube();
        let region = ir.geometry.regions.first_mut().unwrap();
        for k in 1..n {
            region.push_shell(tid::<ShellId>("shell", k));
        }
        ir
    };
    assert!(refused(&shells(MAX_SHELLS)).contains("missing shell"));
    assert_eq!(
        refused(&shells(MAX_SHELLS + 1)),
        format!("more than {MAX_SHELLS} shells")
    );
    // CADIR states a face's shell: the shell's extra faces are copies of its first.
    let faces = |n: usize| {
        let mut ir = cube();
        let first = ir.geometry.faces.first().unwrap().clone();
        let have = ir.geometry.faces.len();
        ir.geometry
            .faces
            .extend((have..n).map(|k| cadmpeg_ir::topology::Face {
                id: tid::<FaceId>("face", k),
                ..first.clone()
            }));
        ir
    };
    assert!(refused(&faces(MAX_FACES)).ends_with("used more than once"));
    assert_eq!(
        refused(&faces(MAX_FACES + 1)),
        format!("more than {MAX_FACES} faces")
    );
    let loops = |n: usize| {
        let mut ir = cube();
        let face = ir.geometry.faces.first_mut().unwrap();
        let mut ids: Vec<LoopId> = face.loops.stated().cloned().collect();
        ids.extend((ids.len()..n).map(|k| tid::<LoopId>("loop", k)));
        face.loops = FaceLoops::unspecified(ids);
        ir
    };
    // At the loop cap the first extra loop is missing, which names its face: that face is left
    // out of an open surface of the others, as a face with a missing coedge is.
    let bodies = read_bodies(&loops(MAX_BOUNDS), None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(
        s.sheet && s.brep.faces.len() == 5,
        "{} faces",
        s.brep.faces.len()
    );
    assert!(
        s.notes.iter().any(|n| n.contains("missing loop")),
        "{:?}",
        s.notes
    );
    assert!(
        refused(&loops(MAX_BOUNDS + 1)).ends_with(&format!("with {} loops", MAX_BOUNDS + 1)),
        "{}",
        refused(&loops(MAX_BOUNDS + 1))
    );
}

/// A face stated twice in a region's shells (two records of one id), or a loop named twice by its
/// faces, refuses the region with the reason: a face is in one shell once and a loop bounds one
/// face once, so the walk over a region is no longer than the model's lists however often it
/// names one.
#[test]
fn a_face_or_loop_used_twice_in_a_region_refuses_it() {
    let mut ir = cube();
    let first = ir.geometry.faces.first().unwrap().clone();
    ir.geometry.faces.push(first);
    let m = refused(&ir);
    assert!(
        m.ends_with("used more than once") && m.starts_with("face "),
        "{m}"
    );

    let mut ir = cube();
    let face = ir.geometry.faces.first_mut().unwrap();
    let mut ids: Vec<cadmpeg_ir::ids::LoopId> = face.loops.stated().cloned().collect();
    ids.push(ids[0].clone());
    face.loops = FaceLoops::unspecified(ids);
    let m = refused(&ir);
    assert!(
        m.contains(": loop ") && m.ends_with("used more than once"),
        "{m}"
    );
}

/// A vertex 5 mm from its edges: the three faces at that corner of the cube, which one refusal
/// names, are left out of an open surface of the other three.
#[test]
fn a_vertex_far_from_its_edges_leaves_the_faces_at_it_out() {
    let mut ir = cube();
    let v = ir.geometry.vertices.first().unwrap().point.clone();
    let p = ir.geometry.points.iter_mut().find(|p| p.id == v).unwrap();
    // The point moved 5 mm along x, through its wire form.
    let mut wire = serde_json::to_value(&*p).unwrap();
    let x = wire["position"]["x"].as_f64().unwrap();
    wire["position"]["x"] = serde_json::json!(x + 5.0);
    *p = serde_json::from_value(wire).unwrap();
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    let left_out: Vec<&String> = s
        .notes
        .iter()
        .filter(|n| n.starts_with("left out: "))
        .collect();
    assert!(
        s.sheet && left_out.len() == 1 && s.brep.faces.len() == 3,
        "{} faces, {left_out:?}",
        s.brep.faces.len()
    );
    assert!(
        left_out
            .iter()
            .all(|n| n.contains("off its curve") && n.contains("3 faces that cannot be read: ")),
        "{left_out:?}"
    );
}

/// The side a record surface keeps against CADIR's, checked by the normals at one point: CADIR's
/// sphere and torus (`c + r(cos v cos u x + cos v sin u y + sin v z)` and
/// `c + (R + r cos v)(cos u x + sin u y) + r sin v z`, cadmpeg's evaluator), and the record's with
/// the radius's magnitude, each normal `∂u × ∂v`. A sphere of negative radius has CADIR's normal
/// pointing in where the record's points out, so it is reversed; a torus of negative tube radius
/// is the same surface with v moved by π, its normal away from the tube's centre either way, so it
/// keeps its side. Both signs are checked, so a reversal applied to both could not pass.
#[test]
fn a_negative_radius_turns_the_surface_side_as_the_normals_say() {
    use cadmpeg_ir::geometry::analytic::{SphereSurface, TorusSurface};
    use solidcore_record::brep::Surface as BSurface;
    type F = dyn Fn(f64, f64) -> [f64; 3];
    let (c, z, x) = (
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let (cx, cy, cz) = (c.x, c.y, c.z);
    let at = move |a: f64, b: f64, h: f64| [cx + a, cy + b, cz + h];
    let sphere = |r: f64| {
        move |u: f64, v: f64| {
            at(
                r * det::cos(v) * det::cos(u),
                r * det::cos(v) * det::sin(u),
                r * det::sin(v),
            )
        }
    };
    let torus = |r: f64| {
        move |u: f64, v: f64| {
            let ring = 20.0 + r * det::cos(v);
            at(ring * det::cos(u), ring * det::sin(u), r * det::sin(v))
        }
    };
    // ∂u × ∂v by central differences.
    let normal = |f: &F, u: f64, v: f64| {
        let h = 1e-6;
        let d = |p: [f64; 3], q: [f64; 3]| [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let du = d(f(u - h, v), f(u + h, v));
        let dv = d(f(u, v - h), f(u, v + h));
        [
            du[1] * dv[2] - du[2] * dv[1],
            du[2] * dv[0] - du[0] * dv[2],
            du[0] * dv[1] - du[1] * dv[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
    let (u, v) = (0.3, 0.4);
    let pi = std::f64::consts::PI;
    for r in [5.0, -5.0] {
        let g = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(c, z, x, r).unwrap(),
        ));
        let (s, reversed) = record_surface(&g);
        assert!(
            matches!(s, BSurface::Sphere { radius, .. } if radius == 5.0),
            "{s:?}"
        );
        // The record's point there: (u + π, −v) on the sphere of the radius's magnitude.
        let (theirs, ours) = (sphere(r), sphere(5.0));
        let (ou, ov) = if r < 0.0 { (u + pi, -v) } else { (u, v) };
        assert!(near(theirs(u, v), ours(ou, ov)), "sphere radius {r}");
        let agree = dot(normal(&theirs, u, v), normal(&ours, ou, ov)) > 0.0;
        assert_eq!(reversed, !agree, "sphere radius {r}");
        assert_eq!(reversed, r < 0.0, "sphere radius {r}");

        let g = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(c, z, x, 20.0, r).unwrap(),
        ));
        let (s, reversed) = record_surface(&g);
        assert!(
            matches!(s, BSurface::Torus { minor_radius, major_radius, .. } if minor_radius == 5.0 && major_radius == 20.0),
            "{s:?}"
        );
        // The record's point there: (u, v + π) on the tube of the radius's magnitude.
        let (theirs, ours) = (torus(r), torus(5.0));
        let ov = if r < 0.0 { v + pi } else { v };
        assert!(near(theirs(u, v), ours(u, ov)), "torus tube radius {r}");
        let agree = dot(normal(&theirs, u, v), normal(&ours, u, ov)) > 0.0;
        assert_eq!(reversed, !agree, "torus tube radius {r}");
        assert!(!reversed, "torus tube radius {r}");
    }
}

/// A NURBS surface CADIR marks `normal_reversed` is reversed against its record, whose natural
/// normal is `Pu × Pv`; one not marked is not.
#[test]
fn a_nurbs_surface_marked_normal_reversed_turns_the_side() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    for flag in [false, true] {
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let poles = NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![p(0.0, 0.0), p(0.0, 1.0)],
                vec![p(1.0, 0.0), p(1.0, 1.0)],
            ],
        };
        let g = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::new(axis(), axis(), poles, flag).unwrap(),
        ));
        let (_, reversed) = record_surface(&g);
        assert_eq!(reversed, flag);
    }
}

/// A polyline whose parameters decrease along its samples is the same map from parameter to
/// point: the point at each parameter is the sample given with it.
#[test]
fn a_polyline_with_decreasing_parameters_keeps_its_parameters() {
    use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let at = |t: f64, x: f64| PolylineVertex {
        parameter: t,
        point: Point3::new(x, 0.0, 0.0),
    };
    let samples = PolylineSamples::Parameterized {
        vertices: vec![at(2.0, 0.0), at(1.0, 4.0), at(0.0, 5.0)]
            .try_into()
            .unwrap(),
    };
    let g = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
        PolylineCurve::new(samples, 0.0).unwrap(),
    ));
    let Some(geometry::Carrier::Curve {
        curve: solidcore_record::brep::Curve::Spline { knots, points },
        periodic: false,
    }) = geometry::curve(&g, fit()).unwrap()
    else {
        panic!("not a spline")
    };
    assert_eq!(knots, vec![0.0, 0.0, 1.0, 2.0, 2.0]);
    assert_eq!(
        points,
        vec![[5.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 0.0, 0.0]]
    );
}

/// The cube's tolerances: how many edges and vertices hold more than the model's tolerance.
fn widened(s: &Solid) -> (usize, usize) {
    let tol = s.brep.tolerance;
    (
        s.brep.edges.iter().filter(|e| e.tolerance > tol).count(),
        s.brep.vertices.iter().filter(|v| v.tolerance > tol).count(),
    )
}

/// A polyline's chords stand within the chordal deflection its producer states of the curve
/// they sample: the edge on it holds that allowance (and its two vertices with it), so the record
/// does not take the chords for the curve; one past what an edge's tolerance holds is refused with
/// why (its faces left out of an open surface), and a polyline whose chords are the curve
/// (deflection 0) changes nothing.
#[test]
fn a_polylines_chordal_deflection_is_its_edges_tolerance() {
    use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let with = |deflection: f64| {
        let mut ir = cube();
        let edge = ir.geometry.edges[0].clone();
        let at = |v: &cadmpeg_ir::ids::VertexId| {
            let vertex = ir.geometry.vertices.iter().find(|x| x.id == *v).unwrap();
            let point = ir
                .geometry
                .points
                .iter()
                .find(|p| p.id == vertex.point)
                .unwrap();
            point.position().get()
        };
        let [t0, t1] = edge.param_range().unwrap().get();
        let samples = PolylineSamples::Parameterized {
            vertices: vec![
                PolylineVertex {
                    parameter: t0,
                    point: at(edge.start().unwrap()),
                },
                PolylineVertex {
                    parameter: t1,
                    point: at(edge.end().unwrap()),
                },
            ]
            .try_into()
            .unwrap(),
        };
        let curve = edge.carrier.curve().unwrap().clone();
        let c = ir
            .geometry
            .curves
            .iter_mut()
            .find(|c| c.id == curve)
            .unwrap();
        c.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
            PolylineCurve::new(samples, deflection).unwrap(),
        ));
        ir.finalize();
        ir
    };
    let s = one(&with(0.05));
    assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
    assert_eq!(widened(&s), (1, 2));
    assert!(s.brep.edges.iter().any(|e| e.tolerance >= 0.05));
    assert!(
        s.brep
            .vertices
            .iter()
            .filter(|v| v.tolerance >= 0.05)
            .count()
            == 2
    );
    assert_eq!(widened(&one(&with(0.0))), (0, 0));
    // Past what an edge's tolerance holds: refused, and as the refusal names each face on the
    // polyline, those faces are left out of an open surface of the others, the reason noted.
    let bodies = read_bodies(&with(2.0), None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(
        s.sheet && s.brep.faces.len() == 4,
        "{} faces",
        s.brep.faces.len()
    );
    assert!(
        s.notes
            .iter()
            .any(|n| n.starts_with("left out: ")
                && n.contains("more than an edge's tolerance holds")),
        "{:?}",
        s.notes
    );
}

/// A procedural surface's solved cache fitted within a tolerance its construction states is not
/// the exact surface: read as the face's surface, the face's edges (and their vertices) hold that
/// tolerance; a cache whose fit no edge's tolerance holds is refused, naming the face, which is
/// left out of an open surface; a cache stated with no fit is read as before.
#[test]
fn a_fitted_procedural_cache_is_held_to_its_fit_not_taken_as_exact() {
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::geometry::legacy_cache::{CacheContract, LegacyCache};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition as D;
    use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    let with = |fit: Option<f64>| {
        let mut ir = cube();
        let construction: cadmpeg_ir::ids::ProceduralSurfaceId = tid("procedural", 0);
        let cache = fit.map(|t| CacheContract::Legacy {
            cache: LegacyCache::try_new(t).unwrap(),
        });
        let directrix = ir.geometry.curves[0].id.clone();
        let definition = D::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                directrix,
                None,
                Vector3::new(0.0, 0.0, 1.0),
                None,
                cache,
            )
            .unwrap(),
        );
        assert_eq!(
            definition.cache_fit_tolerance().map(|t| t.get()),
            fit,
            "the construction states the fit"
        );
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            definition,
            None,
        ));
        let surface = &mut ir.geometry.surfaces[0];
        let SurfaceGeometry::Solved(plane) = surface.geometry.clone() else {
            panic!("the cube's faces are on planes")
        };
        surface.geometry = SurfaceGeometry::Procedural {
            construction,
            cache: Some(plane),
        };
        ir.finalize();
        ir
    };
    let s = one(&with(Some(0.05)));
    assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
    // The face's four edges, and their four corners.
    assert_eq!(widened(&s), (4, 4));
    assert!(s.brep.edges.iter().filter(|e| e.tolerance >= 0.05).count() == 4);
    assert_eq!(widened(&one(&with(None))), (0, 0));
    // Past what an edge's tolerance holds: the refusal names the face, which is left out of an
    // open surface of the other five, the reason noted.
    let bodies = read_bodies(&with(Some(2.0)), None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(
        s.sheet && s.brep.faces.len() == 5,
        "{} faces",
        s.brep.faces.len()
    );
    assert!(
        s.notes
            .iter()
            .any(|n| n.starts_with("left out: ") && n.contains("its solved cache")),
        "{:?}",
        s.notes
    );
}

/// A placement that scales unevenly, by however little more than rounding, is refused; a
/// rotation is taken.
#[test]
fn a_placement_scaling_unevenly_is_refused() {
    let uneven = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0 + 5e-10, 0.0],
    ];
    assert!(geometry::Similarity::of(uneven).is_err());
    let (c, s) = (0.6, 0.8);
    let turned = [[c, -s, 0.0, 3.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    assert!(geometry::Similarity::of(turned).is_ok());
}

/// The ellipse of semi-axes 10 and 6 about (1, 2, 3), in the plane of `x` = (0.6, 0, 0.8) and
/// `y` = (0, 1, 0), and its point at the angle `t`.
fn tilted_ellipse() -> (
    cadmpeg_ir::geometry::analytic::EllipseCurve,
    impl Fn(f64) -> [f64; 3],
) {
    // The axis is x × y.
    let ellipse = cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(-0.8, 0.0, 0.6),
        Vector3::new(0.6, 0.0, 0.8),
        10.0,
        6.0,
    )
    .unwrap();
    let at = |t: f64| {
        let (sin, cos) = det::sin_cos(t);
        [
            1.0 + 10.0 * cos * 0.6,
            2.0 + 6.0 * sin,
            3.0 + 10.0 * cos * 0.8,
        ]
    };
    (ellipse, at)
}

/// `source` trimmed to run from `start` to `end` (back from `end` when `sense` is false), its
/// parameter from 0, as cadmpeg's readers state it.
fn trimmed(
    source: &cadmpeg_ir::geometry::SolvedCurveGeometry,
    [start, end]: [f64; 2],
    sense: bool,
) -> cadmpeg_ir::geometry::SolvedCurveGeometry {
    use cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction;
    SubsetCurveConstruction::try_new(tid("curve", 0), [start, end], sense, None)
        .unwrap()
        .local_cache(source)
        .unwrap()
}

/// An ellipse trimmed to start off its axes, which cadmpeg states as the unit circle under a map
/// that stretches it, is read as the ellipse itself: its semi-axes 10 and 6, and each point where
/// the trimmed curve has it, `start + s` along the ellipse (`end - s` when it runs back). Under a
/// placement that turns, scales by 2 and moves it as well, the same, placed.
#[test]
fn an_ellipse_trimmed_to_start_off_its_axes_is_read_as_the_ellipse() {
    use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
    let (ellipse, at) = tilted_ellipse();
    let ellipse = SolvedCurveGeometry::Ellipse(ellipse);
    // A quarter turn about z, twice the size, moved by (5, 0, -7).
    let rows = [
        [0.0, -2.0, 0.0, 5.0],
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, -7.0],
    ];
    let placed = |[x, y, z]: [f64; 3]| [5.0 - 2.0 * y, 2.0 * x, 2.0 * z - 7.0];
    // Half a turn is π + 1 ulp: at π itself cadmpeg keeps the ellipse.
    for start in [0.5, 1.0, FRAC_PI_2, 3.0, PI.next_up(), 4.0, -0.3, 6.0, 20.0] {
        for sense in [true, false] {
            let end = start + 2.0;
            let local = trimmed(&ellipse, [start, end], sense);
            assert!(matches!(local, SolvedCurveGeometry::Transformed(_)));
            let outer = cadmpeg_ir::transform::Transform::affine(rows).unwrap();
            let moved = SolvedCurveGeometry::Transformed(
                PlacedCurve::try_new(Box::new(local.clone()), outer).unwrap(),
            );
            for (g, size) in [(local, 1.0), (moved, 2.0)] {
                let what = format!("from {start}, forward {sense}, size {size}");
                let read = geometry::curve(&CurveGeometry::Solved(g), fit()).unwrap();
                let Some(geometry::Carrier::Stretched {
                    frame,
                    radii,
                    ahead,
                }) = read
                else {
                    panic!("{what}: {read:?}")
                };
                assert!((radii[0] - 10.0 * size).abs() < 1e-13 * 20.0, "{what}");
                assert!((radii[1] - 6.0 * size).abs() < 1e-13 * 20.0, "{what}");
                assert!(dot3(frame.x_axis, frame.y_axis).abs() < 1e-15, "{what}");
                for s in [0.0, 0.7, 2.0] {
                    let (sin, cos) = det::sin_cos(s - ahead);
                    let p: [f64; 3] = std::array::from_fn(|i| {
                        frame.origin[i]
                            + radii[0] * cos * frame.x_axis[i]
                            + radii[1] * sin * frame.y_axis[i]
                    });
                    let on = at(if sense { start + s } else { end - s });
                    let want = if size == 1.0 { on } else { placed(on) };
                    for (p, want) in p.iter().zip(want) {
                        assert!((p - want).abs() < 1e-12, "{what}, at {s}: {p} vs {want}");
                    }
                }
            }
        }
    }
}

/// A map that stretches is read on a circle or ellipse alone. One that flattens the circle to a
/// segment or a point, one on another kind of curve, and one whose rounding is past the tolerance
/// (a circle 1e9 mm across, some 1e-5 mm) are refused.
#[test]
fn a_stretched_curve_that_is_no_ellipse_is_refused() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
    use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let o = Point3::new(0.0, 0.0, 0.0);
    let circle = |r| SolvedCurveGeometry::Circle(CircleCurve::try_new(o, z, x, r).unwrap());
    let read = |g, columns: [[f64; 2]; 2]| {
        let [u, w] = columns;
        let rows = [
            [u[0], w[0], 0.0, 0.0],
            [u[1], w[1], 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let t = cadmpeg_ir::transform::Transform::affine(rows).unwrap();
        let g = SolvedCurveGeometry::Transformed(PlacedCurve::try_new(Box::new(g), t).unwrap());
        geometry::curve(&CurveGeometry::Solved(g), fit())
    };
    let stretch = [[2.0, 0.0], [0.0, 1.0]];
    assert!(read(circle(1.0), stretch).is_ok());
    let line = SolvedCurveGeometry::Line(LineCurve::try_new(o, x).unwrap());
    for (g, columns, why) in [
        (circle(1.0), [[2.0, 1.0], [4.0, 2.0]], "scales unevenly"),
        (circle(1.0), [[2.0, 1.0], [0.0, 0.0]], "scales unevenly"),
        (circle(1.0), [[0.0, 0.0], [0.0, 0.0]], "scales unevenly"),
        (line, stretch, "scales unevenly"),
        (circle(5e8), stretch, "past the tolerance"),
    ] {
        match read(g, columns) {
            Err(m) => assert!(m.contains(why), "{columns:?}: {m}"),
            other => panic!("{columns:?}: {other:?}"),
        }
    }
}

/// A shell's wire edges and free vertices, which a record of faces cannot hold yet, are noted on
/// the region, and its faces still come in: the cube's six faces, and its shell's wire edge (a
/// copy of a cube edge, used by no face) and free vertex noted together, as two.
#[test]
fn a_shells_wire_edge_and_free_vertex_are_noted_and_its_faces_kept() {
    let mut ir = cube();
    let shell = ir.geometry.shells.first().unwrap().clone();
    let vertex = ir.geometry.vertices.first().unwrap().id.clone();
    let mut wire = ir.geometry.edges.first().unwrap().clone();
    wire.id = tid("edge", 0);
    ir.geometry.edges.push(wire.clone());
    let with_members = cadmpeg_ir::topology::Shell::with_members(
        shell.id.clone(),
        shell.region.clone(),
        vec![wire.id],
        vec![vertex],
    );
    *ir.geometry.shells.first_mut().unwrap() = with_members;
    let s = one(&ir);
    assert_eq!(s.brep.faces.len(), 6);
    assert_eq!(s.brep.edges.len(), 12);
    assert!((volume(&s) - 1000.0).abs() < 1e-6);
    assert!(
        s.notes
            .iter()
            .any(|n| n == "2 wire edges and free vertices of its shells left out"),
        "{:?}",
        s.notes
    );
}

/// The cube with its top face (z = 10) on a cone whose half angle is 7e-12 short of a right
/// angle, radius 1 at the face's middle, as an exporter writes a plane: the plane it is, so the
/// record has a plane there and the cube's volume. The cone's normal points down its axis, into
/// the cube, so the face's sense is reversed against it.
#[test]
fn a_cone_of_nearly_a_right_angle_is_read_as_its_plane() {
    use cadmpeg_ir::geometry::analytic::ConeSurface;
    use solidcore_record::brep::Surface as BSurface;
    let mut ir = cube();
    let top = ir
        .geometry
        .faces
        .iter()
        .position(|f| {
            let s = ir
                .geometry
                .surfaces
                .iter()
                .find(|s| s.id == f.surface)
                .unwrap();
            matches!(&s.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(p))
                if p.origin().get().z == 10.0 && p.frame().axis().as_raw().z == 1.0)
        })
        .unwrap();
    let id = ir.geometry.faces[top].surface.clone();
    let cone = ConeSurface::try_new(
        Point3::new(5.0, 5.0, 10.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
        std::f64::consts::FRAC_PI_2 - 7e-12,
    )
    .unwrap();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == id)
        .unwrap();
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone));
    ir.geometry.faces[top].sense = Sense::Reversed;
    let s = one(&ir);
    let face = s.face_origin.iter().position(|o| *o == top as u64).unwrap();
    assert!(
        matches!(s.brep.faces[face].surface, BSurface::Plane { .. }),
        "{:?}",
        s.brep.faces[face].surface
    );
    assert!(s.turned.is_empty(), "{:?}", s.turned);
    assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
}

/// A face with no loops on a sphere is the whole sphere (CADIR's form for a face of a closed
/// surface, which cadmpeg's STEP and FreeCAD readers write): the cube's shell given one such face
/// is a ball of radius 5, its volume (4/3)π·125.
#[test]
fn a_sphere_face_with_no_boundary_is_the_whole_ball() {
    use cadmpeg_ir::geometry::analytic::SphereSurface;
    let mut ir = cube();
    let face = ir.geometry.faces.first().unwrap().clone();
    // The shell's one face: CADIR states a face's shell, so its others are left out.
    ir.geometry.faces.retain(|f| f.id == face.id);
    let ball = SphereSurface::try_new(
        Point3::new(5.0, 5.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .unwrap();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == face.surface)
        .unwrap();
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(ball));
    let f = ir.geometry.faces.first_mut().unwrap();
    f.loops = FaceLoops::unspecified(Vec::new());
    f.sense = Sense::Forward;
    let s = one(&ir);
    assert_eq!(s.brep.faces.len(), 1);
    let ball = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
    assert!((volume(&s) - ball).abs() < 1e-6 * ball, "{}", volume(&s));
}

/// The cube's shell as one face with no loops on `sphere`: the whole of it.
fn whole_ball(sphere: SolvedSurfaceGeometry) -> CadIr {
    let mut ir = cube();
    let face = ir.geometry.faces.first().unwrap().clone();
    // The shell's one face: CADIR states a face's shell, so its others are left out.
    ir.geometry.faces.retain(|f| f.id == face.id);
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == face.surface)
        .unwrap();
    surface.geometry = SurfaceGeometry::Solved(sphere);
    let f = ir.geometry.faces.first_mut().unwrap();
    f.loops = FaceLoops::unspecified(Vec::new());
    f.sense = Sense::Forward;
    ir
}

/// A placement 1e-14 short of a similarity (within the 64 ulp its columns may differ by) moves a
/// sphere it places by up to 1e-14 of the sphere's size: within the tolerance on a ball of radius
/// 5, which comes in placed, and past it on one of radius 1e8, which is refused
/// with the reason. The same placement on both, so only the carrier's extent decides.
#[test]
fn a_placement_off_a_similarity_is_refused_on_a_carrier_too_large_for_its_rounding() {
    use cadmpeg_ir::geometry::PlacedSurface;
    use cadmpeg_ir::geometry::analytic::SphereSurface;
    let near = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0 + 1e-14, 0.0],
    ])
    .unwrap();
    let placed = |radius: f64| {
        let ball = SphereSurface::try_new(
            Point3::new(5.0, 5.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .unwrap();
        whole_ball(SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(SolvedSurfaceGeometry::Sphere(ball)), near).unwrap(),
        ))
    };
    let s = one(&placed(5.0));
    assert_eq!(s.brep.faces.len(), 1);
    assert!(
        matches!(s.brep.faces[0].surface, solidcore_record::brep::Surface::Sphere { radius, .. }
            if (radius - 5.0).abs() < 1e-12),
        "{:?}",
        s.brep.faces[0].surface
    );
    let bodies = read_bodies(&placed(1e8), None);
    assert!(bodies.read.is_empty());
    assert!(
        bodies.failures[0].message.contains("past the tolerance"),
        "{:?}",
        bodies.failures
    );
}

/// `diag(1, 1, 1 + 1e-14)` twice, then a uniform scale of 600, about the origin.
fn nested_placements() -> [cadmpeg_ir::transform::Transform; 3] {
    let near = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0 + 1e-14, 0.0],
    ])
    .unwrap();
    let scale = cadmpeg_ir::transform::Transform::affine([
        [600.0, 0.0, 0.0, 0.0],
        [0.0, 600.0, 0.0, 0.0],
        [0.0, 0.0, 600.0, 0.0],
    ])
    .unwrap();
    [near, near, scale]
}

/// A chain of placements is held to the tolerance as a whole. A ball of radius `r` at the origin
/// placed by [`nested_placements`] is the ellipsoid of semi-axes 600 r, 600 r and
/// 600 r (1 + 1e-14)², which the sphere of radius 600 r it is read as misses by 1.2e-11 r at its
/// poles. For r = 1e5 that is 1.2e-6 mm, past the tolerance 1e-6, though each placement alone
/// is within it (2 × 3.3e-13 × 1e5 and 1.4e-14 × 6e7 mm): refused. For r = 1e3 it is 1.2e-8 mm,
/// and the bound carried through the chain, 4e-7 mm, is within it: read.
#[test]
fn a_chain_of_placements_is_refused_when_their_rounding_together_is_past_the_tolerance() {
    use cadmpeg_ir::geometry::PlacedSurface;
    use cadmpeg_ir::geometry::analytic::SphereSurface;
    let placed = |radius: f64| {
        let ball = SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .unwrap();
        let mut g = SolvedSurfaceGeometry::Sphere(ball);
        for t in nested_placements() {
            g = SolvedSurfaceGeometry::Transformed(PlacedSurface::try_new(Box::new(g), t).unwrap());
        }
        whole_ball(g)
    };
    let small = placed(1e3);
    assert_eq!(tolerance(&small), 1e-6);
    let s = one(&small);
    assert!(
        matches!(s.brep.faces[0].surface, solidcore_record::brep::Surface::Sphere { radius, .. }
            if (radius - 6e5).abs() < 1e-9),
        "{:?}",
        s.brep.faces[0].surface
    );
    let bodies = read_bodies(&placed(1e5), None);
    assert!(bodies.read.is_empty());
    assert!(
        bodies.failures[0].message.contains("past the tolerance"),
        "{:?}",
        bodies.failures
    );
}

/// The same for a curve: a circle of radius `r` about the x axis at the origin, placed by
/// [`nested_placements`], is the ellipse of semi-axes 600 r along y and 600 r (1 + 1e-14)² along
/// z, which the circle of radius 600 r it is read as misses by 1.2e-11 r at its top. Each
/// placement alone is within the tolerance for r = 1e5, but the chain is not: refused. Read for
/// r = 1e3.
#[test]
fn a_chain_of_placements_on_a_curve_is_held_to_the_tolerance_as_a_whole() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
    let placed = |radius: f64| {
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            radius,
        )
        .unwrap();
        let mut g = SolvedCurveGeometry::Circle(circle);
        for t in nested_placements() {
            g = SolvedCurveGeometry::Transformed(PlacedCurve::try_new(Box::new(g), t).unwrap());
        }
        geometry::curve(&CurveGeometry::Solved(g), fit())
    };
    match placed(1e3) {
        Ok(Some(geometry::Carrier::Curve {
            curve: solidcore_record::brep::Curve::Circle { frame, radius },
            ..
        })) => {
            assert!((radius - 6e5).abs() < 1e-9, "{radius}");
            assert_eq!(frame.origin, [0.0; 3]);
        }
        other => panic!("{other:?}"),
    }
    match placed(1e5) {
        Err(m) => assert!(m.contains("past the tolerance"), "{m}"),
        other => panic!("{other:?}"),
    }
}

/// A chain of placements is compared with the tolerance in the model's frame, not in each of its
/// own. A ball of radius 1e8 placed by `diag(1, 1, 1 + 1e-14)` alone is refused (its bound is
/// 3.3e-5 mm); scaled by 1e-3 after that, the bound in the model is 3.5e-8 mm, and it is read as
/// the sphere of radius 1e5. A placement that grows the bound past the tolerance after an inner
/// one still refuses it: the ball of radius 1e5 placed by 600 after two near ones (as in
/// [`a_chain_of_placements_is_refused_when_their_rounding_together_is_past_the_tolerance`]).
/// Inside the scale, the model's extent is taken back through it: a parabola `f t² z + 2 f t x`
/// placed by the near map three times and then scaled by 1e-3, used out to 5e7 mm in a model, is
/// used out to 5e10 in the frame inside the scale, where the near maps stretch it by up to
/// 3e-14 of that along z: 1.5e-6 mm in the model, past the tolerance, so refused. (Bounded over
/// the model's extent in that frame instead, its near maps would add 5e-8 mm and the scale
/// 7e-7: read.) Within 20 mm, read.
#[test]
fn a_chain_of_placements_is_held_to_the_tolerance_in_the_models_frame() {
    use cadmpeg_ir::geometry::PlacedSurface;
    use cadmpeg_ir::geometry::analytic::{ParabolaCurve, SphereSurface};
    use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
    let [near, _, _] = nested_placements();
    let shrink = cadmpeg_ir::transform::Transform::affine([
        [1e-3, 0.0, 0.0, 0.0],
        [0.0, 1e-3, 0.0, 0.0],
        [0.0, 0.0, 1e-3, 0.0],
    ])
    .unwrap();
    let ball = |placements: &[cadmpeg_ir::transform::Transform]| {
        let ball = SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1e8,
        )
        .unwrap();
        let mut g = SolvedSurfaceGeometry::Sphere(ball);
        for t in placements {
            g = SolvedSurfaceGeometry::Transformed(
                PlacedSurface::try_new(Box::new(g), *t).unwrap(),
            );
        }
        geometry::surface(&SurfaceGeometry::Solved(g), fit())
    };
    match ball(&[near]) {
        Err(m) => assert!(m.contains("past the tolerance"), "{m}"),
        other => panic!("{other:?}"),
    }
    match ball(&[near, shrink]) {
        Ok(Some((
            geometry::FaceSurface::Record(solidcore_record::brep::Surface::Sphere {
                radius, ..
            }),
            false,
        ))) => assert!((radius - 1e5).abs() < 1e-9, "{radius}"),
        other => panic!("{other:?}"),
    }
    let parabola = |extent: f64| {
        let p = ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            1.0,
        )
        .unwrap();
        let mut g = SolvedCurveGeometry::Parabola(p);
        for t in [near, near, near, shrink] {
            g = SolvedCurveGeometry::Transformed(PlacedCurve::try_new(Box::new(g), t).unwrap());
        }
        let fit = geometry::Fit {
            tolerance: 1e-6,
            extent,
        };
        geometry::curve(&CurveGeometry::Solved(g), fit)
    };
    match parabola(20.0) {
        Ok(Some(geometry::Carrier::Parabola { focal, .. })) => {
            assert!((focal - 1e-3).abs() < 1e-15, "{focal}")
        }
        other => panic!("{other:?}"),
    }
    match parabola(5e7) {
        Err(m) => assert!(m.contains("past the tolerance"), "{m}"),
        other => panic!("{other:?}"),
    }
}

/// A placed line's bound counts the rounding of its direction. The line along x through the
/// origin, turned by 2^-31 about z and moved to (0, 2^23, 0), is `(0, 2^23, 0) + t (1, 2^-31, 0)`;
/// the record holds it by that start and the end `start + (1, 2^-31, 0)`, whose y rounds to
/// 2^23, so the line it holds is level and misses the placed one by 2^-31 t: 4.9e-4 mm at
/// t = 2^20, a point within 1e7 mm of the origin. The map's own rounding is under 3e-7
/// mm there, but the direction's is past the tolerance: refused. Moved to (0, 1, 0) instead, the
/// end's rounding is an ulp of 1 and the line is read.
#[test]
fn a_placed_lines_bound_counts_the_rounding_of_its_direction() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
    let placed = |y: f64| {
        let line =
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap();
        let (c, s) = (1.0, det::powi(2f64, -31));
        let turn = cadmpeg_ir::transform::Transform::affine([
            [c, -s, 0.0, 0.0],
            [s, c, 0.0, y],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let g = SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(Box::new(SolvedCurveGeometry::Line(line)), turn).unwrap(),
        );
        let fit = geometry::Fit {
            tolerance: 1e-6,
            extent: 1e7,
        };
        geometry::curve(&CurveGeometry::Solved(g), fit)
    };
    match placed(1.0) {
        Ok(Some(geometry::Carrier::Curve {
            curve: solidcore_record::brep::Curve::Line { start, end },
            ..
        })) => {
            assert_eq!(start, [0.0, 1.0, 0.0]);
            assert_eq!(end[0], 1.0);
        }
        other => panic!("{other:?}"),
    }
    match placed(det::powi(2f64, 23)) {
        Err(m) => assert!(m.contains("past the tolerance"), "{m}"),
        other => panic!("{other:?}"),
    }
}

/// A sheet square 10 mm across bounded by two edges on one periodic spline (the degree-one square
/// on knots -1..5, period 4), one of them over [3.5, 4.5], past the spline's range and across its
/// seam at the corner (0, 0, 0): read through the reader, its edges meet their vertices and the
/// square's area is 100 mm².
#[test]
fn an_edge_across_a_periodic_splines_seam_is_read_with_its_points() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface};
    use cadmpeg_ir::topology::{Body, EdgeCarrier, LoopRing, Point, Region, Vertex};
    let mut ir = CadIr::empty();
    for (i, c) in [[0.0, 5.0, 0.0], [5.0, 0.0, 0.0]].iter().enumerate() {
        let at = cadmpeg_ir::units::FinitePoint3::new(Point3::new(c[0], c[1], c[2])).unwrap();
        ir.geometry
            .points
            .push(Point::new(tid("point", i), at, None));
        ir.geometry.vertices.push(Vertex {
            id: tid("vertex", i),
            point: tid("point", i),
            tolerance: None,
        });
    }
    let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let square = NurbsCurve::new(
        1,
        vec![-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
        NurbsPoles3::Polynomial {
            points: vec![
                p(0.0, 0.0),
                p(10.0, 0.0),
                p(10.0, 10.0),
                p(0.0, 10.0),
                p(0.0, 0.0),
            ],
        },
        true,
    )
    .unwrap();
    ir.geometry.curves.push(Curve {
        id: tid("curve", 0),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(square)),
        parameter_range: None,
        source_object: None,
    });
    // (interval, start, end): down the left side and along the bottom across the seam, then
    // the rest of the way round.
    for (i, (interval, a, z)) in [([3.5, 4.5], 0, 1), ([0.5, 3.5], 1, 0)]
        .into_iter()
        .enumerate()
    {
        ir.geometry.edges.push(cadmpeg_ir::topology::Edge {
            id: tid("edge", i),
            carrier: EdgeCarrier::new(Some(tid("curve", 0)), Some(interval)).unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds {
                start: tid("vertex", a),
                end: tid("vertex", z),
            }),
            tolerance: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: tid("coedge", i),
            owner_loop: tid("loop", 0),
            edge: tid("edge", i),
            radial_next: tid("coedge", i),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.surfaces.push(Surface {
        id: tid("surface", 0),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    ir.geometry.loops.push(cadmpeg_ir::topology::Loop {
        id: tid("loop", 0),
        face: tid("face", 0),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![tid("coedge", 0), tid("coedge", 1)], Vec::new()).unwrap(),
        ),
    });
    ir.geometry.faces.push(Face {
        id: tid("face", 0),
        shell: tid("shell", 0),
        surface: tid("surface", 0),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![tid("loop", 0)]),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry
        .shells
        .push(Shell::new(tid("shell", 0), tid("region", 0)));
    ir.geometry.regions.push(Region::new(
        tid("region", 0),
        tid("body", 0),
        vec![tid("shell", 0)],
    ));
    ir.geometry.bodies.push(Body {
        id: tid("body", 0),
        kind: BodyKind::Sheet,
        transform: None,
        name: Some("square".into()),
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    let s = one(&ir);
    assert_eq!(
        (
            s.brep.faces.len(),
            s.brep.edges.len(),
            s.brep.vertices.len()
        ),
        (1, 2, 2)
    );
    let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
    let area = body.area(1e-9).unwrap();
    assert!((area - 100.0).abs() < 1e-6, "{area}");
}

/// The cube with one corner split into two vertices at its point, joined by an edge on `curve`
/// (none, or one the model holds) in both loops that pass there.
fn cube_with_a_corner_split(curve: Option<cadmpeg_ir::geometry::SolvedCurveGeometry>) -> CadIr {
    use cadmpeg_ir::geometry::{Curve, CurveGeometry};
    use cadmpeg_ir::ids::{CoedgeId, EdgeId, VertexId};
    use cadmpeg_ir::topology::{EdgeCarrier, LoopRing, Vertex};
    let mut ir = cube();
    let curve = curve.map(|g| {
        let id: cadmpeg_ir::ids::CurveId = tid("curve", 0);
        ir.geometry.curves.push(Curve {
            id: id.clone(),
            geometry: CurveGeometry::Solved(g),
            parameter_range: None,
            source_object: None,
        });
        id
    });
    let first = ir.geometry.edges.first().unwrap().clone();
    let a = first.start().unwrap().clone();
    let point = ir
        .geometry
        .vertices
        .iter()
        .find(|v| v.id == a)
        .unwrap()
        .point
        .clone();
    let split: VertexId = tid("vertex", 0);
    ir.geometry.vertices.push(Vertex {
        id: split.clone(),
        point,
        tolerance: None,
    });
    ir.geometry
        .edges
        .first_mut()
        .unwrap()
        .ends
        .as_mut()
        .unwrap()
        .start = split.clone();
    let collapsed: EdgeId = tid("edge", 0);
    ir.geometry.edges.push(cadmpeg_ir::topology::Edge {
        id: collapsed.clone(),
        carrier: EdgeCarrier::new(curve, None).unwrap(),
        ends: Some(cadmpeg_ir::topology::EdgeEnds {
            start: a,
            end: split,
        }),
        tolerance: None,
    });
    // In each loop through the first edge, a use of the collapsed edge where the loop passes
    // the corner: before the edge's use when that runs from the corner, else after it.
    let uses: Vec<Coedge> = ir
        .geometry
        .coedges
        .iter()
        .filter(|c| c.edge == first.id)
        .cloned()
        .collect();
    assert_eq!(uses.len(), 2);
    let ids: [CoedgeId; 2] = [tid("coedge", 0), tid("coedge", 1)];
    for (k, c) in uses.iter().enumerate() {
        ir.geometry.coedges.push(Coedge {
            id: ids[k].clone(),
            owner_loop: c.owner_loop.clone(),
            edge: collapsed.clone(),
            radial_next: ids[1 - k].clone(),
            sense: c.sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
        let lp = ir
            .geometry
            .loops
            .iter_mut()
            .find(|l| l.id == c.owner_loop)
            .unwrap();
        let LoopBoundary::Ring(ring) = &lp.boundary else {
            panic!("{:?}", lp.boundary)
        };
        let mut ring: Vec<CoedgeId> = ring.coedges().to_vec();
        let at = ring.iter().position(|x| *x == c.id).unwrap();
        let at = if c.sense == Sense::Forward {
            at
        } else {
            at + 1
        };
        ring.insert(at, ids[k].clone());
        lp.boundary = LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap());
    }
    ir
}

/// A curve-less edge between two vertices at one point collapses, and the loops through it run on
/// from the one vertex the two are: the cube with one corner split into two vertices at its
/// point, joined by such an edge in both loops that pass there, is still the cube. So it is when
/// the edge is on a degenerate curve (a point), placed or not, as a seam or pole collapses one.
#[test]
fn an_edge_collapsed_between_two_vertices_at_one_point_keeps_its_loops_closed() {
    use cadmpeg_ir::geometry::analytic::DegenerateCurve;
    use cadmpeg_ir::geometry::{PlacedCurve, SolvedCurveGeometry};
    let point = SolvedCurveGeometry::Degenerate(
        DegenerateCurve::try_new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
    );
    let moved = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let placed = SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(point.clone()), moved).unwrap(),
    );
    for curve in [None, Some(point), Some(placed)] {
        let s = one(&cube_with_a_corner_split(curve.clone()));
        assert_eq!(
            (
                s.brep.faces.len(),
                s.brep.edges.len(),
                s.brep.vertices.len()
            ),
            (6, 12, 8),
            "{curve:?}"
        );
        assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
    }
}

/// Vertices joined one after another (as many collapsed edges into one vertex from different
/// ones join them: each end under its start) are walked to the vertex they are once: after one
/// walk from the first, every one of them points straight at it, so no later walk is longer
/// than a step, and the vertex found is the same.
#[test]
fn a_chain_of_joined_vertices_is_walked_once() {
    let ir = cube();
    let model = Model::of(&ir);
    let mut b = Builder {
        model: &model,
        asm: Assembly::new(1e-6, None),
        vertices: HashMap::new(),
        joined: HashMap::new(),
        edges: HashMap::new(),
    };
    let ids: Vec<String> = (0..64).map(|i| format!("v{i}")).collect();
    for w in ids.windows(2) {
        b.joined.insert(w[0].as_str(), w[1].as_str());
    }
    let last = ids[63].as_str();
    assert_eq!(b.joined_to(ids[0].as_str()), last);
    for id in &ids[..63] {
        assert_eq!(b.joined.get(id.as_str()), Some(&last), "{id}");
    }
    assert_eq!(b.joined_to(ids[0].as_str()), last);
    assert_eq!(b.joined_to(ids[31].as_str()), last);
    assert_eq!(b.joined_to(last), last);
}

/// A coedge with a 3D curve of its own in place of its edge's is refused with the reason, rather
/// than being built on the edge's curve: its face is left out of an open surface of the others
/// (the refusal names that face).
#[test]
fn a_coedge_on_a_curve_of_its_own_leaves_its_face_out() {
    let mut ir = cube();
    let curve = ir.geometry.curves.first().unwrap().id.clone();
    let c = ir.geometry.coedges.first_mut().unwrap();
    c.use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
        curve,
        parameter_range: cadmpeg_ir::topology::ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(
        s.sheet && s.brep.faces.len() == 5,
        "{} faces",
        s.brep.faces.len()
    );
    assert!(
        s.notes
            .iter()
            .any(|n| n.starts_with("left out: ") && n.contains("a 3D curve of its own")),
        "{:?}",
        s.notes
    );
}

/// An id of kind `kind` with key `key`, in a namespace of these tests.
fn tid<T: TryFrom<String>>(kind: &str, key: usize) -> T
where
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:segment:{kind}#{key}")).unwrap()
}

/// A prism over the segment of the ellipse `(10 cos t, 6 sin t)` cut off by the chord x = 5
/// (the ellipse from −60° round its parameter's origin to +60°), 5 mm tall: its curved side on
/// `side`, a procedural surface with no solved form, its face's sense `sense`.
fn segment_prism(
    side: impl FnOnce(
        cadmpeg_ir::ids::CurveId,
    ) -> cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
    sense: Sense,
) -> CadIr {
    use cadmpeg_ir::geometry::analytic::{EllipseCurve, LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, Surface,
    };
    use cadmpeg_ir::topology::{
        Body, Coedge, EdgeCarrier, FaceLoops, LoopRing, Point, Region, Vertex,
    };
    let (b, h) = (6.0, 5.0);
    let s = det::sin(std::f64::consts::FRAC_PI_3);
    let corners = [
        [5.0, -b * s, 0.0],
        [5.0, b * s, 0.0],
        [5.0, b * s, h],
        [5.0, -b * s, h],
    ];
    let mut ir = CadIr::empty();
    for (i, c) in corners.iter().enumerate() {
        let at = cadmpeg_ir::units::FinitePoint3::new(Point3::new(c[0], c[1], c[2])).unwrap();
        ir.geometry
            .points
            .push(Point::new(tid("point", i), at, None));
        ir.geometry.vertices.push(Vertex {
            id: tid("vertex", i),
            point: tid("point", i),
            tolerance: None,
        });
    }
    // Curves 0 and 1: the ellipse at the bottom and the top; then a line per straight edge.
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let mut curves = Vec::new();
    for c in [0.0, h] {
        curves.push(SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(Point3::new(0.0, 0.0, c), z, x, 10.0, b).unwrap(),
        ));
    }
    // Edges: (curve, interval, start, end): the two arcs, the chords low and high, the rises
    // at +y and −y.
    let third = std::f64::consts::FRAC_PI_3;
    let mut edges = vec![(0, [-third, third], 0, 1), (1, [-third, third], 3, 2)];
    for (a, z) in [(1, 0), (2, 3), (1, 2), (0, 3)] {
        let (p, q) = (corners[a], corners[z]);
        let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        curves.push(SolvedCurveGeometry::Line(
            LineCurve::try_new(
                Point3::new(p[0], p[1], p[2]),
                Vector3::new(d[0] / len, d[1] / len, d[2] / len),
            )
            .unwrap(),
        ));
        edges.push((curves.len() - 1, [0.0, len], a, z));
    }
    for (i, g) in curves.into_iter().enumerate() {
        ir.geometry.curves.push(Curve {
            id: tid("curve", i),
            geometry: CurveGeometry::Solved(g),
            parameter_range: None,
            source_object: None,
        });
    }
    for (i, (c, interval, a, z)) in edges.into_iter().enumerate() {
        ir.geometry.edges.push(cadmpeg_ir::topology::Edge {
            id: tid("edge", i),
            carrier: EdgeCarrier::new(Some(tid("curve", c)), Some(interval)).unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds {
                start: tid("vertex", a),
                end: tid("vertex", z),
            }),
            tolerance: None,
        });
    }
    // Faces: bottom, top, the flat side on the chord, the curved side; each ring
    // counter-clockwise about the face's outward normal.
    let plane = |o: [f64; 3], n: [f64; 3], u: [f64; 3]| {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(o[0], o[1], o[2]),
                Vector3::new(n[0], n[1], n[2]),
                Vector3::new(u[0], u[1], u[2]),
            )
            .unwrap(),
        ))
    };
    let procedural: cadmpeg_ir::ids::ProceduralSurfaceId = tid("procedural", 0);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        procedural.clone(),
        side(tid("curve", 0)),
        None,
    ));
    let faces = [
        (
            plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
            Sense::Forward,
            vec![(0, false), (2, false)],
        ),
        (
            plane([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            Sense::Forward,
            vec![(1, true), (3, true)],
        ),
        (
            plane([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            Sense::Forward,
            vec![(2, true), (5, true), (3, false), (4, false)],
        ),
        (
            SurfaceGeometry::Procedural {
                construction: procedural,
                cache: None,
            },
            sense,
            vec![(0, true), (4, true), (1, false), (5, false)],
        ),
    ];
    let mut uses: HashMap<String, Vec<String>> = HashMap::new();
    for (f, (geometry, sense, ring)) in faces.into_iter().enumerate() {
        ir.geometry.surfaces.push(Surface {
            id: tid("surface", f),
            geometry,
            source_object: None,
        });
        let coedges: Vec<cadmpeg_ir::ids::CoedgeId> =
            (0..ring.len()).map(|k| tid("coedge", 10 * f + k)).collect();
        for (k, (e, forward)) in ring.into_iter().enumerate() {
            uses.entry(tid::<cadmpeg_ir::ids::EdgeId>("edge", e).to_string())
                .or_default()
                .push(coedges[k].to_string());
            ir.geometry.coedges.push(Coedge {
                id: coedges[k].clone(),
                owner_loop: tid("loop", f),
                edge: tid("edge", e),
                radial_next: coedges[k].clone(),
                sense: if forward {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
                pcurves: Vec::new(),
                use_curve: None,
            });
        }
        ir.geometry.loops.push(cadmpeg_ir::topology::Loop {
            id: tid("loop", f),
            face: tid("face", f),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                LoopRing::new(coedges, Vec::new()).unwrap(),
            ),
        });
        ir.geometry.faces.push(Face {
            id: tid("face", f),
            shell: tid("shell", 0),
            surface: tid("surface", f),
            sense,
            loops: FaceLoops::unspecified(vec![tid("loop", f)]),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    // Each edge's two coedges partner each other.
    for c in &mut ir.geometry.coedges {
        let pair = &uses[c.edge.as_str()];
        if let Some(other) = pair.iter().find(|o| **o != c.id.to_string()) {
            c.radial_next = cadmpeg_ir::ids::CoedgeId::try_from(other.clone()).unwrap();
        }
    }
    ir.geometry
        .shells
        .push(Shell::new(tid("shell", 0), tid("region", 0)));
    ir.geometry.regions.push(Region::new(
        tid("region", 0),
        tid("body", 0),
        vec![tid("shell", 0)],
    ));
    ir.geometry.bodies.push(Body {
        id: tid("body", 0),
        kind: BodyKind::Solid,
        transform: None,
        name: Some("segment".into()),
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

/// The segment prism's curved side as the ellipse swept up (a linear sweep, its normal
/// ∂ellipse × up out of the prism) or as an extrusion down (its normal into the prism, so the
/// face's sense is reversed), neither with a solved form: each is read by its definition, its
/// profile bounded to the narrow segment it covers (not wrapped round the ellipse from the
/// parameter's origin), and the prism has the segment's volume: the circle's segment (r = 10,
/// 120°) scaled by 6/10 across the chord.
#[test]
fn an_extruded_ellipse_without_a_solved_form_is_read_by_its_definition() {
    use cadmpeg_ir::geometry::legacy_cache::CacheContract;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition as D;
    use cadmpeg_ir::geometry::surface_payloads::{
        ExtrusionSurfaceConstruction, LinearSweepSurfaceConstruction,
    };
    let up = |c| {
        D::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(c, Vector3::new(0.0, 0.0, 5.0)).unwrap(),
        )
    };
    let down = |c| {
        D::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                c,
                None,
                Vector3::new(0.0, 0.0, -1.0),
                None,
                CacheContract::from_form(None),
            )
            .unwrap(),
        )
    };
    let theta = 2.0 * std::f64::consts::FRAC_PI_3;
    let expected = 0.6 * 50.0 * (theta - det::sin(theta)) * 5.0;
    for (name, ir) in [
        ("up", segment_prism(up, Sense::Forward)),
        ("down", segment_prism(down, Sense::Reversed)),
    ] {
        let s = one(&ir);
        assert_eq!(
            (
                s.brep.faces.len(),
                s.brep.edges.len(),
                s.brep.vertices.len()
            ),
            (4, 6, 4),
            "{name}"
        );
        assert!(s.turned.is_empty(), "{name}: {:?}", s.turned);
        let v = volume(&s);
        assert!(
            (v - expected).abs() < 1e-6 * expected,
            "{name}: {v} vs {expected}"
        );
    }
}

/// The segment prism with its top arc trimmed out of the ellipse at −60°, so that its parameter
/// runs from 0 to 120°, is the same closed prism, read as it is and with its edge moved onto the
/// exact ellipse for a writer ([`restate_stretched_ellipses`]).
#[test]
fn a_prism_with_a_trimmed_ellipse_edge_is_closed() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition as D;
    use cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let up = |c| {
        D::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(c, Vector3::new(0.0, 0.0, 5.0)).unwrap(),
        )
    };
    let mut ir = segment_prism(up, Sense::Forward);
    let third = std::f64::consts::FRAC_PI_3;
    let (curve, edge): (cadmpeg_ir::ids::CurveId, cadmpeg_ir::ids::EdgeId) =
        (tid("curve", 1), tid("edge", 1));
    let top = ir.geometry.curves.iter_mut().find(|c| c.id == curve);
    let geometry = &mut top.unwrap().geometry;
    let local = trimmed(geometry.solved().unwrap(), [-third, third], true);
    assert!(matches!(local, SolvedCurveGeometry::Transformed(_)));
    *geometry = CurveGeometry::Solved(local);
    let arc = ir.geometry.edges.iter_mut().find(|e| e.id == edge).unwrap();
    arc.carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(curve), Some([0.0, 2.0 * third])).unwrap();
    let mut restated = ir.clone();
    restate_stretched_ellipses(&mut restated);
    let arc = restated.geometry.edges.iter().find(|e| e.id == edge);
    // From −60° to 60° of the ellipse, which CADIR has from 300° to 420°.
    let [from, to] = arc.unwrap().param_range().unwrap().get();
    assert!((from - 5.0 * third).abs() < 1e-14 * 10.0, "{from}");
    assert!((to - 7.0 * third).abs() < 1e-14 * 10.0, "{to}");
    let on = arc.unwrap().curve().unwrap();
    let on = restated.geometry.curves.iter().find(|c| c.id == *on);
    assert!(matches!(
        on.unwrap().geometry.solved(),
        Some(SolvedCurveGeometry::Ellipse(_))
    ));
    let theta = 2.0 * third;
    let expected = 0.6 * 50.0 * (theta - det::sin(theta)) * 5.0;
    for (name, ir) in [("as it is", &ir), ("restated", &restated)] {
        let s = one(ir);
        assert_eq!((s.brep.faces.len(), s.brep.edges.len()), (4, 6), "{name}");
        let v = volume(&s);
        assert!(
            (v - expected).abs() < 1e-6 * expected,
            "{name}: {v} vs {expected}"
        );
    }
}

/// An interval moved onto a restated ellipse starts within the first turn, its length kept: 2.0 to
/// 3.5 less π wraps to the end of the turn, a start a rounding either side of a whole turn is 0,
/// and one within the turn stays.
#[test]
fn an_interval_on_a_restated_ellipse_starts_in_the_first_turn() {
    let tau = 2.0 * PI;
    for (interval, ahead, want) in [
        ([2.0, 3.5], PI, [2.0 + PI, 3.5 + PI]),
        ([0.0, 1.5], 2.0, [tau - 2.0, tau - 0.5]),
        ([3.0, 4.0], 1.0, [2.0, 3.0]),
        ([20.0, 21.0], 1.0, [19.0 - 3.0 * tau, 20.0 - 3.0 * tau]),
        ([1.0, 2.0], 1f64.next_up(), [0.0, 1.0]),
        ([1f64.next_up(), 2.0], 1.0, [0.0, 1.0]),
        ([tau.next_down(), 7.0], 0.0, [0.0, 7.0 - tau]),
    ] {
        let got = geometry::first_turn(interval, ahead);
        assert!((0.0..tau).contains(&got[0]), "{interval:?}: {got:?}");
        assert!(want[0] != 0.0 || got[0] == 0.0, "{interval:?}: {got:?}");
        for (got, want) in got.iter().zip(want) {
            assert!((got - want).abs() < 1e-14, "{interval:?}: {got} vs {want}");
        }
    }
}

/// A procedural revolution's normal against the definition's own (∂angle × ∂directrix): a
/// revolution about an axis and a native one `transposed` run u round the axis, as the
/// definition does; a native one not transposed runs u along the directrix, the other way.
#[test]
fn a_procedural_revolution_states_its_normal_against_the_definitions() {
    use cadmpeg_ir::geometry::legacy_cache::CacheContract;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition as D;
    use cadmpeg_ir::geometry::surface_payloads::{
        AxisRevolutionSurfaceConstruction, RevolutionSurfaceConstruction,
    };
    use solidcore_record::brep::Curve as BCurve;
    let profile = || geometry::Carrier::Curve {
        curve: BCurve::Line {
            start: [10.0, 0.0, 0.0],
            end: [10.0, 0.0, 1.0],
        },
        periodic: false,
    };
    let origin = cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap();
    let axis = cadmpeg_ir::units::UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let about = D::AxisRevolution(AxisRevolutionSurfaceConstruction::from_parts(
        tid("curve", 0),
        origin,
        axis,
    ));
    let native = |transposed| {
        D::Revolution(
            RevolutionSurfaceConstruction::try_new(
                tid("curve", 0),
                (origin, axis),
                [0.0, std::f64::consts::TAU],
                None,
                None,
                transposed,
                CacheContract::from_form(None),
            )
            .unwrap(),
        )
    };
    for (d, reversed) in [(about, false), (native(true), false), (native(false), true)] {
        let (definition, got) = geometry::swept(&d, profile()).unwrap();
        assert!(
            matches!(
                definition,
                solidcore_step::assembly::SweptSurface::Revolution {
                    axis: [0.0, 0.0, 1.0],
                    ..
                }
            ),
            "{definition:?}"
        );
        assert_eq!(got, reversed, "{d:?}");
    }
}

/// A body placed by a scale, or by a mirror, is refused with the reason rather than read where
/// it is: its geometry would otherwise be at the wrong size or place. A rigid placement moves it.
#[test]
fn a_body_placed_by_a_scale_or_mirror_is_refused_and_a_rigid_one_moves_it() {
    let placed = |rows: [[f64; 4]; 3]| {
        let mut ir = cube();
        ir.geometry.bodies.first_mut().unwrap().transform =
            Some(cadmpeg_ir::transform::Transform::affine(rows).unwrap());
        read_bodies(&ir, None)
    };
    for rows in [
        [
            [2.0, 0.0, 0.0, 100.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
        ],
        [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    ] {
        let b = placed(rows);
        assert!(b.read.is_empty(), "{rows:?}");
        assert!(
            b.failures[0].message.starts_with("its placement:"),
            "{:?}",
            b.failures
        );
    }
    let b = placed([
        [1.0, 0.0, 0.0, 100.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    assert_eq!(b.read.len(), 1);
    assert_eq!(
        b.read[0].placement.map(|m| m[3]),
        Some([100.0, 0.0, 0.0, 1.0])
    );
}

/// A solid refused for one face (its plane moved 5 mm off its edges) comes in as an open surface
/// of its other faces, as the STEP reader brings in a solid it cannot close: the record says why
/// it is open and which face was left out, and the face is only left out because the refusal
/// names it.
#[test]
fn a_solid_refused_for_one_face_comes_in_as_an_open_surface_of_the_others() {
    let mut ir = cube();
    let face = ir.geometry.faces.first().unwrap().clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == face.surface)
        .unwrap();
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("{:?}", surface.geometry)
    };
    let o = plane.origin().get();
    let (n, u) = (
        plane.frame().axis().as_raw(),
        plane.frame().reference().as_raw(),
    );
    let moved = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
        Point3::new(o.x + 5.0 * n.x, o.y + 5.0 * n.y, o.z + 5.0 * n.z),
        Vector3::new(n.x, n.y, n.z),
        Vector3::new(u.x, u.y, u.z),
    )
    .unwrap();
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(moved));
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(s.sheet, "an open surface");
    assert_eq!(s.brep.faces.len(), 5);
    assert!(
        !s.face_origin.contains(&0),
        "face 0 left out: {:?}",
        s.face_origin
    );
    assert!(
        s.notes.iter().any(|n| n.starts_with("not closed")),
        "{:?}",
        s.notes
    );
    assert!(
        s.notes
            .iter()
            .any(|n| n.starts_with("left out: ") && n.contains("face #0")),
        "{:?}",
        s.notes
    );
}

/// A solid refused for two faces (both planes moved 5 mm off their edges) leaves both out in one
/// read again: the refusal names every face whose pcurves failed, not only the first, so a solid
/// with more such faces than reads still comes in.
#[test]
fn a_solid_refused_for_several_faces_leaves_them_all_out_in_one_read() {
    let mut ir = cube();
    for k in 0..2 {
        let face = ir.geometry.faces[k].clone();
        let surface = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == face.surface)
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            panic!("{:?}", surface.geometry)
        };
        let o = plane.origin().get();
        let (n, u) = (
            plane.frame().axis().as_raw(),
            plane.frame().reference().as_raw(),
        );
        let moved = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(o.x + 5.0 * n.x, o.y + 5.0 * n.y, o.z + 5.0 * n.z),
            Vector3::new(n.x, n.y, n.z),
            Vector3::new(u.x, u.y, u.z),
        )
        .unwrap();
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(moved));
    }
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(s.sheet, "an open surface");
    assert_eq!(s.brep.faces.len(), 4);
    assert!(
        !s.face_origin.contains(&0) && !s.face_origin.contains(&1),
        "{:?}",
        s.face_origin
    );
    let left: Vec<&String> = s
        .notes
        .iter()
        .filter(|n| n.starts_with("left out: "))
        .collect();
    assert_eq!(left.len(), 1, "one read left both out: {:?}", s.notes);
    assert!(
        left[0].contains("face #0") && left[0].contains("face #1"),
        "{left:?}"
    );
}

/// The unit cube with ten more faces in its shell, each on a cylinder with one circle for its only
/// bound: a cylinder has no pole for such a face to end at, so none can be read. The refusal names
/// them all, so one read again leaves the ten out and brings in the cube's six; named one at a
/// time, they were more than the reads made and the whole body was refused.
#[test]
fn many_faces_with_one_bound_on_a_cylinder_are_left_out_together() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface};
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, FaceLoops, Loop, LoopBoundary, LoopRing, Point, Vertex,
    };
    let mut ir = cube();
    let shell = ir.geometry.faces.first().unwrap().shell.clone();
    let (z, x) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    for k in 0..10 {
        let centre = Point3::new(10.0 * (k as f64 + 1.0), 0.0, 0.0);
        let at = Point3::new(centre.x + 2.0, 0.0, 0.0);
        ir.geometry.points.push(Point::new(
            tid("point", k),
            cadmpeg_ir::units::FinitePoint3::new(at).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: tid("vertex", k),
            point: tid("point", k),
            tolerance: None,
        });
        ir.geometry.curves.push(Curve {
            id: tid("curve", k),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(centre, z, x, 2.0).unwrap(),
            )),
            parameter_range: None,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: tid("edge", k),
            carrier: EdgeCarrier::new(Some(tid("curve", k)), Some([0.0, std::f64::consts::TAU]))
                .unwrap(),
            ends: Some(EdgeEnds {
                start: tid("vertex", k),
                end: tid("vertex", k),
            }),
            tolerance: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: tid("surface", k),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(centre, z, x, 2.0).unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: tid("coedge", k),
            owner_loop: tid("loop", k),
            edge: tid("edge", k),
            radial_next: tid("coedge", k),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
        ir.geometry.loops.push(Loop {
            id: tid("loop", k),
            face: tid("face", k),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![tid("coedge", k)], Vec::new()).unwrap(),
            ),
        });
        ir.geometry.faces.push(Face {
            id: tid("face", k),
            shell: shell.clone(),
            surface: tid("surface", k),
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(vec![tid("loop", k)]),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    ir.finalize();
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert_eq!(s.brep.faces.len(), 6, "{:?}", s.notes);
    let left: Vec<&String> = s
        .notes
        .iter()
        .filter(|n| n.starts_with("left out: "))
        .collect();
    assert_eq!(left.len(), 1, "one read left all ten out: {:?}", s.notes);
    assert!(left[0].contains("(10 such faces: "), "{left:?}");
}

/// A body with more faces that cannot be read (here their surfaces are missing) than there are
/// reads: one refusal names them all, so one more read leaves them out together. Left out one at
/// a time, they were more than the reads made and the whole body was refused.
#[test]
fn many_faces_that_cannot_be_read_are_left_out_together() {
    let mut ir = cube();
    let face = ir.geometry.faces.first().unwrap().clone();
    for k in 0..10 {
        ir.geometry.faces.push(Face {
            id: tid("face", k),
            surface: tid("surface", k),
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            ..face.clone()
        });
    }
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert_eq!(s.brep.faces.len(), 6, "{:?}", s.notes);
    let left: Vec<&String> = s
        .notes
        .iter()
        .filter(|n| n.starts_with("left out: "))
        .collect();
    assert_eq!(left.len(), 1, "one read left all ten out: {:?}", s.notes);
    assert!(
        left[0].contains("10 faces that cannot be read: "),
        "{left:?}"
    );
    // Each face keeps its own reason.
    for k in 0..10 {
        let surface: cadmpeg_ir::ids::SurfaceId = tid("surface", k);
        assert!(
            left[0].contains(&format!(": missing surface {surface}")),
            "{left:?}"
        );
    }
}

/// A refusal that names its face by the face's id in the model (as this reader names a face it
/// cannot read: here its surface is missing) leaves that face out as one naming it by index does.
#[test]
fn a_face_named_by_its_model_id_is_left_out_of_an_open_surface() {
    let mut ir = cube();
    let surface = ir.geometry.faces.first().unwrap().surface.clone();
    ir.geometry.surfaces.retain(|s| s.id != surface);
    let bodies = read_bodies(&ir, None);
    assert!(bodies.failures.is_empty(), "{:?}", bodies.failures);
    let s = &bodies.read[0].solid;
    assert!(
        s.sheet && s.brep.faces.len() == 5,
        "{} faces",
        s.brep.faces.len()
    );
    assert!(
        s.notes
            .iter()
            .any(|n| n.starts_with("left out: ") && n.contains("missing surface")),
        "{:?}",
        s.notes
    );
}

/// A region is built at the largest tolerance its faces carry (a STEP file's part states its own
/// uncertainty, which CADIR gives every face of the part), else at the document's: the cube with
/// one face at 0.05 mm is a record of that tolerance, still closed. An edge's own tolerance (one
/// off its curve) stays that edge's: the cube with one edge at 0.05 mm is built at the
/// document's.
#[test]
fn a_region_is_built_at_the_largest_tolerance_its_faces_carry() {
    assert!(
        (one(&cube()).brep.tolerance - tolerance(&cube())).abs() < 1e-15,
        "the document's"
    );
    let mut ir = cube();
    let mut wire = serde_json::to_value(&ir.geometry.faces[0]).unwrap();
    wire["tolerance"] = serde_json::json!(0.05);
    ir.geometry.faces[0] = serde_json::from_value(wire).unwrap();
    let s = one(&ir);
    assert!(
        (s.brep.tolerance - 0.05).abs() < 1e-12,
        "{}",
        s.brep.tolerance
    );
    assert!((volume(&s) - 1000.0).abs() < 1e-6, "{}", volume(&s));
    let mut ir = cube();
    let mut wire = serde_json::to_value(&ir.geometry.edges[0]).unwrap();
    wire["tolerance"] = serde_json::json!(0.05);
    ir.geometry.edges[0] = serde_json::from_value(wire).unwrap();
    assert!(
        (one(&ir).brep.tolerance - tolerance(&ir)).abs() < 1e-15,
        "an edge's own tolerance is not the region's"
    );
}

/// A torus whose tube reaches its axis (a spindle torus: major radius 1 under the tube's 5, as
/// cadmpeg reads a STEP torus written with a negative major radius) is its meridian circle
/// revolved about its axis, as the STEP reader reads one: the circle starts where the torus does
/// (`C + (R + r) x` at u = v = 0) and turns towards the axis. It keeps its side for either sign of
/// the tube radius, as a plain torus does, checked by the normals at one point: CADIR's torus
/// `C + (R + r cos v)(cos u x + sin u y) + r sin v z` with `r = -5` is the one with `r = 5` at
/// `v + π`, the same surface with the same `∂u × ∂v`, and the revolution `∂angle × ∂profile` of
/// the circle of radius 5 is that of `r = 5`.
#[test]
fn a_spindle_torus_is_its_meridian_circle_revolved() {
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use solidcore_step::assembly::SweptSurface;
    let (c, z, x) = (
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let theirs = |r: f64| {
        move |u: f64, v: f64| {
            let ring = 1.0 + r * det::cos(v);
            [
                1.0 + ring * det::cos(u),
                2.0 + ring * det::sin(u),
                3.0 + r * det::sin(v),
            ]
        }
    };
    let (u, v) = (0.3, 0.4);
    let pi = std::f64::consts::PI;
    for r in [5.0, -5.0] {
        let g = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(c, z, x, 1.0, r).unwrap(),
        ));
        let Some((
            geometry::FaceSurface::Swept(SweptSurface::Revolution {
                profile,
                origin,
                axis,
            }),
            reversed,
        )) = geometry::surface(&g, fit()).unwrap()
        else {
            panic!("not a revolution: {:?}", geometry::surface(&g, fit()))
        };
        assert_eq!((origin, axis), ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]));
        let solidcore_record::brep::Curve::Circle { frame, radius } = profile else {
            panic!("{profile:?}")
        };
        assert_eq!(radius, 5.0);
        assert_eq!(
            frame.origin,
            [2.0, 2.0, 3.0],
            "the tube's centre at C + R x"
        );
        assert_eq!(
            (frame.x_axis, frame.y_axis),
            ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            "from x towards z"
        );
        // The revolution's point at (angle, profile parameter).
        let ours = move |u: f64, t: f64| {
            let p = [
                frame.origin[0] - origin[0]
                    + radius * (det::cos(t) * frame.x_axis[0] + det::sin(t) * frame.y_axis[0]),
                frame.origin[1] - origin[1]
                    + radius * (det::cos(t) * frame.x_axis[1] + det::sin(t) * frame.y_axis[1]),
                frame.origin[2] - origin[2]
                    + radius * (det::cos(t) * frame.x_axis[2] + det::sin(t) * frame.y_axis[2]),
            ];
            [
                origin[0] + p[0] * det::cos(u) - p[1] * det::sin(u),
                origin[1] + p[0] * det::sin(u) + p[1] * det::cos(u),
                origin[2] + p[2],
            ]
        };
        let ot = if r < 0.0 { v + pi } else { v };
        let (a, b) = (theirs(r)(u, v), ours(u, ot));
        assert!(
            (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9),
            "tube radius {r}: {a:?} {b:?}"
        );
        let agree = dot3(normal_at(theirs(r), u, v), normal_at(ours, u, ot)) > 0.0;
        assert!(agree, "tube radius {r}");
        assert!(!reversed, "tube radius {r}");
    }
    // A torus whose tube stays clear of its axis is still the record's torus.
    let g = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(c, z, x, 20.0, 5.0).unwrap(),
    ));
    assert!(matches!(
        geometry::surface(&g, fit()).unwrap(),
        Some((geometry::FaceSurface::Record(_), false))
    ));
}

/// A placed spindle torus is its meridian circle revolved, placed: the circle, the axis point and
/// the axis are mapped by the placement, and the side is kept (a placement that mirrors is
/// refused). The torus of [`a_spindle_torus_is_its_meridian_circle_revolved`] (C = (1, 2, 3),
/// R = 1, tube 5) placed by the quarter turn about z, twice the size and moved by 10 along x
/// (`p ↦ (10 - 2y, 2x, 2z)`) is the spindle torus about (6, 2, 6) with reference direction y,
/// R = 2 and tube 10: its circle about (6, 2, 6) + 2 y = (6, 4, 6), from y towards z. The
/// identity placement leaves it as it was.
#[test]
fn a_placed_spindle_torus_is_its_meridian_circle_revolved_and_placed() {
    use cadmpeg_ir::geometry::PlacedSurface;
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::transform::Transform;
    use solidcore_step::assembly::SweptSurface;
    let quarter = Transform::affine([
        [0.0, -2.0, 0.0, 10.0],
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .unwrap();
    let identity = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    for r in [5.0, -5.0] {
        let torus = SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
                r,
            )
            .unwrap(),
        );
        for (placement, centre, tube, reference, radius) in [
            (
                quarter,
                [6.0, 2.0, 6.0],
                [6.0, 4.0, 6.0],
                [0.0, 1.0, 0.0],
                10.0,
            ),
            (
                identity,
                [1.0, 2.0, 3.0],
                [2.0, 2.0, 3.0],
                [1.0, 0.0, 0.0],
                5.0,
            ),
        ] {
            let g = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
                PlacedSurface::try_new(Box::new(torus.clone()), placement).unwrap(),
            ));
            let read = geometry::surface(&g, fit());
            let Ok(Some((
                geometry::FaceSurface::Swept(SweptSurface::Revolution {
                    profile:
                        solidcore_record::brep::Curve::Circle {
                            frame,
                            radius: tube_radius,
                        },
                    origin,
                    axis,
                }),
                reversed,
            ))) = read
            else {
                panic!("tube radius {r}: not a placed revolution: {read:?}")
            };
            assert_eq!((origin, axis), (centre, [0.0, 0.0, 1.0]), "tube radius {r}");
            assert_eq!(tube_radius, radius, "tube radius {r}");
            assert_eq!(frame.origin, tube, "tube radius {r}: the tube's centre");
            assert_eq!(
                (frame.x_axis, frame.y_axis),
                (reference, [0.0, 0.0, 1.0]),
                "tube radius {r}: from the reference direction towards the axis"
            );
            assert!(!reversed, "tube radius {r}");
        }
    }
}

/// A region naming one shell a hundred thousand times is refused for its count, and the walks
/// that run before the count (its tolerance, its faces' indices, whether its shells close) take
/// that shell once: the cube's region so named reads in what one read of it costs, not a hundred
/// thousand.
#[test]
fn a_shell_named_many_times_is_walked_once_before_the_count() {
    let mut ir = cube();
    let shell = ir.geometry.shells.first().unwrap().id.clone();
    let region = ir.geometry.regions.first_mut().unwrap();
    for _ in 0..100_000 {
        region.push_shell(shell.clone());
    }
    let model = Model::of(&ir);
    let id = ir.geometry.regions.first().unwrap().id.as_str();
    assert_eq!(model.distinct_shells(id).len(), 1);
    assert_eq!(model.face_indices(id).len(), 6);
    let m = refused(&ir);
    assert!(m.starts_with("more than") && m.ends_with("shells"), "{m}");
}

/// A general body of two shells whose six faces all name one loop is refused for that loop, by
/// the counts, and nothing walks it after them: the open-surface fallback, which walks each face's
/// loops, would walk the one loop once a face. The refusal is the counts' own, unchanged.
#[test]
fn a_region_its_counts_refuse_is_not_read_again_without_faces() {
    let mut ir = cube();
    ir.geometry.bodies.first_mut().unwrap().kind = BodyKind::General;
    // A second shell, so whether the region's shells close is asked.
    let region = ir.geometry.regions.first().unwrap().id.clone();
    let void: cadmpeg_ir::ids::ShellId = tid("shell", 1);
    ir.geometry.shells.push(Shell::new(void.clone(), region));
    ir.geometry.regions.first_mut().unwrap().push_shell(void);
    let shared = ir
        .geometry
        .faces
        .first()
        .unwrap()
        .loops
        .stated()
        .next()
        .unwrap()
        .clone();
    for f in &mut ir.geometry.faces {
        f.loops = FaceLoops::unspecified(vec![shared.clone()]);
    }
    LOOP_WALKS.with(|n| n.set(0));
    let m = refused(&ir);
    assert!(
        m.starts_with("face ") && m.contains(&format!(": loop {shared} used more than once")),
        "{m}"
    );
    // The fallback asks whether the general body's shells close, which walks their loops; the
    // counts' refusal comes first, so nothing does.
    assert_eq!(
        LOOP_WALKS.with(|n| n.get()),
        0,
        "a refused region's loops were walked"
    );
}

/// The part of a ball of radius 12 mm about the origin above z = -2 mm, written into a model whose
/// top vertex is then moved by `off` and states `own` for itself. The model states 1e-6 mm.
fn dome(off: [f64; 3], own: Option<f64>) -> CadIr {
    let mut ir = CadIr::empty();
    write_dome(&mut ir, "test:dome", 0.0, None);
    ir.finalize();
    let point = point_at_height(&ir, 12.0);
    move_point(&mut ir, &point, [off[0], off[1], 12.0 + off[2]]);
    state_tolerance(&mut ir, &point, own);
    ir
}

/// The point of `ir` at height `z`, by id.
fn point_at_height(ir: &CadIr, z: f64) -> cadmpeg_ir::ids::PointId {
    let mut points = ir.geometry.points.iter();
    let at = |p: &&cadmpeg_ir::topology::Point| (p.position().get().z - z).abs() < 1e-9;
    points.find(at).unwrap().id.clone()
}

fn move_point(ir: &mut CadIr, id: &cadmpeg_ir::ids::PointId, [x, y, z]: [f64; 3]) {
    let to = cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, y, z)).unwrap();
    let mut points = ir.geometry.points.iter_mut();
    points.find(|p| p.id == *id).unwrap().set_position(to);
}

/// The vertices at point `id` state `own` for themselves.
fn state_tolerance(ir: &mut CadIr, id: &cadmpeg_ir::ids::PointId, own: Option<f64>) {
    for v in (ir.geometry.vertices.iter_mut()).filter(|v| v.point == *id) {
        v.tolerance = own.map(|t| cadmpeg_ir::scalar::PositiveLength::new(t).unwrap());
    }
}

/// Write the dome of [`dome`], raised by `lift`, its vertices in their places, into `ir`. With
/// `split` its seam has a vertex that far (mm, along the ball) before the pole.
fn write_dome(ir: &mut CadIr, id: &str, lift: f64, split: Option<f64>) {
    use solidcore_record::brep::{Curve, Frame, Surface};
    let (r, rim) = (12.0, 140.0_f64.sqrt());
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let frame = |origin: [f64; 3], x_axis: [f64; 3], y_axis: [f64; 3]| Frame {
        origin,
        x_axis,
        y_axis,
    };
    let mut asm = Assembly::new(1e-6, None);
    let top = asm.add_vertex([0.0, 0.0, lift + r]).unwrap();
    let low = asm.add_vertex([rim, 0.0, lift - 2.0]).unwrap();
    let circle = Curve::Circle {
        frame: frame([0.0, 0.0, lift - 2.0], x, y),
        radius: rim,
    };
    let (circle, _) = asm
        .add_edge(1, circle, [0.0, 2.0 * PI], [low, low])
        .unwrap();
    let meridian = Curve::Circle {
        frame: frame([0.0, 0.0, lift], x, z),
        radius: r,
    };
    let mut up = vec![(low, det::atan2(-2.0, rim))];
    if let Some(before) = split {
        let angle = FRAC_PI_2 - before / r;
        let at = [r * det::cos(angle), 0.0, lift + r * det::sin(angle)];
        up.push((asm.add_vertex(at).unwrap(), angle));
    }
    up.push((top, FRAC_PI_2));
    let mut around = vec![(circle, true)];
    for (e, ends) in up.windows(2).enumerate() {
        let (a, b) = (ends[0], ends[1]);
        let (seam, _) = asm
            .add_edge(2 + e as u64, meridian.clone(), [a.1, b.1], [a.0, b.0])
            .unwrap();
        around.push((seam, true));
    }
    around.extend(
        (around[1..].iter().rev())
            .map(|(e, _)| (*e, false))
            .collect::<Vec<_>>(),
    );
    let ball = Surface::Sphere {
        frame: frame([0.0, 0.0, lift], x, y),
        radius: r,
    };
    let around = Bound::Edges(around);
    asm.add_face(1, ball, vec![around], Some(0), true).unwrap();
    let plane = Surface::Plane {
        origin: [0.0, 0.0, lift - 2.0],
        u_axis: y,
        v_axis: x,
    };
    let back = Bound::Edges(vec![(circle, false)]);
    asm.add_face(2, plane, vec![back], Some(0), true).unwrap();
    let solid = asm
        .finish(
            1,
            "dome".into(),
            vec![vec![(0, true), (1, true)]],
            Kind::Solid,
        )
        .unwrap();
    write_body(&mut ir.geometry, &solid.brep, id, None).unwrap();
}

/// The highest point of a model's vertices.
fn top_of(ir: &CadIr) -> [f64; 3] {
    let p = (ir.geometry.points.iter())
        .map(|p| p.position().get())
        .max_by(|a, b| a.z.total_cmp(&b.z))
        .unwrap();
    [p.x, p.y, p.z]
}

/// tangency-labs/solidcraft#46169: a dome's top point beside its sphere's pole, by no more than the
/// tolerance its vertex states across the seam and as far again along it, while the model states a
/// thousandth of that. Read into a record it is the pole, and for a writer whose format has no
/// place for a vertex's tolerance the point is put on it: pi h^2 (3 r - h) / 3 mm3 either way.
#[test]
fn a_vertex_within_its_own_tolerance_of_a_pole_is_the_pole() {
    let by_formula = PI * 14.0 * 14.0 * 22.0 / 3.0;
    for d in [1e-4, 1e-3, 4e-3] {
        for off in [
            [d, 0.0, 0.0],
            [-d, 0.0, 0.0],
            [0.0, d, 0.0],
            [0.0, -d, 0.0],
            [0.0, 0.0, d],
            [0.0, 0.0, -d],
            [d, d, 0.0],
            [-d, d, 0.0],
        ] {
            let mut ir = dome(off, Some(d));
            let s = one(&ir);
            assert!(
                !s.sheet && s.brep.faces.len() == 2,
                "{off:?}: {:?}",
                s.notes
            );
            assert!(
                (volume(&s) - by_formula).abs() < 1e-6,
                "{off:?}: {}",
                volume(&s)
            );
            seat_vertices_on_poles(&mut ir);
            assert_eq!(top_of(&ir), [0.0, 0.0, 12.0], "{off:?}");
            let s = one(&ir);
            assert!(
                (volume(&s) - by_formula).abs() < 1e-6,
                "{off:?}: {}",
                volume(&s)
            );
        }
    }
}

/// #46169: a vertex that states no tolerance, or one that does not reach the pole, stays where it
/// is, and the dome is not taken for a sound body: a face is left out or the kernel's check names it.
#[test]
fn a_vertex_farther_from_a_pole_than_its_own_tolerance_stays_off_it() {
    for off in [[0.0, 2e-3, 0.0], [0.0, -2e-3, 0.0], [0.0, 2e-3, 2e-3]] {
        for own in [None, Some(1e-3)] {
            let mut ir = dome(off, own);
            let at = top_of(&ir);
            seat_vertices_on_poles(&mut ir);
            assert_eq!(top_of(&ir), at, "{off:?} {own:?}");
            let whole = read_bodies(&ir, None).read.iter().any(|r| {
                let (body, _) = solidcore_ops::Body::from_record(&r.solid.brep, true).unwrap();
                let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
                !r.solid.sheet && r.solid.notes.is_empty() && check.is_valid()
            });
            assert!(!whole, "{off:?} {own:?}: taken with no word");
        }
    }
}

/// tangency-labs/solidcraft#46169: the top vertices of two domes, 0.002 mm one above the other, are
/// at one point between their poles, each within its own tolerance of its own. Put on either pole
/// the point would be farther from the other than that vertex states, so it stays. Where both balls
/// have one pole, it goes there.
#[test]
fn a_point_of_two_vertices_goes_only_to_a_pole_both_stand_for() {
    for (lift, goes) in [(-2e-3, false), (2e-3, false), (0.0, true)] {
        let mut ir = CadIr::empty();
        write_dome(&mut ir, "test:one", 0.0, None);
        let shared = point_at_height(&ir, 12.0);
        write_dome(&mut ir, "test:two", lift, None);
        let mut points = ir.geometry.points.iter();
        let other = points
            .rfind(|p| (p.position().get().z - 12.0 - lift).abs() < 1e-9)
            .map(|p| p.id.clone())
            .unwrap();
        for v in (ir.geometry.vertices.iter_mut()).filter(|v| v.point == other) {
            v.point = shared.clone();
        }
        ir.geometry.points.retain(|p| p.id != other);
        ir.finalize();
        let at = [0.0, 0.0, 12.0 + if goes { 1e-3 } else { 0.5 * lift }];
        move_point(&mut ir, &shared, at);
        state_tolerance(&mut ir, &shared, Some(1e-3));
        seat_vertices_on_poles(&mut ir);
        let to = if goes { [0.0, 0.0, 12.0] } else { at };
        assert_eq!(top_of(&ir), to, "{lift}");
    }
}

/// #46169: a dome's seam has a vertex 0.0012 mm before the pole and one at the pole, to the
/// rounding of its coordinates, that states no tolerance. The first one's tolerance reaches the pole, but there the edge
/// between them would have no length, so it stays.
#[test]
fn a_vertex_beside_one_at_the_pole_stays_off_it() {
    for rounding in [0.0, 1e-13, -1e-13] {
        let mut ir = CadIr::empty();
        write_dome(&mut ir, "test:dome", 0.0, Some(1.2e-3));
        ir.finalize();
        let (top, angle) = (point_at_height(&ir, 12.0), 1.2e-3 / 12.0);
        let beside = (ir.geometry.points.iter())
            .find(|p| (p.position().get().x - 12.0 * det::sin(angle)).abs() < 1e-9)
            .map(|p| (p.id.clone(), p.position().get()))
            .unwrap();
        assert_ne!(beside.0, top);
        move_point(&mut ir, &top, [rounding, 0.0, 12.0]);
        state_tolerance(&mut ir, &top, None);
        state_tolerance(&mut ir, &beside.0, Some(2e-3));
        seat_vertices_on_poles(&mut ir);
        let mut points = ir.geometry.points.iter();
        let after = points.find(|p| p.id == beside.0).unwrap();
        assert_eq!(after.position().get(), beside.1, "{rounding}");
    }
}

/// tangency-labs/solidcraft#46168, review: a cone of radius 10 mm and height 20 mm, its tip cut flat at a
/// radius of 0.004 mm. The one vertex of that small rim is within its own tolerance of the apex, and so
/// is all of the rim: on the apex it would go round nothing, so the vertex stays. The bottom's vertex
/// states as much and is nowhere near.
#[test]
fn the_rim_of_a_small_face_beside_a_cones_apex_keeps_its_vertex() {
    use solidcore_record::brep::{Curve, Frame, Surface};
    let (r, h, tip) = (10.0, 20.0, 0.004);
    let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let mut asm = Assembly::new(1e-6, None);
    let low = asm.add_vertex([r, 0.0, 0.0]).unwrap();
    let top = asm.add_vertex([tip, 0.0, h]).unwrap();
    let round = |z: f64, radius: f64| Curve::Circle {
        frame: Frame {
            origin: [0.0, 0.0, z],
            x_axis: x,
            y_axis: y,
        },
        radius,
    };
    let (rim, _) = asm
        .add_edge(1, round(0.0, r), [0.0, 2.0 * PI], [low, low])
        .unwrap();
    let (small, _) = asm
        .add_edge(2, round(h, tip), [0.0, 2.0 * PI], [top, top])
        .unwrap();
    let line = Curve::Line {
        start: [r, 0.0, 0.0],
        end: [tip, 0.0, h],
    };
    let (seam, _) = asm.add_edge(3, line, [0.0, 1.0], [low, top]).unwrap();
    let down = Frame {
        origin: [0.0; 3],
        x_axis: x,
        y_axis: [0.0, -1.0, 0.0],
    };
    let cone = Surface::Cone {
        frame: down,
        radius_at_origin: r,
        half_angle: det::atan((r - tip) / h),
    };
    let around = vec![(rim, true), (seam, true), (small, false), (seam, false)];
    asm.add_face(1, cone, vec![Bound::Edges(around)], Some(0), true)
        .unwrap();
    for (e, forward, z, u_axis, v_axis) in [(rim, false, 0.0, y, x), (small, true, h, x, y)] {
        let origin = [0.0, 0.0, z];
        let plane = Surface::Plane {
            origin,
            u_axis,
            v_axis,
        };
        let bound = Bound::Edges(vec![(e, forward)]);
        asm.add_face(2 + e as u64, plane, vec![bound], Some(0), true)
            .unwrap();
    }
    let shell = vec![(0, true), (1, true), (2, true)];
    let solid = asm
        .finish(1, "cone".into(), vec![shell], Kind::Solid)
        .unwrap();
    let mut ir = CadIr::empty();
    write_body(&mut ir.geometry, &solid.brep, "test:cone", None).unwrap();
    ir.finalize();
    for v in &mut ir.geometry.vertices {
        v.tolerance = Some(cadmpeg_ir::scalar::PositiveLength::new(0.01).unwrap());
    }
    let by_formula = PI * h * (r * r + r * tip + tip * tip) / 3.0;
    // Read into a record as it is, and after the points are put on their poles for a writer.
    for _ in 0..2 {
        let s = one(&ir);
        assert!(!s.sheet && s.brep.faces.len() == 3, "{:?}", s.notes);
        assert!((volume(&s) - by_formula).abs() < 1e-6, "{}", volume(&s));
        let (body, _) = solidcore_ops::Body::from_record(&s.brep, true).unwrap();
        let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        seat_vertices_on_poles(&mut ir);
        assert_eq!(top_of(&ir), [tip, 0.0, h]);
    }
}
