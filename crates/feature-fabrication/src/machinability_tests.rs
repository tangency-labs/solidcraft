//! Tests for [`super`]: rounds, corners and undercuts read from hand-built records. Every
//! expected value is derived by hand from the fixture's geometry. (Thin walls need faces whose
//! trims the query can decide on; the engine's tests cover them on real bodies.)

use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_kernel::api::record::brep::{
    Brep, Curve, Curve2, Edge, EdgeUseRef, Face, Frame, Loop, OrientedEdge, OrientedFace, Shell, Surface, Vertex,
};
use solidcraft_kernel::query::Query;
use solidcraft_math::prelude::*;

use super::{
    ACCEPT, BACK, CENTER_OUT, GRID, Gap, Grid, LEVEL, Limits, MAX_CHECKS, MAX_PAIRS, PARALLEL, Report, Row, SAG, Slab, ThinWall, across, analyse,
    boundary, collect_slabs, extent, farthest, gaps_with, label_forward, overlap, probe, thin_walls_with,
};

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
    OrientedEdge {
        edge: edge as u32,
        forward,
        pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [0.0, 1.0]] }.into(),
    }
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
    let (s, c) = degrees.to_radians().det_sin_cos();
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

/// A shadow ray is followed as far as the body can reach (#41968): from its edges, about a sphere's
/// centre, and without a limit where a face can lie anywhere.
#[test]
fn a_shadow_ray_goes_as_far_as_the_body() {
    let far = |extra: Option<Surface>| {
        let mut r = quarter(false, false);
        r.faces.extend(extra.map(|s| Face { surface: s, nurbs: None, domain: [[0.0, 1.0], [0.0, 1.0]], loops: Vec::new() }));
        let q = Query::new(&r);
        let samples: Vec<Vec<Vec3>> =
            (0..r.edges.len()).map(|e| q.edge_points(e, SAG).unwrap_or_default().into_iter().map(|(_, p)| p).collect()).collect();
        let bounds: Vec<Vec<Vec3>> = r.faces.iter().map(|f| boundary(&r, f, &samples)).collect();
        farthest(&r, &samples, &bounds)
    };
    // The wall's corners are up to √(3² + 3² + 2²) = 4.69 mm apart.
    let wall = far(None);
    assert!(wall > 4.69 && wall < 50.0, "{wall}");
    let ball = far(Some(Surface::Sphere { frame: frame([0.0, 0.0, 0.0]), radius: 40.0 }));
    assert!(ball > 80.0 && ball < 1000.0, "{ball}");
    let torus = Surface::Torus { frame: frame([0.0, 0.0, 0.0]), major_radius: 5.0, minor_radius: 1.0, tube_start: 0.0 };
    assert_eq!(far(Some(torus)), f64::INFINITY);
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

// ---- Thin walls: the plane index against the full scan of every pair (#27296) ----

/// Faces built from rectangles, as a record.
#[derive(Default)]
struct Soup {
    edges: Vec<Edge>,
    faces: Vec<Face>,
}

impl Soup {
    /// A rectangle of `du` by `dv` at `origin` along unit `u` and `v`, facing along `u x v`.
    fn rect(&mut self, origin: Vec3, u: Vec3, v: Vec3, du: f64, dv: f64) {
        let first = self.edges.len();
        let corners = [origin, origin + u * du, origin + u * du + v * dv, origin + v * dv];
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            self.edges.push(line([a.x, a.y, a.z], [b.x, b.y, b.z]));
        }
        let surface = Surface::Plane { origin: [origin.x, origin.y, origin.z], u_axis: [u.x, u.y, u.z], v_axis: [v.x, v.y, v.z] };
        // The loop runs counter-clockwise in (u, v), each edge with its straight pcurve, so the
        // kernel can decide whether a point lies inside the face.
        let uv = [[0.0, 0.0], [du, 0.0], [du, dv], [0.0, dv]];
        let uses = (0..4)
            .map(|i| OrientedEdge {
                edge: (first + i) as u32,
                forward: true,
                pcurve: (Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![uv[i], uv[(i + 1) % 4]] }).into(),
            })
            .collect();
        self.faces.push(face(surface, [[0.0, du], [0.0, dv]], uses));
    }

    /// A rectangle facing along `n`, on the plane through `n * offset`, its corner at `(s, t)`
    /// along the two axes across `n`.
    fn plate(&mut self, n: Vec3, offset: f64, s: f64, t: f64, du: f64, dv: f64) {
        if let Some((u, v)) = across(n) {
            self.rect(n * offset + u * s + v * t, u, v, du, dv);
        }
    }

    fn record(self) -> Brep {
        let forward = vec![true; self.faces.len()];
        record(self.edges, self.faces, &forward)
    }
}

