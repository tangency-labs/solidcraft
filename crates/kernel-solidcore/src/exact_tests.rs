//! Bodies through the exact exchange and back: the record they assemble into is the body they
//! were, in faces, edges, volume and area, and the history of the operation that made them
//! comes back in the record's indices.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcore_record::brep::{Loop, Surface};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::ExactBound;

use super::{assemble, body_from_exact, exact_body, exact_exported};
use crate::{Body, BoolOp, measure_mass};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The body back through the exchange, its face and edge counts, volume and area those of
/// `body` (to 1e-9 of them: the record's own pcurves are kept, and round faces' come from their
/// closed forms), every record face the exact face of the same place, and every edge followed.
fn round_trip(what: &str, body: &Body, volume: Option<f64>) -> Body {
    let exact = exact_body(body).unwrap_or_else(|e| panic!("{what}: out: {e}"));
    let (record, from) = assemble(&exact).unwrap_or_else(|e| panic!("{what}: in: {e}"));
    let back = Body::from_record(record).unwrap_or_else(|e| panic!("{what}: as a body: {e}"));
    assert_eq!((back.face_count(), back.edge_count()), (body.face_count(), body.edge_count()), "{what}: faces and edges");
    let mut faces = from.faces.clone();
    faces.sort_unstable();
    assert_eq!(faces, (0..body.face_count()).collect::<Vec<_>>(), "{what}: each face once");
    assert!(from.edges.iter().all(Option::is_some), "{what}: every edge followed: {:?}", from.edges);
    let (a, b) = (measure_mass(body).unwrap(), measure_mass(&back).unwrap());
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-9 * x.abs().max(1.0);
    assert!(close(a.volume, b.volume), "{what}: volume {} back as {}", a.volume, b.volume);
    assert!(close(a.area, b.area), "{what}: area {} back as {}", a.area, b.area);
    if let Some(exact) = volume {
        assert!((b.volume - exact).abs() <= 1e-6 * exact, "{what}: volume {} against {exact}", b.volume);
    }
    back
}

#[test]
fn analytic_bodies_come_back_as_they_were() {
    let block = crate::box_solid(v(0.0, 0.0, 0.0), v(4.0, 3.0, 2.0)).unwrap();
    round_trip("a box", &block, Some(24.0));
    let rod = crate::cylinder(v(1.0, 2.0, 3.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap();
    round_trip("a cylinder", &rod, Some(PI * 4.0 * 5.0));
    let tilted = crate::cylinder(v(0.0, 0.0, 0.0), v(1.0, 1.0, 0.5), 1.5, 4.0).unwrap();
    round_trip("a tilted cylinder", &tilted, Some(PI * 2.25 * 4.0));
    let ball = crate::sphere(v(1.0, -1.0, 2.0), 3.0).unwrap();
    round_trip("a sphere", &ball, Some(4.0 / 3.0 * PI * 27.0));
    let ring = crate::torus(v(0.0, 0.0, 0.0), 5.0, 1.0).unwrap();
    round_trip("a torus", &ring, Some(2.0 * PI * PI * 5.0));
    // A cone: a right triangle (radius 2, height 3) turned about its side on the axis.
    let tri = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 3.0)]), holes: Vec::new() };
    let cone = crate::revolve(&Plane::XY, &[tri], Vec2::ZERO, Vec2::new(0.0, 1.0), 2.0 * PI).unwrap().pop().unwrap();
    round_trip("a cone", &cone, Some(PI * 4.0 * 3.0 / 3.0));
}

