//! Tests for [`super`]: rounds, corners and undercuts read from hand-built records. Every
//! expected value is derived by hand from the fixture's geometry. (Thin walls need faces whose
//! trims the query can decide on; the engine's tests cover them on real bodies.)

use cad_values::Vec3;
use solidcore_record::brep::{Brep, Curve, Curve2, Edge, EdgeUseRef, Face, Frame, Loop, OrientedEdge, OrientedFace, Shell, Surface, Vertex};
use solidcraft_kernel::query::Query;

use super::{Report, analyse};

fn frame(origin: [f64; 3]) -> Frame {
    Frame { origin, x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }
}

/// An edge of `curve` on `interval`, used by the faces `faces`.
fn edge(curve: Curve, interval: [f64; 2], faces: &[usize]) -> Edge {
    let uses = faces.iter().map(|f| EdgeUseRef { face: *f as u32, r#loop: 0, position: 0, upper: false }).collect();
    Edge { curve, nurbs: None, interval, vertices: [0, 0], tolerance: 1e-6, uses }
}

fn line(start: [f64; 3], end: [f64; 3]) -> Edge {
    edge(Curve::Line { start, end }, [0.0, 1.0], &[])
}

fn arc(origin: [f64; 3], radius: f64, interval: [f64; 2]) -> Edge {
    edge(Curve::Circle { frame: frame(origin), radius }, interval, &[])
}

/// The face's use of `edge`: the pcurve is never read here.
fn used(edge: usize, forward: bool) -> OrientedEdge {
    OrientedEdge { edge: edge as u32, forward, pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [0.0, 1.0]] } }
}

/// A face on `surface` with one loop of `uses`.
fn face(surface: Surface, domain: [[f64; 2]; 2], uses: Vec<OrientedEdge>) -> Face {
    Face { surface, nurbs: None, domain, loops: vec![Loop::Edges { edges: uses }] }
}

/// A record of `edges` and `faces`, the shell using face `i` along its natural normal when
/// `forward[i]`.
fn record(edges: Vec<Edge>, faces: Vec<Face>, forward: &[bool]) -> Brep {
    let used = forward.iter().enumerate().map(|(i, f)| OrientedFace { face: i as u32, forward: *f }).collect();
    Brep {
        version: 1,
        tolerance: 1e-6,
        regions: Vec::new(),
        shells: vec![Shell::Faces { faces: used, wires: Vec::new() }],
        faces,
        edges,
        vertices: vec![Vertex { point: [0.0; 3], tolerance: 1e-6 }],
    }
}

fn run(record: &Brep, setups: &[Vec3]) -> Report {
    analyse(&Query::new(record), setups, 1.5, 3.0).unwrap_or_else(|e| panic!("{e}"))
}

/// A quarter of a cylinder wall of radius 3, 2 mm tall, from the +x side round to the +y side,
/// as the shell `forward` uses it (false: the material outside the cylinder).
fn quarter(forward: bool, seam: bool) -> Brep {
    let mut uses = vec![used(2, true), used(0, true), used(3, true), used(1, true)];
    if seam {
        uses.push(used(0, false));
    }
    record(
        vec![
            line([3.0, 0.0, 0.0], [3.0, 0.0, 2.0]),
            line([0.0, 3.0, 0.0], [0.0, 3.0, 2.0]),
            arc([0.0, 0.0, 0.0], 3.0, [0.0, std::f64::consts::FRAC_PI_2]),
            arc([0.0, 0.0, 2.0], 3.0, [0.0, std::f64::consts::FRAC_PI_2]),
        ],
        vec![face(Surface::Cylinder { frame: frame([0.0, 0.0, 0.0]), radius: 3.0 }, [[0.0, std::f64::consts::FRAC_PI_2 * 3.0], [0.0, 2.0]], uses)],
        &[forward],
    )
}

#[test]
fn a_concave_wall_along_a_setup_is_a_round() {
    let r = run(&quarter(false, false), &[Vec3::Z]);
    assert_eq!(r.rounds.len(), 1, "{r:?}");
    let round = r.rounds[0];
    assert_eq!((round.face, round.setup), (0, 0));
    assert!((round.radius - 3.0).abs() < 1e-12, "{round:?}");
    assert!((round.depth - 2.0).abs() < 1e-9, "{round:?}");
    // The setups come back as unit directions, whatever length they were given.
    let scaled = run(&quarter(false, false), &[Vec3::new(0.0, 0.0, -7.0)]);
    assert_eq!(scaled.setups, vec![Vec3::new(0.0, 0.0, -1.0)]);
    assert_eq!(scaled.rounds.len(), 1, "an axis along a setup either way round");
}

#[test]
fn a_convex_a_sideways_or_a_closed_wall_is_no_round() {
    // Material inside the cylinder: a boss's wall.
    assert!(run(&quarter(true, false), &[Vec3::Z]).rounds.is_empty());
    // A setup square to the axis: the cutter does not run along it.
    assert!(run(&quarter(false, false), &[Vec3::X]).rounds.is_empty());
    // A wall that closes round its axis (an edge used twice) is a hole, drilled.
    assert!(run(&quarter(false, true), &[Vec3::Z]).rounds.is_empty());
}