/// The slabs and boundaries of `record`, as [`analyse`] reads them.
fn prepare(record: &Brep) -> (Vec<Slab>, Vec<Vec<Vec3>>) {
    let query = Query::new(record);
    let samples: Vec<Vec<Vec3>> = (0..record.edges.len())
        .map(|e| query.edge_points(e, SAG).map(|pts| pts.into_iter().map(|(_, p)| p).filter(|p| p.is_finite()).collect()).unwrap_or_default())
        .collect();
    let bounds: Vec<Vec<Vec3>> = record.faces.iter().map(|f| boundary(record, f, &samples)).collect();
    let slabs = collect_slabs(record, &label_forward(record), &bounds);
    (slabs, bounds)
}

/// What the pass before the index answered, kept as the reference: the loop over every pair,
/// verbatim, with its budgets as parameters. Also returns the pairs it compared and the points
/// it tried.
fn reference(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64, limits: Limits) -> (Vec<ThinWall>, bool, usize, usize) {
    let mut out = Vec::new();
    let (mut pairs, mut checks) = (0usize, 0usize);
    for (i, a) in slabs.iter().enumerate() {
        for b in slabs.iter().skip(i + 1) {
            pairs += 1;
            if pairs > limits.max_pairs {
                return (Vec::new(), false, pairs, checks);
            }
            if a.normal.dot(b.normal) > -super::PARALLEL {
                continue;
            }
            // Facing away from each other with b behind a: the material lies between.
            let thickness = a.normal.dot(a.point) - a.normal.dot(b.point);
            if !(thickness > super::LEVEL && thickness < min_wall) {
                continue;
            }
            let (Some((u, v)), Some(pa), Some(pb)) = (across(a.normal), bounds.get(a.face), bounds.get(b.face)) else {
                continue;
            };
            let (ea, eb) = (extent(pa, u, v), extent(pb, u, v));
            let lo = [ea[0][0].max(eb[0][0]), ea[1][0].max(eb[1][0])];
            let hi = [ea[0][1].min(eb[0][1]), ea[1][1].min(eb[1][1])];
            if !(hi[0] - lo[0] > super::LEVEL && hi[1] - lo[1] > super::LEVEL) {
                continue;
            }
            let grid = Grid { axes: [u, v], lo, hi, thickness };
            let Ok(found) = overlap(query, a, b, &grid, &mut checks, limits.max_checks) else {
                return (Vec::new(), false, pairs, checks);
            };
            if let Some(at) = found {
                out.push(ThinWall { faces: [a.face, b.face], thickness, at });
            }
        }
    }
    (out, true, pairs, checks)
}

/// The walls as bits, so equal means equal to the last bit.
fn bits(walls: &[ThinWall]) -> Vec<[u64; 6]> {
    walls
        .iter()
        .map(|w| [w.faces[0] as u64, w.faces[1] as u64, w.thickness.to_bits(), w.at.x.to_bits(), w.at.y.to_bits(), w.at.z.to_bits()])
        .collect()
}

/// What [`check`] saw.
struct Outcome {
    walls: usize,
    ok: bool,
    /// Points the reference tried.
    checks: usize,
    /// Pairs the reference compared.
    all_pairs: usize,
    /// Pairs the pass under test tested.
    tested: usize,
    indexed: bool,
}

/// The pass under test and the reference, under `limits`: asserts the same walls in the same
/// order to the last bit and the same verdict.
fn check(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64, limits: Limits) -> Outcome {
    let (want, want_ok, all_pairs, checks) = reference(query, slabs, bounds, min_wall, limits);
    probe::reset();
    let (got, got_ok) = thin_walls_with(query, slabs, bounds, min_wall, limits);
    assert_eq!(got_ok, want_ok, "verdict, min_wall {min_wall}");
    assert_eq!(bits(&got), bits(&want), "walls, min_wall {min_wall}");
    Outcome { walls: got.len(), ok: got_ok, checks, all_pairs, tested: probe::pairs(), indexed: probe::used_index() }
}

fn production() -> Limits {
    Limits { max_pairs: MAX_PAIRS, max_checks: MAX_CHECKS }
}