#[test]
fn modelled_bodies_come_back_as_they_were() {
    let block = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap();
    let hole = crate::cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let drilled = crate::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    round_trip("a box with a hole", &drilled, Some(400.0 - PI * 4.0 * 4.0));
    let rounded = crate::fillet(&block, &[v(10.0, 5.0, 4.0)], 1.0).unwrap();
    // The round takes (1 - π/4) of a unit square off along the 10 mm edge.
    round_trip("a box with a round", &rounded, Some(400.0 - 10.0 * (1.0 - PI / 4.0)));
    let ball = crate::sphere(v(10.0, 10.0, 4.0), 3.0).unwrap();
    let dented = crate::boolean(&block, &ball, BoolOp::Cut).unwrap().unwrap();
    // An eighth of the ball is inside the corner.
    round_trip("a box with a ball cut from a corner", &dented, Some(400.0 - 4.0 / 3.0 * PI * 27.0 / 8.0));
    let thread = ridge_thread(6.0, 1.0, 3.0);
    round_trip("a thread", &thread, None);
}

#[test]
fn a_cut_keeps_its_history_through_the_exchange() {
    let block = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap();
    let hole = crate::cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let drilled = crate::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let made = drilled.history().expect("the cut reports its history").clone();
    let exported = exact_exported(&drilled).unwrap();
    let (record, from) = assemble(&exported.body).unwrap();
    // Each record face and edge has the history of the face and edge it came from.
    let history = super::record_history(exported.history.as_ref().unwrap(), &from, &record).expect("the history follows");
    for (i, &f) in from.faces.iter().enumerate() {
        assert_eq!(history.faces[i], made.faces[f], "face {i}, from {f}");
    }
    for (i, e) in from.edges.iter().enumerate() {
        let e = e.expect("every edge followed");
        assert_eq!(history.edges[i].origins, made.edges[e].origins, "edge {i}, from {e}");
        let mut faces: Vec<usize> = history.edges[i].faces.iter().map(|&f| from.faces[f]).collect();
        let mut was = made.edges[e].faces.clone();
        faces.sort_unstable();
        was.sort_unstable();
        assert_eq!(faces, was, "edge {i}'s faces");
    }
    let back = body_from_exact(exported, &[&block, &hole]).unwrap();
    assert_eq!(back.history(), Some(&history), "the body carries it, checked against its operands");
}

#[test]
fn an_exact_body_with_no_pcurves_has_them_made() {
    let block = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap();
    let hole = crate::cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let drilled = crate::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let mut exact = exact_body(&drilled).unwrap();
    for f in &mut exact.faces {
        for b in &mut f.bounds {
            if let solidcraft_kernel_api::ExactBound::Edges { uses } = b {
                for u in uses {
                    u.pcurve = None;
                }
            }
        }
    }
    let (record, _) = assemble(&exact).unwrap();
    let back = Body::from_record(record).unwrap();
    let b = measure_mass(&back).unwrap();
    let want = 400.0 - PI * 4.0 * 4.0;
    assert!((b.volume - want).abs() <= 1e-6 * want, "volume {} against {want}", b.volume);
}

#[test]
fn a_wrong_exact_body_is_refused_with_why() {
    let block = crate::box_solid(v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0)).unwrap();
    let mut exact = exact_body(&block).unwrap();
    if let Some(solidcraft_kernel_api::ExactBound::Edges { uses }) = exact.faces.first_mut().and_then(|f| f.bounds.first_mut()) {
        uses.pop();
    }
    assert!(assemble(&exact).is_err(), "a face whose bound does not close");
    let mut exact = exact_body(&block).unwrap();
    exact.shells = vec![vec![99]];
    assert!(assemble(&exact).is_err(), "a shell of a face that is not there");
}