/// Two walls of a pocket meeting along the z axis, 5 mm tall: the wall in the plane x = 0 and
/// the wall in the plane y = 0, each with its outward normal and the way its loop runs along
/// the shared edge. With `inside` the material is where x < 0 or y < 0 (the pocket's corner);
/// without it, where x > 0 and y > 0 (a block's edge).
fn corner(inside: bool) -> Brep {
    wedge(inside, 90.0)
}

/// [`corner`] with the void between the walls `degrees` wide: the second wall runs from the
/// edge along (sin, cos) of the angle in the xy plane (+x at 90°), its normal pointing into the
/// void.
fn wedge(inside: bool, degrees: f64) -> Brep {
    let (s, c) = degrees.to_radians().sin_cos();
    let wall = |u: [f64; 3], v: [f64; 3], runs_up: bool| {
        face(Surface::Plane { origin: [0.0, 0.0, 0.0], u_axis: u, v_axis: v }, [[0.0, 10.0], [0.0, 5.0]], vec![used(0, runs_up)])
    };
    let edge = edge(Curve::Line { start: [0.0, 0.0, 0.0], end: [0.0, 0.0, 5.0] }, [0.0, 1.0], &[0, 1]);
    // x = 0 spans y > 0 and its loop runs down the edge; y = 0 spans x > 0 and runs up. The
    // natural normals are +x and +y: the shell uses them along when inside.
    record(vec![edge], vec![wall([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], false), wall([0.0, 0.0, 1.0], [s, c, 0.0], true)], &[inside, inside])
}

#[test]
fn an_obtuse_inside_corner_is_sharp_too() {
    // A hexagonal pocket's corner, 120°: a round cutter leaves a radius there as well.
    assert_eq!(run(&wedge(true, 120.0), &[Vec3::Z]).corners.len(), 1);
    assert_eq!(run(&wedge(true, 60.0), &[Vec3::Z]).corners.len(), 1);
    // Flat faces are no corner.
    assert!(run(&wedge(true, 180.0), &[Vec3::Z]).corners.is_empty());
}

#[test]
fn a_square_inside_corner_along_a_setup_is_sharp() {
    let r = run(&corner(true), &[Vec3::Z]);
    assert_eq!(r.corners.len(), 1, "{r:?}");
    let c = r.corners[0];
    assert_eq!((c.edge, c.faces, c.setup), (0, [0, 1], 0));
    assert!((c.length - 5.0).abs() < 1e-9, "{c:?}");
    assert!((c.at.z - 2.5).abs() < 1e-9 && c.at.x.abs() < 1e-9 && c.at.y.abs() < 1e-9, "{c:?}");
}

#[test]
fn an_outside_corner_or_one_across_the_setup_is_not() {
    assert!(run(&corner(false), &[Vec3::Z]).corners.is_empty());
    assert!(run(&corner(true), &[Vec3::X]).corners.is_empty());
}

/// A square plate face of side 10 at height `z`, facing down (-z), its four edges numbered
/// from `first`.
fn underside(z: f64, first: usize) -> (Vec<Edge>, Face) {
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let edges = (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            line([a[0], a[1], z], [b[0], b[1], z])
        })
        .collect();
    // u x v = y x x = -z: facing down when the shell uses it along.
    let face = face(
        Surface::Plane { origin: [0.0, 0.0, z], u_axis: [0.0, 1.0, 0.0], v_axis: [1.0, 0.0, 0.0] },
        [[0.0, 10.0], [0.0, 10.0]],
        (0..4).map(|i| used(first + i, true)).collect(),
    );
    (edges, face)
}

/// A floor at z = 0 and an overhang at z = 5, both facing down.
fn overhang() -> Brep {
    let (mut edges, floor) = underside(0.0, 0);
    let (more, roof) = underside(5.0, 4);
    edges.extend(more);
    record(edges, vec![floor, roof], &[true, true])
}

#[test]
fn an_overhang_is_an_undercut_but_the_stocks_underside_is_not() {
    let r = run(&overhang(), &[Vec3::Z]);
    assert_eq!(r.undercuts.len(), 1, "{r:?}");
    assert_eq!(r.undercuts[0].face, 1);
    assert!((r.undercuts[0].at.z - 5.0).abs() < 1e-9, "{:?}", r.undercuts[0]);
    // From above and below, each face faces one of the setups.
    assert!(run(&overhang(), &[Vec3::Z, -Vec3::Z]).undercuts.is_empty());
    // A setup along a face: it neither faces toward nor away from the cutter.
    assert!(run(&overhang(), &[Vec3::X]).undercuts.is_empty());
}

#[test]
fn a_call_the_module_cannot_read_is_refused() {
    let record = overhang();
    let q = Query::new(&record);
    assert!(analyse(&q, &[], 1.5, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::ZERO], 1.5, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], -1.0, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], f64::NAN, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], 1.5, -1.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], 1.5, f64::NAN).is_err());
    assert!(analyse(&q, &[Vec3::Z; 65], 1.5, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z; 64], 1.5, 3.0).is_ok());
}