/// `check` under production limits, then under small budgets around where the reference stopped.
fn check_everywhere(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64) -> Outcome {
    let out = check(query, slabs, bounds, min_wall, production());
    let total = slabs.len() * slabs.len().saturating_sub(1) / 2;
    for max_pairs in [0, total.saturating_sub(1), total, total + 1] {
        check(query, slabs, bounds, min_wall, Limits { max_pairs, max_checks: MAX_CHECKS });
    }
    for max_checks in [0, 1, out.checks / 2, out.checks.saturating_sub(1), out.checks, out.checks + 1] {
        check(query, slabs, bounds, min_wall, Limits { max_pairs: MAX_PAIRS, max_checks });
    }
    out
}

struct Rng(u64);

impl Rng {
    fn step(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.step() % n as u64) as usize
    }

    fn pick(&mut self, xs: &[f64]) -> f64 {
        xs[self.below(xs.len())]
    }
}

/// `n` turned by `delta` radians about a random direction across it.
fn tilted(n: Vec3, delta: f64, rng: &mut Rng) -> Vec3 {
    let Some((u, v)) = across(n) else {
        return n;
    };
    let about = if rng.below(2) == 0 { u } else { v };
    (n * delta.det_cos() + about * delta.det_sin()).normalized().unwrap_or(n)
}

fn random_soup(rng: &mut Rng) -> Soup {
    let axes = [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z];
    let offsets = [0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 1.5 + 1e-7, 1.5 - 1e-7, 1e-6, 2e-6, 0.5e-6, -0.5, -1.0, -1.5];
    let tilts = [0.0, 0.0, 1e-6, 4.0e-5, 4.4e-5, 4.5e-5, 5.0e-5, 1e-4, 1e-3, 3e-3];
    let starts = [-2.0, -1.0, 0.0, 0.5, 1.0];
    let sizes = [0.01, 1.0, 2.0, 3.0];
    let mut soup = Soup::default();
    for _ in 0..2 + rng.below(30) {
        let axis = axes[rng.below(axes.len())];
        let n = tilted(axis, rng.pick(&tilts), rng);
        let (s, t, du, dv) = (rng.pick(&starts), rng.pick(&starts), rng.pick(&sizes), rng.pick(&sizes));
        soup.plate(n, rng.pick(&offsets), s, t, du, dv);
        // Often a partner facing the other way, a tolerance's width off square.
        if rng.below(3) != 0 {
            let m = tilted(-n, rng.pick(&tilts), rng);
            soup.plate(m, rng.pick(&offsets), s, t, du, dv);
        }
    }
    soup
}

#[test]
fn the_plane_index_answers_as_the_full_scan_on_random_bodies() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut walls, mut gave_up, mut skipped, mut runs) = (0, 0, 0, 0);
    for _ in 0..150 {
        let record = random_soup(&mut rng).record();
        let (slabs, bounds) = prepare(&record);
        let query = Query::new(&record);
        for min_wall in [0.0, 0.5, 1.0, 1.5, 1.5 + 1e-7, 3.0, 100.0] {
            let out = check_everywhere(&query, &slabs, &bounds, min_wall);
            assert!(out.indexed, "finite unit normals take the index");
            assert!(out.tested <= out.all_pairs.max(1), "{} tested of {}", out.tested, out.all_pairs);
            walls += out.walls;
            gave_up += usize::from(!out.ok);
            skipped += out.all_pairs - out.tested;
            runs += 1;
        }
    }
    assert!(walls > 20, "the bodies hold walls to find: {walls}");
    assert_eq!(gave_up, 0, "production budgets are not reached by small bodies");
    assert!(skipped > 0 && runs > 0);
}

/// Two squares of side 10, one facing up at `top` and one facing down at `bottom`, in a record.
fn plate(top: f64, bottom: f64) -> Brep {
    let mut soup = Soup::default();
    soup.plate(Vec3::Z, top, -5.0, -5.0, 10.0, 10.0);
    soup.plate(-Vec3::Z, -bottom, -5.0, -5.0, 10.0, 10.0);
    soup.record()
}

fn walls_of(record: &Brep, min_wall: f64) -> Outcome {
    let (slabs, bounds) = prepare(record);
    check_everywhere(&Query::new(record), &slabs, &bounds, min_wall)
}

#[test]
fn a_wall_exactly_as_thick_as_the_limit_is_not_thin() {
    let record = plate(1.5, 0.0);
    assert_eq!(walls_of(&record, 1.5).walls, 0, "thickness == min_wall is not under it");
    assert_eq!(walls_of(&record, 1.5 + 1e-9).walls, 1);
    assert_eq!(walls_of(&record, 1.4999999).walls, 0);
    // A wall of the level's width is none; just past it is one.
    assert_eq!(walls_of(&plate(1e-6, 0.0), 1.5).walls, 0);
    assert_eq!(walls_of(&plate(2e-6, 0.0), 1.5).walls, 1);
}