/// A threaded shaft as the thread feature makes one (as `thread_display_tests.rs` builds it):
/// an ISO metric ridge of `turns` turns, screw swept, joined to a core of the minor diameter.
pub(crate) fn ridge_thread(major: f64, pitch: f64, turns: f64) -> Body {
    let h = pitch * 3f64.sqrt() / 2.0;
    let (rc, rm) = (major / 2.0 - 5.0 * h / 8.0, major / 2.0);
    let (foot, crest) = ((pitch - pitch / 4.0) / 2.0, pitch / 16.0);
    let z0 = pitch;
    let len = z0 + pitch * turns + pitch;
    let half = |r: f64| foot + (crest - foot) * (r - rc) / (rm - rc);
    let r0 = rc - 0.1 * pitch;
    let section = Loop2::polygon(&[Vec2::new(r0, -half(r0)), Vec2::new(rm, -crest), Vec2::new(rm, crest), Vec2::new(r0, half(r0))]);
    let plane = Plane { origin: Vec3::new(0.0, 0.0, z0), x: Vec3::X, y: Vec3::Z };
    let ridge = crate::sweep_helix(&plane, &Region2 { outer: section, holes: Vec::new() }, Vec3::ZERO, Vec3::Z, pitch, turns).unwrap();
    let core = Region2 { outer: Loop2::circle(Vec2::ZERO, rc), holes: Vec::new() };
    let core = crate::extrude(&Plane::XY, &[core], 0.0, len).unwrap().pop().unwrap();
    crate::boolean(&core, &ridge, BoolOp::Union).unwrap().unwrap()
}

/// The point of `s` at `uv` (in its own (u, v)).
fn at(s: &Surface, uv: [f64; 2]) -> Vec3 {
    let p = solidcore_ops::pcurve::surface_points(s, &[uv]).and_then(|p| p.first().copied()).expect("the surface evaluates");
    v(p[0], p[1], p[2])
}

/// The unit natural normal (∂S/∂u × ∂S/∂v) of `s` at `uv`, by central differences.
fn natural_normal(s: &Surface, [u, w]: [f64; 2]) -> Vec3 {
    let h = 1e-6;
    let su = (at(s, [u + h, w]) - at(s, [u - h, w])) * (0.5 / h);
    let sv = (at(s, [u, w + h]) - at(s, [u, w - h])) * (0.5 / h);
    su.cross(sv).normalized().unwrap_or_else(|| panic!("{} is regular at {:?}", label(s), [u, w]))
}

/// Where `p` is on `s` in its own (u, v): in closed form on a cylinder, cone, sphere or torus by
/// the record's definitions of their parameters (`solidcore_record::brep::Surface`), else the
/// nearest of a grid over `range` refined by Gauss–Newton steps. Checked: `s` there is `p`.
fn uv_on(s: &Surface, p: Vec3, range: [[f64; 2]; 2]) -> [f64; 2] {
    let local = |f: &solidcore_record::brep::Frame| {
        let (x, y) = (v(f.x_axis[0], f.x_axis[1], f.x_axis[2]), v(f.y_axis[0], f.y_axis[1], f.y_axis[2]));
        let d = p - v(f.origin[0], f.origin[1], f.origin[2]);
        (d.dot(x), d.dot(y), d.dot(x.cross(y)))
    };
    let uv = match s {
        Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } => {
            let (a, b, h) = local(frame);
            [b.det_atan2(a), h]
        }
        Surface::Sphere { frame, .. } => {
            let (a, b, h) = local(frame);
            [b.det_atan2(a), h.det_atan2(a.det_hypot(b))]
        }
        Surface::Torus { frame, major_radius, tube_start, .. } => {
            let (a, b, h) = local(frame);
            [b.det_atan2(a), h.det_atan2(a.det_hypot(b) - major_radius) - tube_start]
        }
        _ => {
            let n = 48;
            let lerp = |r: [f64; 2], k: usize| r[0] + (r[1] - r[0]) * k as f64 / n as f64;
            let mut best = [lerp(range[0], 0), lerp(range[1], 0)];
            for i in 0..=n {
                for j in 0..=n {
                    let uv = [lerp(range[0], i), lerp(range[1], j)];
                    if (at(s, uv) - p).len() < (at(s, best) - p).len() {
                        best = uv;
                    }
                }
            }
            for _ in 0..30 {
                let h = 1e-7;
                let r = at(s, best) - p;
                let su = (at(s, [best[0] + h, best[1]]) - at(s, [best[0] - h, best[1]])) * (0.5 / h);
                let sv = (at(s, [best[0], best[1] + h]) - at(s, [best[0], best[1] - h])) * (0.5 / h);
                let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
                let (g0, g1) = (su.dot(r), sv.dot(r));
                let det = a * c - b * b;
                if !(det.abs() > 0.0) {
                    break;
                }
                best = [best[0] - (c * g0 - b * g1) / det, best[1] - (a * g1 - b * g0) / det];
            }
            best
        }
    };
    assert!((at(s, uv) - p).len() <= 1e-6, "({:?}) at {uv:?} is {:?}, not {p:?}", s, at(s, uv));
    uv
}