#[test]
fn coincident_and_inverted_faces_are_no_wall() {
    // Facing away, in one plane: no thickness.
    assert_eq!(walls_of(&plate(1.0, 1.0), 1.5).walls, 0);
    // Facing each other with a gap, not away: air, not material.
    assert_eq!(walls_of(&plate(0.0, 1.0), 1.5).walls, 0);
    // Two faces the same way round.
    let mut soup = Soup::default();
    soup.plate(Vec3::Z, 0.0, -5.0, -5.0, 10.0, 10.0);
    soup.plate(Vec3::Z, 1.0, -5.0, -5.0, 10.0, 10.0);
    soup.plate(Vec3::Z, 1.0, -5.0, -5.0, 10.0, 10.0);
    assert_eq!(walls_of(&soup.record(), 1.5).walls, 0);
}

#[test]
fn normals_a_tolerance_from_opposite_are_judged_as_before() {
    // The partner's normal is `-n` turned by `delta`: the pair passes while the dot is at most
    // -(1 - 1e-9), which is a turn of up to about 4.47e-5 rad. The squares are tiny so the tilt
    // stays inside the 1e-6 a point may be off a face.
    for delta in [0.0_f64, 1e-5, 4.0e-5, 4.4e-5, 4.47e-5, 4.48e-5, 4.5e-5, 5.0e-5, 1e-4, 1e-3] {
        for lean in [Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0).normalized().unwrap_or(Vec3::X)] {
            let m = -(Vec3::Z * delta.det_cos() + lean * delta.det_sin());
            let mut soup = Soup::default();
            soup.plate(Vec3::Z, 1.0, -0.005, -0.005, 0.01, 0.01);
            soup.plate(m, 0.0, -0.005, -0.005, 0.01, 0.01);
            let record = soup.record();
            let out = walls_of(&record, 1.5);
            if delta <= 4.0e-5 {
                assert_eq!(out.walls, 1, "delta {delta} lean {lean:?}");
                assert_eq!(out.tested, 1, "the pair is listed");
            }
            if delta >= 5.0e-5 {
                assert_eq!(out.walls, 0, "delta {delta} lean {lean:?}");
            }
        }
    }
    // Normals either side of a cell boundary of the index (a component of 1e-3): still a pair.
    for x in [9.99e-4, 9.999e-4, 1.0e-3, 1.0001e-3, 1.01e-3, -1.0e-3, -9.99e-4] {
        let n = Vec3::new(x, 0.0, (1.0 - x * x).sqrt());
        let m = -Vec3::new(x + 2.0e-5, 0.0, (1.0 - (x + 2.0e-5) * (x + 2.0e-5)).sqrt());
        let mut soup = Soup::default();
        soup.plate(n, 1.0, -0.005, -0.005, 0.01, 0.01);
        soup.plate(m, 0.0, -0.005, -0.005, 0.01, 0.01);
        let out = walls_of(&soup.record(), 1.5);
        assert_eq!(out.tested, 1, "x {x}");
    }
}

#[test]
fn a_thin_wall_far_from_the_origin_is_still_found() {
    // Far out, the offsets are large and their rounding with them.
    for base in [1.0e3, 1.0e5, 1.0e6, -1.0e6] {
        let record = plate(base + 1.2, base);
        let out = walls_of(&record, 1.5);
        assert_eq!(out.walls, 1, "base {base}");
    }
}

#[test]
fn slabs_the_index_cannot_bucket_are_read_pair_by_pair() {
    let mut soup = Soup::default();
    for z in [0.0, 0.4, 0.8, 1.2] {
        soup.plate(Vec3::Z, z, -2.5, -2.5, 5.0, 5.0);
        soup.plate(-Vec3::Z, z + 0.3, -2.5, -2.5, 5.0, 5.0);
    }
    let record = soup.record();
    let query = Query::new(&record);
    let (clean, bounds) = prepare(&record);
    assert!(check_everywhere(&query, &clean, &bounds, 1.5).indexed);
    let spoilers: [(&str, fn(&mut Slab)); 7] = [
        ("NaN normal", |s| s.normal.x = f64::NAN),
        ("infinite normal", |s| s.normal.z = f64::INFINITY),
        ("NaN point", |s| s.point.y = f64::NAN),
        ("infinite point", |s| s.point.x = f64::NEG_INFINITY),
        ("normal not unit", |s| s.normal = s.normal * 2.0),
        ("zero normal", |s| s.normal = Vec3::ZERO),
        ("normal a little long", |s| s.normal = s.normal * (1.0 + 1e-6)),
    ];
    for (what, spoil) in spoilers {
        for victim in [0, 3, 7] {
            let (mut slabs, bounds) = prepare(&record);
            spoil(&mut slabs[victim]);
            let out = check_everywhere(&query, &slabs, &bounds, 1.5);
            assert!(!out.indexed, "{what} on slab {victim} reads every pair");
            assert_eq!(out.tested, out.all_pairs, "{what}: every pair is tested");
        }
    }
    // A point so far out that the sums overflow: the index may take it or not, the answer is the same.
    for victim in [0, 5] {
        let (mut slabs, bounds) = prepare(&record);
        slabs[victim].point = Vec3::new(1e308, 1e308, 1e308);
        check_everywhere(&query, &slabs, &bounds, 1.5);
    }
    // A wall limit that is not a number.
    for min_wall in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let out = check_everywhere(&query, &clean, &bounds, min_wall);
        assert!(!out.indexed, "min_wall {min_wall}");
        assert_eq!(out.tested, out.all_pairs, "min_wall {min_wall}: every pair is tested");
    }
}

/// Every normal points the same way, so no pair ever gets as far as a point or ray query.
/// Stop on the second poll, while the first slab still has partners left to compare.
#[test]
fn rejected_slab_pairs_still_notice_cancellation() {
    use solidcraft_kernel::watch::{Watch, watching};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Default)]
    struct StopAfterFirstPoll(AtomicUsize);
    impl Watch for StopAfterFirstPoll {
        fn cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed) >= 1
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }

    let record = plate(1.0, 0.0);
    let query = Query::new(&record);
    let slabs: Vec<_> = (0..1024).map(|_| Slab { face: 0, normal: Vec3::Z, point: Vec3::ZERO }).collect();
    let gaps = || gaps_with(&query, &slabs, &[], &[], &[], 3.0, production());
    let walls = || super::super::thin_walls_scan(&query, &slabs, &[], 1.5, production());
    probe::reset();
    let (found, checked) = watching(Arc::new(StopAfterFirstPoll::default()), gaps);
    assert!(!checked && found.is_empty());
    assert_eq!(probe::rays(), 0);
    let (found, checked) = watching(Arc::new(StopAfterFirstPoll::default()), walls);
    assert!(!checked && found.is_empty());
    assert!((1..slabs.len() - 1).contains(&probe::pairs()));
    assert!(gaps().1, "the next check has its own watch");

    let stopped = watching(Arc::new(StopAfterFirstPoll::default()), || analyse(&query, &[Vec3::Z], 1.5, 3.0));
    assert!(matches!(stopped, Err(e) if e.kind == crate::RefusedKind::Failed && e.reason == "cancelled"));
    assert!(analyse(&query, &[Vec3::Z], 1.5, 3.0).is_ok());
}

#[test]
fn the_pair_budget_counts_the_pairs_of_the_full_scan() {
    // 14200 planar faces make 100 694 900 pairs, over the 100 000 000 the full scan allows. The
    // pass gives up with the budget's answer, without being asked about any pair.
    let record = plate(1.0, 0.0);
    let query = Query::new(&record);
    let (_, bounds) = prepare(&record);
    let mut many = Vec::new();
    for i in 0..14_200 {
        many.push(Slab { face: i % 2, normal: if i % 2 == 0 { Vec3::Z } else { -Vec3::Z }, point: Vec3::new(0.0, 0.0, 10.0 * i as f64) });
    }
    probe::reset();
    let (walls, ok) = thin_walls_with(&query, &many, &bounds, 1.5, production());
    assert!(walls.is_empty() && !ok);
    assert_eq!(probe::pairs(), 0);
    // At 14142 faces (99 991 011 pairs) the budget holds.
    many.truncate(14_142);
    probe::reset();
    let (_, ok) = thin_walls_with(&query, &many, &bounds, 1.5, production());
    assert!(ok);
    assert!(probe::used_index() && probe::pairs() < 100_000, "{} pairs tested", probe::pairs());
}