/// What a surface is, for a message.
fn label(s: &Surface) -> &'static str {
    match s {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => "a plane",
        Surface::Cylinder { .. } => "a cylinder",
        Surface::Cone { .. } => "a cone",
        Surface::Sphere { .. } => "a sphere",
        Surface::Torus { .. } => "a torus",
        Surface::PlacedRevolution { .. } => "a revolution",
        _ => "a net",
    }
}

/// Each face's side in the shell that uses it: its normal is its form's natural normal.
fn sides(record: &solidcore_record::brep::Brep) -> Vec<bool> {
    let mut side = vec![true; record.faces.len()];
    for s in &record.shells {
        if let solidcore_record::brep::Shell::Faces { faces, .. } = s {
            for f in faces {
                side[f.face as usize] = f.forward;
            }
        }
    }
    side
}

/// The face's normal out of the material, and the point it is taken at: the middle of its
/// domain on the surface its (u, v) are on, turned by the side its shell uses.
fn outward(record: &solidcore_record::brep::Brep, side: &[bool], f: usize) -> (Vec3, Vec3) {
    let face = &record.faces[f];
    let [[u0, u1], [v0, v1]] = face.domain;
    let uv = [0.5 * (u0 + u1), 0.5 * (v0 + v1)];
    let n = natural_normal(face.parameters(), uv);
    (at(face.parameters(), uv), if side[f] { n } else { -n })
}

/// Every face of `body` as the exact body gives it faces out of the material the way the body's
/// face does (its surface's natural normal, turned where it is not `forward`), its bounds run
/// about that normal as the record's run about its own; and back through the exchange, every
/// face faces the way it did and the volume is the body's, positive.
fn sides_survive(what: &str, body: &Body) {
    let record = body.record();
    let side = sides(record);
    let exact = exact_body(body).unwrap_or_else(|e| panic!("{what}: out: {e}"));
    for (f, (face, given)) in record.faces.iter().zip(&exact.faces).enumerate() {
        let (p, out) = outward(record, &side, f);
        let natural = natural_normal(&given.surface, uv_on(&given.surface, p, face.domain));
        let normal = if given.forward { natural } else { -natural };
        assert!(normal.dot(out) > 0.5, "{what}: face {f} (on {}) faces {normal:?} as given, {out:?} in the body", label(&face.surface));
        // Turned over, its bounds run the other way about the normal given.
        let turned = given.forward != side[f];
        for (l, b) in face.loops.iter().zip(&given.bounds) {
            match (l, b) {
                (Loop::Edges { edges }, ExactBound::Edges { uses }) => {
                    let want: Vec<(u32, bool)> = if turned {
                        edges.iter().rev().map(|u| (u.edge, !u.forward)).collect()
                    } else {
                        edges.iter().map(|u| (u.edge, u.forward)).collect()
                    };
                    let got: Vec<(u32, bool)> = uses.iter().map(|u| (u.edge, u.forward)).collect();
                    assert_eq!(got, want, "{what}: face {f}'s bound about the normal given");
                }
                (Loop::Vertex { vertex }, ExactBound::Vertex { vertex: given }) => assert_eq!(vertex, given),
                _ => panic!("{what}: face {f}: a bound of another kind"),
            }
        }
    }
    let (back, from) = assemble(&exact).unwrap_or_else(|e| panic!("{what}: in: {e}"));
    let back_side = sides(&back);
    for (i, &f) in from.faces.iter().enumerate() {
        let (p, out) = outward(record, &side, f);
        let face = &back.faces[i];
        let n = natural_normal(face.parameters(), uv_on(face.parameters(), p, face.domain));
        let n = if back_side[i] { n } else { -n };
        assert!(n.dot(out) > 0.5, "{what}: face {i} (was {f}) faces {n:?} back, {out:?} before");
    }
    let (a, b) = (measure_mass(body).unwrap().volume, measure_mass(&Body::from_record(back).unwrap()).unwrap().volume);
    assert!(a > 0.0 && b > 0.0 && (a - b).abs() <= 1e-9 * a, "{what}: volume {a} back as {b}");
}