/// A plate of `nx` by `ny` square pockets of side `side`, `rib` mm of material between them,
/// `depth` deep: four walls and a floor each.
fn pocketed(nx: usize, ny: usize, side: f64, rib: f64, depth: f64) -> Brep {
    let pitch = side + rib;
    let mut soup = Soup::default();
    for i in 0..nx {
        for j in 0..ny {
            let (x, y) = (i as f64 * pitch, j as f64 * pitch);
            // Each wall faces into the pocket, out of the material.
            soup.rect(Vec3::new(x, y, 0.0), Vec3::Y, Vec3::Z, side, depth);
            soup.rect(Vec3::new(x + side, y, 0.0), Vec3::Z, Vec3::Y, depth, side);
            soup.rect(Vec3::new(x, y, 0.0), Vec3::Z, Vec3::X, depth, side);
            soup.rect(Vec3::new(x, y + side, 0.0), Vec3::X, Vec3::Z, side, depth);
            soup.rect(Vec3::new(x, y, 0.0), Vec3::X, Vec3::Y, side, side);
        }
    }
    soup.record()
}

#[test]
fn a_pocketed_plate_has_a_thin_wall_between_each_two_pockets() {
    // 3 x 2 pockets with 1 mm ribs: 2 x 2 ribs along x and 3 x 1 along y.
    let record = pocketed(3, 2, 10.0, 1.0, 4.0);
    let out = walls_of(&record, 1.5);
    assert_eq!(out.walls, 4 + 3);
    assert!(out.tested < out.all_pairs, "{} of {}", out.tested, out.all_pairs);
}

#[test]
#[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
fn bench_pair_counts_on_a_pocketed_plate() {
    for (nx, ny) in [(10, 10), (20, 20), (30, 30)] {
        let record = pocketed(nx, ny, 10.0, 1.0, 4.0);
        let (slabs, bounds) = prepare(&record);
        let query = Query::new(&record);
        let (want, want_ok, before, checks) = reference(&query, &slabs, &bounds, 1.5, production());
        probe::reset();
        let (got, got_ok) = thin_walls_with(&query, &slabs, &bounds, 1.5, production());
        let after = probe::pairs();
        assert_eq!((bits(&got), got_ok), (bits(&want), want_ok), "same walls, same order, bit for bit");
        println!(
            "pocketed plate {nx}x{ny}: {} planar faces, {} thin walls, points tried {checks}; pairs compared before {before}, after {after} ({:.4}% of before, index used: {})",
            slabs.len(),
            got.len(),
            100.0 * after as f64 / before.max(1) as f64,
            probe::used_index()
        );
    }
}

// ---- Gaps: a point of a wall met again reads its whole ray once (#28852) ----

/// The gap pass before #28852, kept as the reference: a ray up to `b` from every grid point on
/// both walls, with its budgets as parameters. Also returns the points it tried and the rays.
fn gaps_reference(
    query: &Query,
    slabs: &[Slab],
    bounds: &[Vec<Vec3>],
    setups: &[Vec3],
    reach: &[Option<Row>],
    max_gap: f64,
    limits: Limits,
) -> (Vec<Gap>, bool, usize, usize) {
    if max_gap <= LEVEL {
        return (Vec::new(), true, 0, 0);
    }
    let (mut out, mut checked, mut pairs, mut checks, mut rays) = (Vec::new(), true, 0usize, 0usize, 0usize);
    for (i, a) in slabs.iter().enumerate() {
        for b in slabs.iter().skip(i + 1) {
            pairs += 1;
            if pairs > limits.max_pairs {
                return (Vec::new(), false, checks, rays);
            }
            let width = a.normal.dot(b.point) - a.normal.dot(a.point);
            if a.normal.dot(b.normal) > -PARALLEL || !(width > LEVEL && width <= max_gap) {
                continue;
            }
            let reached =
                |s: usize| [a.face, b.face].iter().all(|f| reach.get(*f).and_then(|r| r.as_ref()).and_then(|r| r.get(s)).is_some_and(|p| p.0));
            let Some(setup) = setups.iter().enumerate().position(|(s, d)| a.normal.dot(*d).abs() <= BACK && reached(s)) else {
                continue;
            };
            let (Some((u, v)), Some(pa), Some(pb)) = (across(a.normal), bounds.get(a.face), bounds.get(b.face)) else {
                continue;
            };
            let (ea, eb) = (extent(pa, u, v), extent(pb, u, v));
            let lo = [ea[0][0].max(eb[0][0]), ea[1][0].max(eb[1][0])];
            let hi = [ea[0][1].min(eb[0][1]), ea[1][1].min(eb[1][1])];
            if !(hi[0] - lo[0] > LEVEL && hi[1] - lo[1] > LEVEL) {
                continue;
            }
            let (mut clear, mut saw_untested) = (None, false);
            'grid: for gi in CENTER_OUT {
                for gj in CENTER_OUT {
                    checks += 1;
                    if checks > limits.max_checks {
                        return (Vec::new(), false, checks, rays);
                    }
                    let s = lo[0] + (hi[0] - lo[0]) * ((gi as f64 + 0.5) / GRID as f64);
                    let t = lo[1] + (hi[1] - lo[1]) * ((gj as f64 + 0.5) / GRID as f64);
                    let on_a = a.point + u * (s - a.point.dot(u)) + v * (t - a.point.dot(v));
                    let on_b = on_a + a.normal * width;
                    if !(query.face_contains(a.face, on_a, ACCEPT) && query.face_contains(b.face, on_b, ACCEPT)) {
                        continue;
                    }
                    rays += 1;
                    let (hits, untested) = query.ray_known(on_a, a.normal, ACCEPT, width);
                    if hits.iter().any(|(dist, face, _)| *face != a.face && *face != b.face && *dist > ACCEPT && *dist < width - ACCEPT) {
                        continue;
                    }
                    if untested.is_some() {
                        saw_untested = true;
                        continue;
                    }
                    clear = Some(on_a + a.normal * (width * 0.5));
                    break 'grid;
                }
            }
            match clear {
                Some(at) => out.push(Gap { faces: [a.face, b.face], setup, width, at }),
                None => checked &= !saw_untested,
            }
        }
    }
    (out, checked, checks, rays)
}