#[test]
fn round_faces_keep_their_sides_through_the_exchange() {
    let block = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap();
    let hole = crate::cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let (drilled, rounded, sphere_body, torus_body) = std::thread::scope(|scope| {
        let h_drilled = scope.spawn(|| crate::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap());
        let h_rounded = scope.spawn(|| crate::fillet(&block, &[v(10.0, 5.0, 4.0)], 1.0).unwrap());
        let h_sphere = scope.spawn(|| crate::sphere(v(1.0, -1.0, 2.0), 3.0).unwrap());
        let torus_body = crate::torus(v(0.0, 0.0, 0.0), 5.0, 1.0).unwrap();
        (h_drilled.join().unwrap(), h_rounded.join().unwrap(), h_sphere.join().unwrap(), torus_body)
    });
    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mirror_bodies = [("a box with a hole", &drilled), ("a sphere", &sphere_body), ("a torus", &torus_body), ("a box with a round", &rounded)];
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let task = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        match task {
                            0 => sides_survive("a box with a hole", &drilled),
                            1 => sides_survive("a cylinder", &crate::cylinder(v(1.0, 2.0, 3.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap()),
                            2 => sides_survive("a sphere", &sphere_body),
                            3 => sides_survive("a box with a round", &rounded),
                            4 => sides_survive("a torus", &torus_body),
                            5 => {
                                let tri = Region2 {
                                    outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 3.0)]),
                                    holes: Vec::new(),
                                };
                                sides_survive(
                                    "a cone",
                                    &crate::revolve(&Plane::XY, &[tri], Vec2::ZERO, Vec2::new(0.0, 1.0), 2.0 * PI).unwrap().pop().unwrap(),
                                );
                            }
                            6 => {
                                let ball = crate::sphere(v(10.0, 10.0, 4.0), 3.0).unwrap();
                                sides_survive("a box with a ball cut from a corner", &crate::boolean(&block, &ball, BoolOp::Cut).unwrap().unwrap());
                            }
                            7 => {
                                // A cone narrowing along its axis: the apex above the base.
                                let tri = Region2 {
                                    outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 3.0), Vec2::new(0.0, 3.0)]),
                                    holes: Vec::new(),
                                };
                                sides_survive(
                                    "a cone narrowing upwards",
                                    &crate::revolve(&Plane::XY, &[tri], Vec2::ZERO, Vec2::new(0.0, 1.0), 2.0 * PI).unwrap().pop().unwrap(),
                                );
                            }
                            8..=11 => {
                                let (what, body) = mirror_bodies[task - 8];
                                sides_survive(&format!("{what}, mirrored"), &crate::transform_matrix(body, mirror).unwrap());
                            }
                            12..=15 => {
                                let (what, body) = mirror_bodies[task - 12];
                                let text = crate::step_export(&[body], "sides").unwrap();
                                let read = crate::step_import(&text).unwrap().bodies.pop().unwrap().body;
                                sides_survive(&format!("{what}, through STEP"), &read);
                            }
                            _ => break,
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}