/// The gaps as bits, so equal means equal to the last bit.
fn gap_bits(gaps: &[Gap]) -> Vec<[u64; 7]> {
    gaps.iter()
        .map(|g| [g.faces[0] as u64, g.faces[1] as u64, g.setup as u64, g.width.to_bits(), g.at.x.to_bits(), g.at.y.to_bits(), g.at.z.to_bits()])
        .collect()
}

/// What [`Walls::check`] saw: gaps found, the verdict, the reference's points and rays, the rays cast.
struct GapOutcome {
    gaps: usize,
    ok: bool,
    checks: usize,
    rays_before: usize,
    rays_after: usize,
}

/// A record with what the gap pass needs: its setups, and each face reached from every setup.
struct Walls {
    record: Brep,
    setups: Vec<Vec3>,
    reach: Vec<Option<Row>>,
}

impl Walls {
    fn new(record: Brep, setups: &[Vec3]) -> Walls {
        let reach = vec![Some(vec![(true, true); setups.len()]); record.faces.len()];
        Walls { record, setups: setups.to_vec(), reach }
    }

    /// The pass under test and the reference under `limits`: the same gaps in the same order to the
    /// last bit, and the same verdict.
    fn check(&self, max_gap: f64, limits: Limits) -> GapOutcome {
        let (slabs, bounds) = prepare(&self.record);
        let query = Query::new(&self.record);
        let (want, want_ok, checks, rays_before) = gaps_reference(&query, &slabs, &bounds, &self.setups, &self.reach, max_gap, limits);
        probe::reset();
        let (got, got_ok) = gaps_with(&query, &slabs, &bounds, &self.setups, &self.reach, max_gap, limits);
        assert_eq!((gap_bits(&got), got_ok), (gap_bits(&want), want_ok), "max_gap {max_gap}");
        GapOutcome { gaps: got.len(), ok: got_ok, checks, rays_before, rays_after: probe::rays() }
    }

    /// [`Walls::check`] under production budgets, then under budgets around where the reference
    /// stopped.
    fn check_everywhere(&self, max_gap: f64) -> GapOutcome {
        let out = self.check(max_gap, production());
        let slabs = prepare(&self.record).0.len();
        let total = slabs * slabs.saturating_sub(1) / 2;
        for max_pairs in [0, total.saturating_sub(1), total, total + 1] {
            self.check(max_gap, Limits { max_pairs, max_checks: MAX_CHECKS });
        }
        for max_checks in [0, 1, out.checks / 2, out.checks.saturating_sub(1), out.checks, out.checks + 1] {
            self.check(max_gap, Limits { max_pairs: MAX_PAIRS, max_checks });
        }
        out
    }
}

/// `n` grooves across a plate, 200 long and 6 deep, `width` wide at `pitch`: two walls each,
/// facing into the groove (out of the material), each groove's walls the same rectangle.
fn grooves(n: usize, width: f64, pitch: f64) -> Soup {
    let mut soup = Soup::default();
    for k in 0..n {
        let y = k as f64 * pitch;
        soup.rect(Vec3::new(0.0, y, 0.0), Vec3::Z, Vec3::X, 6.0, 200.0);
        soup.rect(Vec3::new(0.0, y + width, 0.0), Vec3::X, Vec3::Z, 200.0, 6.0);
    }
    soup
}

#[test]
fn the_gap_pass_answers_as_before_on_random_bodies() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let setups = [Vec3::X, Vec3::Y, Vec3::Z];
    let (mut gaps, mut before, mut after) = (0, 0, 0);
    for _ in 0..60 {
        let mut walls = Walls::new(random_soup(&mut rng).record(), &setups);
        for row in walls.reach.iter_mut().flatten() {
            for pair in row.iter_mut() {
                *pair = if rng.below(5) == 0 { (false, false) } else { (true, true) };
            }
        }
        for max_gap in [0.0, 1e-6, 0.5, 1.5, 3.0, 2.0e6] {
            let out = walls.check_everywhere(max_gap);
            gaps += out.gaps;
            (before, after) = (before + out.rays_before, after + out.rays_after);
        }
    }
    println!("random bodies: {gaps} gaps, rays before {before}, after {after}");
    assert!(gaps > 20, "the bodies hold gaps to find: {gaps}");
}

#[test]
fn parallel_grooves_cast_far_fewer_rays_for_the_same_gaps() {
    // Each groove is one gap; every wall also faces the far wall of each later groove, a rib away,
    // and the 25 points of each such pair are blocked: before, each cast its own ray.
    let walls = Walls::new(grooves(8, 5.0, 10.0).record(), &[Vec3::Z]);
    let out = walls.check_everywhere(2.0e6);
    assert_eq!((out.gaps, out.ok), (8, true));
    let walls = Walls::new(grooves(30, 5.0, 10.0).record(), &[Vec3::Z]);
    let out = walls.check(2.0e6, production());
    assert_eq!((out.gaps, out.ok), (30, true));
    println!("30 grooves: rays before {}, after {} (points tried {})", out.rays_before, out.rays_after, out.checks);
    assert_eq!(out.rays_before, 30 + 30 * 29 / 2 * 25);
    assert!(out.rays_after * 5 < out.rays_before, "rays {} of {}", out.rays_after, out.rays_before);
    // With a gap limit of a groove's width, each wall has one partner: no ray is reused.
    let out = walls.check(3.0, production());
    assert_eq!((out.gaps, out.rays_before, out.rays_after), (0, 0, 0));
    let out = walls.check(5.0, production());
    assert_eq!((out.gaps, out.rays_before, out.rays_after), (30, 30, 30));
}

#[test]
fn a_face_no_ray_can_test_leaves_the_gaps_unproven_as_before() {
    // A torus whose box spans the three grooves: no ray that is not blocked is clear air.
    let mut soup = grooves(3, 5.0, 10.0);
    let torus = Surface::Torus { frame: frame([100.0, 12.5, 3.0]), major_radius: 150.0, minor_radius: 10.0, tube_start: 0.0 };
    soup.faces.push(Face { surface: torus, nurbs: None, domain: [[0.0, 1.0], [0.0, 1.0]], loops: Vec::new() });
    let walls = Walls::new(soup.record(), &[Vec3::Z]);
    let out = walls.check_everywhere(2.0e6);
    assert_eq!((out.gaps, out.ok), (0, false));
}

/// A body of a kernel that gives neither its topology nor a record is refused, not reported clean.
#[test]
fn a_held_body_that_answers_nothing_is_refused() {
    use solidcraft_kernel::api::{BackendError, BackendId, Exported, HeldBody};
    #[derive(Debug)]
    struct Mute;
    impl HeldBody for Mute {
        fn backend(&self) -> BackendId {
            BackendId("mute")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Err(BackendError::Invalid("no record".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    let body = solidcraft_kernel::Body::held(std::sync::Arc::new(Mute));
    let answer = crate::machinability_body::analyse(&body, &[[0.0, 0.0, 1.0]], 1.0, 1.0);
    assert!(matches!(answer, Err(solidcraft_kernel::KernelError::Failed(_))), "{answer:?}");
}

/// A vertex whose point cannot be read keeps its place among a face's loops.
#[test]
fn an_unreadable_vertex_does_not_shift_the_points_after_it() {
    use solidcraft_kernel::api::topology::TopoLoop;
    let (along, last) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0));
    let loops = [TopoLoop::Vertex(99), TopoLoop::Edges(vec![(0, true)]), TopoLoop::Vertex(0)];
    assert_eq!(super::super::boundary(&loops, &[None, Some(last)], &[vec![along]]), vec![along, last]);
}
